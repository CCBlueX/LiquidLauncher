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

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result as AnyResult;
use liquidbounce::client_api::Build;
use liquidbounce::game_dir::GameDir;
use liquidbounce::instance::{Instance, InstanceState};
use liquidbounce::marketplace::{game_exited, game_started};
use liquidlauncher_minecraft::launcher::LauncherData;
use liquidlauncher_minecraft::log::{Level, LogLine};
use liquidlauncher_minecraft::progress::{Label, ProgressUpdate};
use serde_json::json;
use tauri::{State, Window};
use tokio::sync::oneshot;
use tracing::{error, info};

use crate::runner::{Runner, RunnerInstance, RunnerInstances};
use crate::AppState;

#[tauri::command]
pub async fn list_instances(app_state: State<'_, AppState>) -> Result<Vec<Instance>, String> {
    let instances = app_state
        .runner_instances
        .lock()
        .map_err(|e| format!("unable to lock runner instances: {:?}", e))?
        .values()
        .map(|runner| runner.instance.clone())
        .collect();
    Ok(instances)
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
    build: &Build,
    username: &str,
) -> Result<(Runner, oneshot::Receiver<()>), String> {
    static NEXT_ID: AtomicU32 = AtomicU32::new(1);

    let mut runners = instances
        .lock()
        .map_err(|e| format!("unable to lock runner instances: {:?}", e))?;
    let is_starting = |runner: &RunnerInstance| runner.instance.state == InstanceState::Starting;
    if runners.values().any(is_starting) {
        return Err("another instance is still starting".to_string());
    }

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let (terminator, terminated) = oneshot::channel();
    runners.insert(
        id,
        RunnerInstance {
            terminator: Some(terminator),
            instance: Instance {
                id,
                pid: None,
                version: build.mc_version.clone(),
                lb_version: build.lb_version.clone(),
                username: username.to_owned(),
                state: InstanceState::Starting,
            },
        },
    );

    let runner = Runner::new(
        id,
        // A shared mutex for the window object.
        Arc::new(Mutex::new(window)),
        instances.clone(),
    );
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

fn handle_stdout(runner: &Runner, data: &[u8]) -> AnyResult<()> {
    let line = String::from_utf8_lossy(data);
    let line = line.trim_end_matches(['\r', '\n']);
    info!("{}", line);
    output(runner, LogLine::parse(line))
}

fn handle_stderr(runner: &Runner, data: &[u8]) -> AnyResult<()> {
    let line = String::from_utf8_lossy(data);
    let line = line.trim_end_matches(['\r', '\n']);
    error!("{}", line);
    output(runner, LogLine::parse(line))
}

const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(50);

fn handle_progress(runner: &Runner, progress_update: ProgressUpdate) -> AnyResult<()> {
    match &progress_update {
        ProgressUpdate::SetProgress(_) => {
            if runner.should_emit_progress(PROGRESS_EMIT_INTERVAL) {
                runner.emit("progress-update", &progress_update)?;
            }
        }
        ProgressUpdate::SetLabel(Label::DownloadingAsset { .. }) => {
            if runner.should_emit_asset_label(PROGRESS_EMIT_INTERVAL) {
                runner.emit("progress-update", &progress_update)?;
            }
        }
        ProgressUpdate::SetLabel(label) => {
            runner.reset_progress_throttle();
            runner.emit("progress-update", &progress_update)?;
            handle_log(runner, &label.to_string())?;
        }
        ProgressUpdate::SetMax(_) | ProgressUpdate::SetDownloadSpeed(_) => {
            runner.emit("progress-update", &progress_update)?;
        }
    }
    Ok(())
}

fn handle_log(runner: &Runner, msg: &str) -> AnyResult<()> {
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

pub(super) fn handle_error(runner: &Runner, msg: &str) -> AnyResult<()> {
    error!("{}", msg);
    output(
        runner,
        LogLine::Launcher {
            text: msg.to_owned(),
            level: Level::Error,
        },
    )
}

fn output(runner: &Runner, line: LogLine) -> AnyResult<()> {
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
