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
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use std::io;

use anyhow::Result;
use liquidlauncher_gui::LAUNCHER_DIRECTORY;
use liquidlauncher_minecraft::{mkdir, USER_AGENT};
use liquidlauncher_minecraft::utils::{clean_directory, ARCHITECTURE, OS, OS_VERSION};
use tracing::{debug, debug_span, error, info};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::{fmt, EnvFilter};

use crate::gui::gui_main;

mod gui;

const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn main() -> Result<()> {
    let _ = USER_AGENT.set(format!("liquidlauncher/{LAUNCHER_VERSION}"));
    let logs = LAUNCHER_DIRECTORY.data_dir().join("logs");
    if let Err(e) = clean_directory(&logs, 7) {
        error!("Failed to clear log folder: {:?}", e);
    }

    let file_appender = tracing_appender::rolling::daily(logs, "launcher.log");

    let subscriber = tracing_subscriber::registry()
        .with(EnvFilter::from(
            "liquidlauncher=debug,liquidlauncher_gui=debug,liquidbounce=debug,liquidlauncher_minecraft=debug",
        ))
        .with(
            fmt::Layer::new()
                .with_ansi(true)
                .with_writer(io::stdout),
        )
        .with(
            fmt::Layer::new()
                .with_ansi(false)
                .with_writer(file_appender),
        );
    tracing::subscriber::set_global_default(subscriber).expect("Unable to set a global subscriber");

    {
        let span = debug_span!("startup");
        let _guard = span.enter();

        info!(parent: &span, "Starting LiquidLauncher v{}", LAUNCHER_VERSION);
        info!(parent: &span, "OS: {:} {:} {:}", OS, *ARCHITECTURE, OS_VERSION.to_string());

        // application directory
        info!(parent: &span, "Creating application directory");
        debug!(parent: &span, "Application directory: {:?}", LAUNCHER_DIRECTORY.data_dir());
        debug!(parent: &span, "Config directory: {:?}", LAUNCHER_DIRECTORY.config_dir());
        mkdir!(LAUNCHER_DIRECTORY.data_dir());
        mkdir!(LAUNCHER_DIRECTORY.config_dir());

        info!(parent: &span, "Starting GUI using Tauri framework {}", tauri::VERSION);
    }

    // Start the GUI
    gui_main();

    info!("Launcher exited");
    Ok(())
}
