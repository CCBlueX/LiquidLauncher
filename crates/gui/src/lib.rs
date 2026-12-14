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
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use directories::ProjectDirs;
use liquidbounce::builds::KeptBuild;
use liquidbounce::game_dir::GameDir;

use crate::options::Options;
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

pub enum Folders {
    Options,
    Portable { data: PathBuf, game: GameDir },
}

pub struct AppState {
    pub runner_instances: RunnerInstances,
    /// The build that launches, as fetched last.
    pub build: KeptBuild,
    pub folders: Folders,
}

impl AppState {
    pub fn new(folders: Folders) -> Self {
        Self {
            runner_instances: RunnerInstances::default(),
            build: Mutex::new(None),
            folders,
        }
    }

    pub async fn folders(&self, options: &Options) -> Result<(PathBuf, GameDir), String> {
        match &self.folders {
            Folders::Options => {
                let data = commands::data_directory(options).await?;
                let game = GameDir::new(&data);
                Ok((data, game))
            }
            Folders::Portable { data, game } => Ok((data.clone(), game.clone())),
        }
    }

    pub fn is_portable(&self) -> bool {
        matches!(self.folders, Folders::Portable { .. })
    }

    pub fn config_dir(&self) -> PathBuf {
        match &self.folders {
            Folders::Options => LAUNCHER_DIRECTORY.config_dir().to_path_buf(),
            Folders::Portable { data, .. } => data.clone(),
        }
    }

    pub fn webview_dir(&self) -> Option<PathBuf> {
        match &self.folders {
            Folders::Options => None,
            Folders::Portable { data, .. } => Some(data.join("webview")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AppState, Folders, GameDir, Options};
    use std::path::PathBuf;

    #[tokio::test]
    async fn portable_paths_ignore_launcher_options() {
        let client = PathBuf::from("LiquidBounce");
        let data = client.join("injector");
        let state = AppState::new(Folders::Portable {
            data: data.clone(),
            game: GameDir::at(data.clone(), client.clone()),
        });
        let (root, game) = state.folders(&Options::default()).await.unwrap();
        assert_eq!(root, data);
        assert_eq!(state.config_dir(), data);
        assert_eq!(state.webview_dir(), Some(data.join("webview")));
        assert_eq!(game.path(), data);
        assert_eq!(game.client(), client);
        assert!(AppState::new(Folders::Options).webview_dir().is_none());
    }
}
