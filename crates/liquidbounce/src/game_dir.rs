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
use tracing::warn;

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

    /// Opens the game directory under `data`, moving an older launcher's `gameDir` to
    /// `<data>/instances` when possible.
    ///
    /// An install that has both keeps both: nothing is merged. If `gameDir` cannot be renamed
    /// right now (for example because a running game, Explorer, or antivirus holds a handle inside
    /// it on Windows), this keeps using `gameDir` instead of failing or creating an empty
    /// `instances` directory that would strand the user's data.
    pub async fn open(data: impl Into<PathBuf>) -> Result<Self> {
        let target = Self::new(data);
        let old = target.data.join("gameDir");

        if fs::try_exists(&target.root)
            .await
            .with_context(|| format!("Failed to inspect {}", target.root.display()))?
        {
            return Ok(target);
        }

        if !fs::try_exists(&old)
            .await
            .with_context(|| format!("Failed to inspect {}", old.display()))?
        {
            return Ok(target);
        }

        match fs::rename(&old, &target.root).await {
            Ok(()) => Ok(target),
            Err(error) => {
                if fs::try_exists(&target.root).await.unwrap_or(false) {
                    return Ok(target);
                }

                warn!(
                    "Failed to move {} to {}: {}; continuing with {} until it can be moved",
                    old.display(),
                    target.root.display(),
                    error,
                    old.display()
                );
                Ok(Self {
                    data: target.data,
                    root: old,
                })
            }
        }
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
    #[cfg(unix)]
    use std::fs::Permissions;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    use tempfile::tempdir;
    use tokio::try_join;

    use super::*;

    #[tokio::test]
    async fn moves_the_game_directories_of_an_older_launcher() -> Result<()> {
        let data = tempdir()?;
        fs::create_dir_all(data.path().join("gameDir/nextgen/LiquidBounce")).await?;

        let game = GameDir::open(data.path()).await?;

        assert!(!fs::try_exists(data.path().join("gameDir")).await?);
        assert_eq!(game.root(), data.path().join("instances"));
        assert!(fs::try_exists(game.client()).await?);
        Ok(())
    }

    #[tokio::test]
    async fn leaves_both_alone_when_the_new_directory_exists() -> Result<()> {
        let data = tempdir()?;
        fs::create_dir_all(data.path().join("gameDir/legacy")).await?;
        fs::create_dir_all(data.path().join("instances/nextgen")).await?;

        let game = GameDir::open(data.path()).await?;

        assert_eq!(game.root(), data.path().join("instances"));
        assert!(fs::try_exists(data.path().join("gameDir/legacy")).await?);
        assert!(!fs::try_exists(data.path().join("instances/legacy")).await?);
        Ok(())
    }

    #[tokio::test]
    async fn does_nothing_on_a_fresh_install() -> Result<()> {
        let data = tempdir()?;

        let game = GameDir::open(data.path()).await?;

        assert_eq!(game.root(), data.path().join("instances"));
        assert!(!fs::try_exists(game.root()).await?);
        Ok(())
    }

    #[tokio::test]
    async fn handles_concurrent_migration() -> Result<()> {
        let data = tempdir()?;
        fs::create_dir_all(data.path().join("gameDir/nextgen/LiquidBounce")).await?;

        let (a, b, c) = try_join!(
            GameDir::open(data.path()),
            GameDir::open(data.path()),
            GameDir::open(data.path()),
        )?;

        let instances = data.path().join("instances");
        assert_eq!(a.root(), instances);
        assert_eq!(b.root(), instances);
        assert_eq!(c.root(), instances);
        assert!(!fs::try_exists(data.path().join("gameDir")).await?);
        assert!(fs::try_exists(a.client()).await?);
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn falls_back_to_game_dir_when_rename_fails_and_migrates_later() -> Result<()> {
        let data = tempdir()?;
        let legacy_client = data.path().join("gameDir/nextgen/LiquidBounce");
        fs::create_dir_all(&legacy_client).await?;

        // Block renaming inside `data` (like a locked `gameDir` on Windows).
        fs::set_permissions(data.path(), Permissions::from_mode(0o555)).await?;

        let result: Result<()> = async {
            let game = GameDir::open(data.path()).await?;
            // Running as root ignores directory mode bits, so only assert fallback when rename failed.
            if fs::try_exists(data.path().join("gameDir")).await? {
                assert_eq!(game.root(), data.path().join("gameDir"));
                assert_eq!(game.client(), legacy_client);
                assert!(!fs::try_exists(data.path().join("instances")).await?);
            }
            Ok(())
        }
        .await;

        fs::set_permissions(data.path(), Permissions::from_mode(0o755)).await?;
        result?;

        let migrated = GameDir::open(data.path()).await?;
        assert_eq!(migrated.root(), data.path().join("instances"));
        assert!(!fs::try_exists(data.path().join("gameDir")).await?);
        assert!(fs::try_exists(migrated.client()).await?);
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn falls_back_to_game_dir_while_file_is_open_and_migrates_later() -> Result<()> {
        let data = tempdir()?;
        let legacy_client = data.path().join("gameDir/nextgen/LiquidBounce");
        fs::create_dir_all(&legacy_client).await?;

        let open_handle = File::create(legacy_client.join("lock"))?;
        let game = GameDir::open(data.path()).await?;
        assert_eq!(game.root(), data.path().join("gameDir"));
        assert_eq!(game.client(), legacy_client);
        assert!(!fs::try_exists(data.path().join("instances")).await?);

        drop(open_handle);

        let migrated = GameDir::open(data.path()).await?;
        assert_eq!(migrated.root(), data.path().join("instances"));
        assert!(!fs::try_exists(data.path().join("gameDir")).await?);
        assert!(fs::try_exists(migrated.client()).await?);
        Ok(())
    }
}
