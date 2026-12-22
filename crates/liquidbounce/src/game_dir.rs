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

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tokio::fs;

use crate::client_api_target::CLIENT_EDITION;

/// The game directory of the edition: `<data>/instances/<edition>` (or `<data>/gameDir/<edition>`
/// while a legacy `gameDir` is locked and cannot be renamed yet). Every build of the edition runs
/// in it, whatever branch it was built from.
pub struct GameDir {
    data: PathBuf,
    root: PathBuf,
}

impl GameDir {
    pub fn new(data: impl Into<PathBuf>) -> Self {
        let data = data.into();
        let root = data.join("instances");
        Self { data, root }
    }

    pub async fn open(data: impl Into<PathBuf>) -> Result<Self> {
        let mut game = Self::new(data);
        let old = game.data.join("gameDir");

        let moved = fs::try_exists(&game.root)
            .await
            .with_context(|| format!("Failed to inspect {}", game.root.display()))?;
        if !moved
            && fs::try_exists(&old)
                .await
                .with_context(|| format!("Failed to inspect {}", old.display()))?
        {
            game.root = old;
        }
        Ok(game)
    }

    /// Renames the `gameDir` an older launcher left in `data` to what [`GameDir::root`] is now.
    /// An install that has both keeps both: nothing is merged.
    pub async fn migrate(data: &Path) -> Result<()> {
        let old = data.join("gameDir");
        let new = Self::new(data).root;

        let moved = async {
            if fs::try_exists(&new).await? || !fs::try_exists(&old).await? {
                return Ok(());
            }
            fs::rename(&old, &new).await
        };
        moved
            .await
            .with_context(|| format!("Failed to move {} to {}", old.display(), new.display()))
    }

    pub fn data(&self) -> &Path {
        &self.data
    }

    /// Where the game directories of all editions are (`<data>/instances`, or `<data>/gameDir` if
    /// a legacy directory could not be renamed yet).
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self) -> PathBuf {
        self.root.join(CLIENT_EDITION)
    }

    pub fn mods(&self) -> PathBuf {
        self.path().join("mods")
    }

    /// The LiquidBounce folder: configs, the client account, marketplace items.
    pub fn client(&self) -> PathBuf {
        self.path().join("LiquidBounce")
    }

    pub fn subscriptions(&self) -> PathBuf {
        self.client().join("marketplace.json")
    }

    pub fn item(&self, item_id: u32) -> PathBuf {
        self.client()
            .join("marketplace")
            .join("items")
            .join(item_id.to_string())
    }
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use std::fs::File;

    use super::*;

    #[tokio::test]
    async fn moves_the_game_directories_of_an_older_launcher() -> Result<()> {
        let data = tempfile::tempdir()?;
        fs::create_dir_all(data.path().join("gameDir/nextgen/LiquidBounce")).await?;

        GameDir::migrate(data.path()).await?;

        assert!(!fs::try_exists(data.path().join("gameDir")).await?);
        assert!(fs::try_exists(GameDir::new(data.path()).client()).await?);
        Ok(())
    }

    #[tokio::test]
    async fn leaves_both_alone_when_the_new_directory_exists() -> Result<()> {
        let data = tempfile::tempdir()?;
        fs::create_dir_all(data.path().join("gameDir/legacy")).await?;
        fs::create_dir_all(data.path().join("instances/nextgen")).await?;

        GameDir::migrate(data.path()).await?;

        assert!(fs::try_exists(data.path().join("gameDir/legacy")).await?);
        assert!(!fs::try_exists(data.path().join("instances/legacy")).await?);
        Ok(())
    }

    #[tokio::test]
    async fn does_nothing_on_a_fresh_install() -> Result<()> {
        let data = tempfile::tempdir()?;

        GameDir::migrate(data.path()).await?;

        assert!(!fs::try_exists(data.path().join("instances")).await?);
        Ok(())
    }

    #[tokio::test]
    async fn opens_the_old_directory_until_it_is_moved() -> Result<()> {
        let data = tempfile::tempdir()?;
        assert_eq!(GameDir::open(data.path()).await?.root(), data.path().join("instances"));

        fs::create_dir_all(data.path().join("gameDir/nextgen")).await?;
        assert_eq!(GameDir::open(data.path()).await?.root(), data.path().join("gameDir"));

        GameDir::migrate(data.path()).await?;
        assert_eq!(GameDir::open(data.path()).await?.root(), data.path().join("instances"));
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn leaves_the_old_directory_while_a_file_in_it_is_open() -> Result<()> {
        let data = tempfile::tempdir()?;
        fs::create_dir_all(data.path().join("gameDir/nextgen")).await?;
        let open_file = File::create(data.path().join("gameDir/nextgen/latest.log"))?;

        assert!(GameDir::migrate(data.path()).await.is_err());
        assert_eq!(GameDir::open(data.path()).await?.root(), data.path().join("gameDir"));

        drop(open_file);
        GameDir::migrate(data.path()).await?;
        assert_eq!(GameDir::open(data.path()).await?.root(), data.path().join("instances"));
        Ok(())
    }
}
