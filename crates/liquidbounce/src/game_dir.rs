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

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::fs;
use tracing::warn;

use crate::client_api_target::CLIENT_EDITION;

const INSTANCES_DIR: &str = "instances";
const LEGACY_DIR: &str = "gameDir";
const RENAME_RETRY_DELAYS: [Duration; 3] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
];

/// The game directory of the edition: `<data>/instances/<edition>` (or `<data>/gameDir/<edition>`
/// while a legacy `gameDir` is locked and cannot be renamed yet). Every build of the edition runs
/// in it, whatever branch it was built from.
pub struct GameDir {
    data: PathBuf,
    root: &'static str,
}

impl GameDir {
    pub fn new(data: impl Into<PathBuf>) -> Self {
        Self {
            data: data.into(),
            root: INSTANCES_DIR,
        }
    }

    /// Where the game directories of all editions are.
    pub fn root(data: &Path) -> PathBuf {
        data.join(INSTANCES_DIR)
    }

    /// Opens the game directory under `data`, moving an older launcher's `gameDir` to
    /// [`GameDir::root`] when possible.
    ///
    /// An install that has both keeps both: nothing is merged. If `gameDir` cannot be renamed
    /// right now (for example because a running game, Explorer, or antivirus holds a handle inside
    /// it on Windows), this keeps using `gameDir` instead of failing or creating an empty
    /// `instances` directory that would strand the user's data.
    pub async fn open(data: impl Into<PathBuf>) -> Result<Self> {
        let data = data.into();
        let old = data.join(LEGACY_DIR);
        let new = Self::root(&data);

        if fs::try_exists(&new)
            .await
            .with_context(|| format!("Failed to inspect {}", new.display()))?
        {
            return Ok(Self::new(data));
        }

        if !fs::try_exists(&old)
            .await
            .with_context(|| format!("Failed to inspect {}", old.display()))?
        {
            return Ok(Self::new(data));
        }

        match rename_with_retry(&old, &new).await {
            Ok(()) => Ok(Self::new(data)),
            Err(error) => {
                if fs::try_exists(&new).await.unwrap_or(false) {
                    return Ok(Self::new(data));
                }

                warn!(
                    "Failed to move {} to {}: {}; continuing with {} until it can be moved",
                    old.display(),
                    new.display(),
                    error,
                    old.display()
                );
                Ok(Self {
                    data,
                    root: LEGACY_DIR,
                })
            }
        }
    }

    pub fn data(&self) -> &Path {
        &self.data
    }

    /// The active root directory for editions (`<data>/instances`, or `<data>/gameDir` if a legacy
    /// directory could not be renamed yet).
    pub fn root_dir(&self) -> PathBuf {
        self.data.join(self.root)
    }

    pub fn path(&self) -> PathBuf {
        self.root_dir().join(CLIENT_EDITION)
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

fn is_transient_rename_error(error: &io::Error) -> bool {
    if error.kind() == ErrorKind::PermissionDenied {
        return true;
    }
    #[cfg(windows)]
    if matches!(error.raw_os_error(), Some(5 | 32)) {
        return true;
    }
    false
}

async fn rename_with_retry(old: &Path, new: &Path) -> io::Result<()> {
    for delay in RENAME_RETRY_DELAYS {
        match fs::rename(old, new).await {
            Ok(()) => return Ok(()),
            Err(error) if is_transient_rename_error(&error) => {
                if fs::try_exists(new).await.unwrap_or(false) {
                    return Ok(());
                }
                tokio::time::sleep(delay).await;
            }
            Err(error) => return Err(error),
        }
    }
    fs::rename(old, new).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn moves_the_game_directories_of_an_older_launcher() -> Result<()> {
        let data = tempfile::tempdir()?;
        fs::create_dir_all(data.path().join("gameDir/nextgen/LiquidBounce")).await?;

        let game = GameDir::open(data.path()).await?;

        assert!(!fs::try_exists(data.path().join("gameDir")).await?);
        assert_eq!(game.root_dir(), GameDir::root(data.path()));
        assert!(fs::try_exists(game.client()).await?);
        Ok(())
    }

    #[tokio::test]
    async fn leaves_both_alone_when_the_new_directory_exists() -> Result<()> {
        let data = tempfile::tempdir()?;
        fs::create_dir_all(data.path().join("gameDir/legacy")).await?;
        fs::create_dir_all(data.path().join("instances/nextgen")).await?;

        let game = GameDir::open(data.path()).await?;

        assert_eq!(game.root_dir(), GameDir::root(data.path()));
        assert!(fs::try_exists(data.path().join("gameDir/legacy")).await?);
        assert!(!fs::try_exists(data.path().join("instances/legacy")).await?);
        Ok(())
    }

    #[tokio::test]
    async fn does_nothing_on_a_fresh_install() -> Result<()> {
        let data = tempfile::tempdir()?;

        let game = GameDir::open(data.path()).await?;

        assert_eq!(game.root_dir(), GameDir::root(data.path()));
        assert!(!fs::try_exists(GameDir::root(data.path())).await?);
        Ok(())
    }

    #[tokio::test]
    async fn handles_concurrent_migration() -> Result<()> {
        let data = tempfile::tempdir()?;
        fs::create_dir_all(data.path().join("gameDir/nextgen/LiquidBounce")).await?;

        let (a, b, c) = tokio::try_join!(
            GameDir::open(data.path()),
            GameDir::open(data.path()),
            GameDir::open(data.path()),
        )?;

        assert_eq!(a.root_dir(), GameDir::root(data.path()));
        assert_eq!(b.root_dir(), GameDir::root(data.path()));
        assert_eq!(c.root_dir(), GameDir::root(data.path()));
        assert!(!fs::try_exists(data.path().join("gameDir")).await?);
        assert!(fs::try_exists(a.client()).await?);
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn falls_back_to_game_dir_when_rename_fails_and_migrates_later() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let data = tempfile::tempdir()?;
        let legacy_client = data.path().join("gameDir/nextgen/LiquidBounce");
        fs::create_dir_all(&legacy_client).await?;

        // Block renaming inside `data` (like a locked `gameDir` on Windows).
        let readonly = std::fs::Permissions::from_mode(0o555);
        let writable = std::fs::Permissions::from_mode(0o755);
        fs::set_permissions(data.path(), readonly).await?;

        let result = async {
            let game = GameDir::open(data.path()).await?;
            // Running as root ignores directory mode bits, so only assert fallback when rename failed.
            if fs::try_exists(data.path().join("gameDir")).await? {
                assert_eq!(game.root_dir(), data.path().join("gameDir"));
                assert_eq!(game.client(), legacy_client);
                assert!(!fs::try_exists(GameDir::root(data.path())).await?);
            }
            Ok::<(), anyhow::Error>(())
        }
        .await;

        fs::set_permissions(data.path(), writable).await?;
        result?;

        let migrated = GameDir::open(data.path()).await?;
        assert_eq!(migrated.root_dir(), GameDir::root(data.path()));
        assert!(!fs::try_exists(data.path().join("gameDir")).await?);
        assert!(fs::try_exists(migrated.client()).await?);
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn falls_back_to_game_dir_while_file_is_open_and_migrates_later() -> Result<()> {
        let data = tempfile::tempdir()?;
        let legacy_client = data.path().join("gameDir/nextgen/LiquidBounce");
        fs::create_dir_all(&legacy_client).await?;

        let open_handle = std::fs::File::create(legacy_client.join("lock"))?;
        let game = GameDir::open(data.path()).await?;
        assert_eq!(game.root_dir(), data.path().join("gameDir"));
        assert_eq!(game.client(), legacy_client);
        assert!(!fs::try_exists(GameDir::root(data.path())).await?);

        drop(open_handle);

        let migrated = GameDir::open(data.path()).await?;
        assert_eq!(migrated.root_dir(), GameDir::root(data.path()));
        assert!(!fs::try_exists(data.path().join("gameDir")).await?);
        assert!(fs::try_exists(migrated.client()).await?);
        Ok(())
    }
}
