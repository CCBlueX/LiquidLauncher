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
use std::sync::{LazyLock, Mutex};

use directories::ProjectDirs;
use liquidbounce::builds::KeptBuild;
use liquidbounce::instance::InstanceState;

use crate::runner::RunnerInstances;

pub mod commands;
pub mod effects;
pub mod options;
pub mod runner;
pub mod translations;
pub mod webview;

pub static LAUNCHER_DIRECTORY: LazyLock<ProjectDirs> = LazyLock::new(|| {
    ProjectDirs::from("net", "CCBlueX", "LiquidLauncher").expect("no application directory")
});

#[derive(Default)]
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

    pub fn has_instances(&self) -> bool {
        !self.runner_instances.lock().unwrap().is_empty()
    }

    pub fn is_playing(&self) -> bool {
        let instances = self.runner_instances.lock().unwrap();
        instances
            .values()
            .any(|runner| runner.instance.state == InstanceState::Started)
    }
}
