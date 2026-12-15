use std::env::set_var;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use liquidbounce::attach::Target;
use liquidbounce::client_api::{Build, Client, LoaderMod};
use liquidbounce::game_dir::GameDir;
use liquidbounce::instance::{Instance, InstanceState};
use liquidbounce::marketplace::{game_exited, game_started};
use liquidbounce::{attach, builds};
use liquidlauncher_minecraft::launcher::LauncherData;
use liquidlauncher_minecraft::log::{Level, LogLine};
use liquidlauncher_minecraft::progress::ProgressUpdate;
use liquidlauncher_minecraft::utils::wait_for_exit;
use modloader::Error;
use path_absolutize::Absolutize;
use serde_json::json;
use tauri::{State, Window};
use tokio::fs::{copy, create_dir_all};
use tokio::runtime::Builder;
use tokio::sync::oneshot;
use tokio::task::spawn_blocking;
use tokio::{pin, select};
use tracing::{error, info};

use super::{failed, skip_account};
use crate::options::Options;
use crate::runner::{Runner, RunnerInstance, RunnerInstances};
use crate::AppState;

#[tauri::command]
pub async fn list_instances(
    options: Options,
    app_state: State<'_, AppState>,
) -> Result<Vec<Instance>, String> {
    let (data, _) = app_state.folders(&options).await?;
    let build = builds::kept(options.build_choice(), &app_state.build);
    let others = other_instances(&data, build)
        .await
        .map_err(failed("list the running instances"))?;

    let mut instances: Vec<_> = app_state
        .runner_instances
        .lock()
        .map_err(|e| format!("unable to lock runner instances: {:?}", e))?
        .values()
        .map(|runner| runner.instance.clone())
        .collect();

    let others: Vec<_> = others
        .into_iter()
        .filter(|other| !instances.iter().any(|own| own.pid == other.pid))
        .collect();
    instances.extend(others);
    Ok(instances)
}

async fn other_instances(data: &Path, build: Option<Build>) -> anyhow::Result<Vec<Instance>> {
    let root = GameDir::root(data).absolutize()?.into_owned();
    Ok(spawn_blocking(move || Instance::all(&root, build.as_ref())).await?)
}

#[tauri::command]
pub async fn load_client(
    client: Client,
    build_id: u32,
    options: Options,
    mods: Vec<LoaderMod>,
    pid: u32,
    window: Window,
    app_state: State<'_, AppState>,
) -> Result<u32, String> {
    let (mut data, mut game) = app_state.folders(&options).await?;
    let is_portable = app_state.is_portable();
    if let Some(folder) = attach::sandbox_folder(pid).filter(|_| is_portable) {
        let in_sandbox = GameDir::at(folder.join("injector"), folder);
        let temporary = in_sandbox.path().join("tmp");
        create_dir_all(&temporary)
            .await
            .map_err(|e| format!("unable to create {}: {e}", temporary.display()))?;
        let account = in_sandbox.client().join("account.json");
        if !account.exists() {
            let _ = copy(game.client().join("account.json"), account).await;
        }
        set_var("TMPDIR", &temporary);
        data = in_sandbox.path();
        game = in_sandbox;
    }

    info!("Loading launch manifest...");
    let launch_manifest = client.fetch_launch_manifest(build_id).await.map_err(|e| {
        format!(
            "failed to fetch launch manifest of build {}: {:?}",
            build_id, e
        )
    })?;
    let build = &launch_manifest.build;

    let mut instance = other_instances(&data, Some(build.clone()))
        .await
        .map_err(failed("list the running instances"))?
        .into_iter()
        .find(|instance| instance.pid == Some(pid))
        .ok_or("the instance is no longer running")?;
    if instance.state == InstanceState::Blocked {
        return Err("the instance was started with attaching disabled".to_string());
    }
    if let Some(unsupported) = instance.unsupported.take() {
        return Err(unsupported);
    }
    instance.lb_version = Some(build.lb_version.clone());
    instance.state = InstanceState::Attaching;
    let game = game
        .with_temporary_mods()
        .await
        .map_err(failed("prepare temporary mods"))?;

    let (runner, release_rx) = add_runner(&app_state.runner_instances, window, instance)?;

    let client_account = skip_account(&client, &options.premium_options, &game, &runner).await;

    let id = runner.id;

    thread::spawn(move || {
        let runtime = Builder::new_current_thread().enable_all().build().unwrap();

        runtime.block_on(async {
            let launcher_data = launcher_data(&runner, release_rx);

            let loaded = attach::load(
                Target { pid, data: &data, game: &game, is_portable },
                &launch_manifest,
                &mods,
                &client,
                &client_account,
                &launcher_data,
            )
            .await;

            match loaded {
                Ok((loader, loaded)) => {
                    for loaded_mod in &loaded.mods {
                        let line = format!("Loaded {} ({})", loaded_mod.id, loaded_mod.framework);
                        let _ = handle_log(&runner, &line);
                    }
                    for present in &loaded.present {
                        let line = format!("{} is already loaded", present.id);
                        let _ = handle_log(&runner, &line);
                    }
                    for note in &loaded.notes {
                        let _ = handle_log(&runner, note);
                    }
                    runner.update(|instance| instance.state = InstanceState::Attached);

                    let exit = spawn_blocking(move || wait_for_exit(pid));
                    pin!(exit);
                    let mut terminator = launcher_data.terminator;
                    loop {
                        select! {
                            _ = &mut exit => break,
                            _ = &mut terminator => {
                                runner.update(|instance| instance.state = InstanceState::Detaching);
                                match attach::unload(&loader).await {
                                    Ok(notes) => {
                                        for note in &notes {
                                            let _ = handle_log(&runner, note);
                                        }
                                        break;
                                    }
                                    Err(e) => {
                                        let message = format!("Failed to detach: {e}");
                                        let _ = handle_error(&runner, &message);
                                        let (sender, receiver) = oneshot::channel();
                                        terminator = receiver;
                                        if let Some(own) = runner.instances.lock().unwrap().get_mut(&runner.id) {
                                            own.terminator = Some(sender);
                                        }
                                        runner.update(|instance| instance.state = InstanceState::Attached);
                                    }
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    let message = match e.downcast_ref::<Error>() {
                        Some(Error::Refused(message)) => message.clone(),
                        _ => format!("An error occurred:\n\n{:?}", e),
                    };
                    client_failed(&runner, &message);
                }
            }
            client_exited(&runner, &game).await
        });

        runtime.shutdown_background();
    });

    Ok(id)
}

#[tauri::command]
pub async fn terminate(id: u32, app_state: State<'_, AppState>) -> Result<(), String> {
    let terminator = app_state
        .runner_instances
        .lock()
        .map_err(|e| format!("unable to lock runner instances: {:?}", e))?
        .get_mut(&id)
        .and_then(|runner| runner.terminator.take());

    if let Some(terminator) = terminator {
        info!("Stopping instance {id}");
        let _ = terminator.send(());
    }
    Ok(())
}

pub fn add_runner(
    instances: &RunnerInstances,
    window: Window,
    mut instance: Instance,
) -> Result<(Runner, oneshot::Receiver<()>), String> {
    static NEXT_ID: AtomicU32 = AtomicU32::new(1);

    let mut runners = instances
        .lock()
        .map_err(|e| format!("unable to lock runner instances: {:?}", e))?;
    let is_busy = |runner: &RunnerInstance| runner.instance.state.is_busy();
    if runners.values().any(is_busy) {
        return Err("another instance is still starting".to_string());
    }
    let is_attached = |runner: &RunnerInstance| runner.instance.pid == instance.pid;
    if instance.pid.is_some() && runners.values().any(is_attached) {
        return Err("LiquidBounce is already attached to the instance".to_string());
    }

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    instance.id = Some(id);
    let (terminator, terminated) = oneshot::channel();
    runners.insert(
        id,
        RunnerInstance {
            terminator: Some(terminator),
            instance,
        },
    );

    let runner = Runner {
        id,
        // A shared mutex for the window object.
        window: Arc::new(Mutex::new(window)),
        instances: instances.clone(),
    };
    drop(runners);
    game_started();
    Ok((runner, terminated))
}

pub fn launcher_data(runner: &Runner, terminator: oneshot::Receiver<()>) -> LauncherData<Runner> {
    LauncherData {
        on_stdout: handle_stdout,
        on_stderr: handle_stderr,
        on_progress: handle_progress,
        on_log: handle_log,
        on_start: |_, _| {},
        hide_window: |_| {},
        data: Box::new(runner.clone()),
        terminator,
    }
}

fn handle_stdout(runner: &Runner, data: &[u8]) -> anyhow::Result<()> {
    let line = String::from_utf8_lossy(data);
    let line = line.trim_end_matches(['\r', '\n']);
    info!("{}", line);
    output(runner, LogLine::parse(line))
}

fn handle_stderr(runner: &Runner, data: &[u8]) -> anyhow::Result<()> {
    let line = String::from_utf8_lossy(data);
    let line = line.trim_end_matches(['\r', '\n']);
    error!("{}", line);
    output(runner, LogLine::parse(line))
}

fn handle_progress(runner: &Runner, progress_update: ProgressUpdate) -> anyhow::Result<()> {
    runner.emit("progress-update", &progress_update)?;

    if let ProgressUpdate::SetLabel(label) = progress_update {
        handle_log(runner, &label.to_string())?;
    }
    Ok(())
}

fn handle_log(runner: &Runner, msg: &str) -> anyhow::Result<()> {
    info!("{}", msg);
    let _ = output(
        runner,
        LogLine::Launcher {
            text: msg.to_owned(),
            level: Level::Info,
        },
    );
    Ok(())
}

pub(super) fn handle_error(runner: &Runner, msg: &str) -> anyhow::Result<()> {
    error!("{}", msg);
    output(
        runner,
        LogLine::Launcher {
            text: msg.to_owned(),
            level: Level::Error,
        },
    )
}

fn output(runner: &Runner, line: LogLine) -> anyhow::Result<()> {
    runner.emit("process-output", json!({ "id": runner.id, "line": line }))
}

pub fn client_failed(runner: &Runner, message: &str) {
    runner
        .emit("client-error", json!({ "id": runner.id }))
        .unwrap();
    handle_error(runner, message).unwrap();
}

pub async fn client_exited(runner: &Runner, game: &GameDir) {
    game_exited(game).await;

    runner.instances.lock().unwrap().remove(&runner.id);
    runner
        .emit("client-exited", json!({ "id": runner.id }))
        .unwrap()
}
