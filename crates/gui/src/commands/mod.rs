/*
 * This file is part of LiquidLauncher (https://github.com/CCBlueX/LiquidLauncher)
 *
 * Copyright (c) 2015 - 2026 CCBlueX
 *
 * LiquidLauncher is free software: you can redistribute it and/or modify
 * it under the terms of the GNU General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * LiquidLauncher is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
 * GNU General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License
 * along with LiquidLauncher. If not, see <https://www.gnu.org/licenses/>.
 */
use std::env::set_var;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use backon::{ExponentialBuilder, Retryable};
use modloader::Error;
use path_absolutize::Absolutize;
use serde_json::json;
use tauri::Window;
use tokio::fs::{copy, create_dir_all};
use tokio::runtime::Builder;
use tokio::select;
use tokio::sync::oneshot;
use tokio::task::spawn_blocking;
use tracing::{error, info, warn};

use crate::AppState;
use liquidbounce::builds::{self, BuildPage};
use liquidbounce::client_api::{Build, Changelog, Client, LoaderMod, UserInformation};
use liquidbounce::marketplace::{game_exited, game_started};
use crate::options::{Options, PremiumOptions};
use crate::runner::{Runner, RunnerInstance, RunnerInstances};
use liquidbounce::auth::{shared, ClientAccount, ClientAccountAuthenticator};
use liquidbounce::attach;
use liquidbounce::game_dir::GameDir;
use liquidbounce::instance::{Instance, InstanceState};
use liquidlauncher_minecraft::launcher::LauncherData;
use liquidlauncher_minecraft::progress::ProgressUpdate;
use liquidlauncher_minecraft::utils::wait_for_exit;

pub mod marketplace;

/// A search query, or `None` when it is blank.
pub fn search_query(query: &Option<String>) -> Option<&str> {
    query.as_deref().map(str::trim).filter(|query| !query.is_empty())
}

/// A page of the builds to choose from, releases or all of them as the options show them.
#[tauri::command]
pub async fn request_build_page(
    client: Client,
    options: Options,
    page: u32,
) -> Result<BuildPage, String> {
    builds::page(
        &client,
        page,
        options.launcher_options.show_nightly_builds,
        options.version_options.build_id,
    )
    .await
    .map_err(failed("request builds"))
}

/// Turns an error into the message the frontend shows: `Unable to <action>: <error>`.
pub fn failed(action: &str) -> impl FnOnce(anyhow::Error) -> String + '_ {
    move |error| format!("Unable to {action}: {error:#}")
}

/// The data directory of the options, once the `gameDir` an older launcher left in it is moved.
/// For every command that uses a game directory: its options may name another data directory
/// than the stored ones.
pub async fn data_directory(options: &Options) -> Result<PathBuf, String> {
    let data = options.start_options.data_directory();
    GameDir::migrate(&data)
        .await
        .map_err(|error| format!("{error:#}"))?;
    Ok(data)
}

#[tauri::command]
pub async fn setup_client(session_token: String) -> Result<Client, String> {
    Client::lookup(session_token)
        .await
}

/// The build selected to launch, or `None` when the chosen one is gone.
#[tauri::command]
pub async fn request_build(
    client: Client,
    options: Options,
    app_state: tauri::State<'_, AppState>,
) -> Result<Option<Build>, String> {
    let chosen = options.version_options.build_id != -1;
    let is_gone = |error: &anyhow::Error| {
        chosen
            && error
                .downcast_ref::<reqwest::Error>()
                .and_then(reqwest::Error::status)
                == Some(reqwest::StatusCode::NOT_FOUND)
    };

    let build = (|| async { builds::fetch_selected(&client, options.build_choice(), &app_state.build).await })
        .retry(ExponentialBuilder::default())
        .when(|error| !is_gone(error))
        .notify(|err, dur| {
            warn!("Failed to request the build. Retrying in {:?}. Error: {}", dur, err);
        })
        .await;

    match build {
        Ok(build) => Ok(Some(build)),
        Err(error) if is_gone(&error) => Ok(None),
        Err(error) => Err(format!("unable to request the build: {:?}", error)),
    }
}

#[tauri::command]
pub async fn fetch_changelog(client: Client, build_id: u32) -> Result<Changelog, String> {
    (|| async { client.fetch_changelog(build_id).await })
        .retry(ExponentialBuilder::default())
        .notify(|err, dur| {
            warn!("Failed to fetch changelog. Retrying in {:?}. Error: {}", dur, err);
        })
        .await
        .map_err(|e| format!("unable to fetch changelog: {:?}", e))
}

#[tauri::command]
pub async fn client_account(
    client: Client,
    options: Options,
    app_state: tauri::State<'_, AppState>,
) -> Result<Option<UserInformation>, String> {
    let (_, game) = app_state.folders(&options).await?;
    let Some(mut account) = shared::read(&game)
        .await
        .map_err(|e| format!("unable to read client account: {:?}", e))?
    else {
        return Ok(None);
    };

    if account.is_expired() {
        account = shared::renew(&game, account)
            .await
            .map_err(|e| format!("unable to update access token: {:?}", e))?;
    }

    client
        .fetch_user(&account)
        .await
        .map(Some)
        .map_err(|e| format!("unable to fetch user information: {:?}", e))
}

#[tauri::command]
pub async fn client_account_authenticate(
    client: Client,
    options: Options,
    app_state: tauri::State<'_, AppState>,
) -> Result<UserInformation, String> {
    ensure_client_stopped(&app_state)?;

    let account = ClientAccountAuthenticator::start_auth(|uri| {
        let _ = tauri_plugin_opener::open_url(uri, None::<&str>);
    })
        .await
        .map_err(|e| format!("{}", e))?;

    let user = client
        .fetch_user(&account)
        .await
        .map_err(|e| format!("unable to fetch user information: {:?}", e))?;

    let (_, game) = app_state.folders(&options).await?;
    shared::write(&game, Some(&account))
        .await
        .map_err(|e| format!("unable to store client account: {:?}", e))?;
    Ok(user)
}

#[tauri::command]
pub async fn client_account_logout(
    options: Options,
    app_state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    ensure_client_stopped(&app_state)?;

    let (_, game) = app_state.folders(&options).await?;
    shared::write(&game, None)
        .await
        .map_err(|e| format!("unable to store client account: {:?}", e))
}

fn ensure_client_stopped(app_state: &AppState) -> Result<(), String> {
    let running = !app_state
        .runner_instances
        .lock()
        .map_err(|e| format!("unable to lock runner instances: {:?}", e))?
        .is_empty();

    if running {
        return Err("close LiquidBounce first, it would overwrite the account when it exits".to_string());
    }
    Ok(())
}

#[tauri::command]
pub async fn list_instances(
    options: Options,
    app_state: tauri::State<'_, AppState>,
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
    let root = GameDir::root(data)
        .absolutize()?
        .into_owned();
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
    app_state: tauri::State<'_, AppState>,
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

    let (runner, release_rx) = add_runner(&app_state.runner_instances, window, instance)?;
    game_started();

    let client_account = skip_account(&client, &options.premium_options, &game, &runner).await;

    let id = runner.id;

    thread::spawn(move || {
        let runtime = Builder::new_current_thread().enable_all().build().unwrap();

        runtime.block_on(async {
            let launcher_data = LauncherData {
                on_stdout: handle_stdout,
                on_stderr: handle_stderr,
                on_progress: handle_progress,
                on_log: handle_log,
                on_start: |_, _| {},
                hide_window: |_| {},
                data: Box::new(runner.clone()),
                terminator: release_rx,
            };

            let loaded = attach::load(
                pid,
                &data,
                &game,
                is_portable,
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
                    tokio::pin!(exit);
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
                                        let _ = handle_stderr(&runner, message.as_bytes());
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
                        _ => format!("An error occured:\n\n{:?}", e),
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
pub async fn terminate(
    id: u32,
    app_state: tauri::State<'_, AppState>,
) -> Result<(), String> {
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
    Ok((runner, terminated))
}

pub fn handle_stdout(runner: &Runner, data: &[u8]) -> anyhow::Result<()> {
    let data = String::from_utf8(data.to_vec())?;
    if data.is_empty() {
        return Ok(()); // ignore empty lines
    }

    info!("{}", data.strip_suffix("\n").unwrap_or(&data));
    output(runner, &data)
}

pub fn handle_stderr(runner: &Runner, data: &[u8]) -> anyhow::Result<()> {
    let data = String::from_utf8(data.to_vec())?;
    if data.is_empty() {
        return Ok(()); // ignore empty lines
    }

    error!("{}", data.strip_suffix("\n").unwrap_or(&data));
    output(runner, &data)
}

pub fn handle_progress(runner: &Runner, progress_update: ProgressUpdate) -> anyhow::Result<()> {
    runner.emit("progress-update", &progress_update)?;

    // Check if progress update is label update
    if let ProgressUpdate::SetLabel(label) = progress_update {
        handle_log(runner, &label)?;
    }
    Ok(())
}

pub fn handle_log(runner: &Runner, msg: &str) -> anyhow::Result<()> {
    info!("{}", msg);
    let _ = output(runner, msg);
    Ok(())
}

fn output(runner: &Runner, line: &str) -> anyhow::Result<()> {
    runner.emit("process-output", json!({ "id": runner.id, "line": line }))
}

pub fn client_failed(runner: &Runner, message: &str) {
    runner
        .emit("client-error", json!({ "id": runner.id }))
        .unwrap();
    handle_stderr(runner, message.as_bytes()).unwrap();
}

pub async fn client_exited(runner: &Runner, game: &GameDir) {
    game_exited(game).await;

    runner.instances.lock().unwrap().remove(&runner.id);
    runner
        .emit("client-exited", json!({ "id": runner.id }))
        .unwrap()
}

pub async fn skip_account(
    client: &Client,
    options: &PremiumOptions,
    game: &GameDir,
    runner: &Runner,
) -> Option<ClientAccount> {
    if !options.skip_advertisement {
        return None;
    }

    premium_account(client, game).await.unwrap_or_else(|e| {
        let message = format!("Failed to authenticate client account: {:?}", e);
        let _ = handle_stderr(runner, message.as_bytes());
        None
    })
}

async fn premium_account(client: &Client, game: &GameDir) -> anyhow::Result<Option<ClientAccount>> {
    let Some(account) = shared::read(game).await? else {
        return Ok(None);
    };
    let account = shared::renew(game, account).await?;
    let premium = client.fetch_user(&account).await?.premium;
    Ok(premium.then_some(account))
}
