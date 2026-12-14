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
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use std::env::{current_exe, set_var};
use std::fs::create_dir_all;
use std::path::Path;
use std::io::{self, ErrorKind};

use anyhow::{Context, Result};
use liquidbounce::game_dir::GameDir;
use liquidlauncher_gui::commands;
use liquidlauncher_gui::effects::apply_effects;
use liquidlauncher_gui::options::Options;
use liquidlauncher_gui::{AppState, Folders};
use liquidlauncher_minecraft::USER_AGENT;
use tauri_plugin_opener::open_path;
use tokio::fs::remove_dir_all;
use tauri::{generate_context, generate_handler, Builder, Manager, State, WebviewWindowBuilder};
use tracing::info;
use tracing_subscriber::{fmt, EnvFilter};

#[tauri::command]
async fn get_options(app_state: State<'_, AppState>) -> Result<Options, String> {
    Ok(Options::load(&app_state.config_dir()).await.unwrap_or_default())
}

#[tauri::command]
async fn store_options(options: Options, app_state: State<'_, AppState>) -> Result<(), String> {
    options
        .store(&app_state.config_dir())
        .await
        .map_err(|e| format!("unable to store config data: {:?}", e))
}

#[tauri::command]
async fn clear_data(app_state: State<'_, AppState>) -> Result<(), String> {
    clear_downloads(&app_state.config_dir()).await
}

async fn clear_downloads(data: &Path) -> Result<(), String> {
    for folder in ["mod_cache", "modloader", "mods", "tmp"] {
        match remove_dir_all(data.join(folder)).await {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                return Err(format!("unable to clear {folder}: {error}"))
            }
            _ => {}
        }
    }
    Ok(())
}

#[tauri::command]
async fn open_folder(options: Options, app_state: State<'_, AppState>) -> Result<(), String> {
    let (_, game) = app_state.folders(&options).await?;
    open_path(game.client(), None::<&str>).map_err(|e| format!("unable to open the folder: {e}"))
}

fn main() -> Result<()> {
    let _ = USER_AGENT.set(concat!("liquidbounce-injector/", env!("CARGO_PKG_VERSION")).to_owned());
    fmt()
        .with_env_filter(EnvFilter::from(
            "liquidbounce_injector=debug,liquidlauncher_gui=debug,liquidbounce=debug,liquidlauncher_minecraft=debug",
        ))
        .with_writer(io::stdout)
        .init();

    let folder = current_exe()?
        .parent()
        .context("The executable has no folder")?
        .join("LiquidBounce");
    let data = folder.join("injector");
    let temporary = data.join("tmp");
    create_dir_all(&temporary)?;
    for key in ["TMPDIR", "TMP", "TEMP"] {
        set_var(key, &temporary);
    }
    info!("Keeping LiquidBounce in {}", folder.display());

    let game = GameDir::at(data.clone(), folder);
    Builder::default()
        .plugin(tauri_plugin_wayland_nvidia_quirk::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(AppState::new(Folders::Portable { data, game }))
        .setup(|app| {
            let config = &app.config().app.windows[0];
            let mut builder = WebviewWindowBuilder::from_config(app, config)?;
            if let Some(directory) = app.state::<AppState>().webview_dir() {
                builder = builder.data_directory(directory);
            }
            apply_effects(&builder.build()?);
            Ok(())
        })
        .invoke_handler(generate_handler![
            commands::setup_client,
            get_options,
            store_options,
            commands::request_build,
            commands::fetch_changelog,
            commands::list_instances,
            commands::load_client,
            commands::terminate,
            commands::client_account,
            commands::client_account_authenticate,
            commands::client_account_logout,
            commands::request_build_page,
            commands::marketplace::get_marketplace_library,
            commands::marketplace::browse_marketplace,
            commands::marketplace::get_marketplace_item,
            commands::marketplace::install_marketplace_item,
            commands::marketplace::remove_marketplace_item,
            clear_data,
            open_folder
        ])
        .run(generate_context!())
        .context("Failed to run the window")
}

#[cfg(test)]
mod tests {
    use super::clear_downloads;
    use std::fs::{create_dir_all, write};
    use tempfile::tempdir;

    #[tokio::test]
    async fn clearing_downloads_preserves_client_and_options() {
        let root = tempdir().unwrap();
        let data = root.path().join("injector");
        create_dir_all(data.join("mods")).unwrap();
        create_dir_all(root.path().join("mods")).unwrap();
        write(data.join("options.json"), "{}").unwrap();
        clear_downloads(&data).await.unwrap();
        assert!(!data.join("mods").exists());
        assert!(root.path().join("mods").exists());
        assert!(data.join("options.json").exists());
    }
}
