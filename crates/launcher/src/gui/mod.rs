/*
 * This file is part of LiquidLauncher (https://github.com/CCBlueX/LiquidLauncher)
 *
 * Copyright (c) 2015 - 2024 CCBlueX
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

use std::sync::Mutex;

use commands::*;
use liquidlauncher_gui::effects::apply_effects;
use tauri::Manager;

use liquidbounce::builds::KeptBuild;
use liquidlauncher_gui::runner::RunnerInstances;

pub struct AppState {
    pub runner_instances: RunnerInstances,
    /// The build that launches, as fetched last.
    pub build: KeptBuild,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            runner_instances: RunnerInstances::default(),
            build: Mutex::new(None),
        }
    }
}

mod commands;

/// Runs the GUI and returns when the window is closed.
pub fn gui_main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_wayland_nvidia_quirk::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(AppState::new())
        .setup(|app| {
            let Some(window) = app.get_webview_window("main") else {
                return Ok(());
            };

            apply_effects(&window);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            setup_client,
            check_system,
            sys_memory,
            sys_locale,
            get_languages,
            get_translation,
            get_options,
            store_options,
            request_build,
            request_build_page,
            get_java_distributions,
            request_mods,
            run_client,
            list_instances,
            list_accounts,
            select_account,
            add_microsoft_webview,
            add_microsoft_device_code,
            add_offline,
            add_session,
            remove_account,
            offline_login_allowed,
            client_account,
            client_account_authenticate,
            client_account_logout,
            refresh,
            fetch_blog_posts,
            fetch_changelog,
            clear_data,
            default_data_folder_path,
            terminate,
            get_launcher_version,
            get_custom_mods,
            install_custom_mod,
            delete_custom_mod,
            get_minecraft_installation,
            check_for_updates,
            get_marketplace_library,
            browse_marketplace,
            get_marketplace_item,
            install_marketplace_item,
            remove_marketplace_item,
            modrinth_search,
            modrinth_install
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
