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

use std::io;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use backon::{ConstantBuilder, Retryable};
use tokio::fs;
use tokio::try_join;

/// Windows refuses to rename a file or directory while a virus scanner still reads it.
pub(crate) async fn rename(from: &Path, to: &Path) -> io::Result<()> {
    (|| fs::rename(from, to))
        .retry(
            ConstantBuilder::default()
                .with_delay(Duration::from_millis(100))
                .with_max_times(20),
        )
        .await
}

async fn files_equal(a: &Path, b: &Path) -> bool {
    let Ok((meta_a, meta_b)) = try_join!(fs::metadata(a), fs::metadata(b)) else {
        return false;
    };
    if !meta_a.is_file() || !meta_b.is_file() || meta_a.len() != meta_b.len() {
        return false;
    }
    try_join!(fs::read(a), fs::read(b)).is_ok_and(|(a, b)| a == b)
}

pub(crate) async fn copy_if_changed(src: &Path, dest: &Path) -> Result<()> {
    if files_equal(src, dest).await {
        return Ok(());
    }

    // Fabric ignores non-jars, so a failed copy leaves no truncated jar behind.
    let part = dest.with_added_extension("part");
    let copied = async {
        fs::copy(src, &part).await?;
        let _ = fs::remove_file(dest).await;
        rename(&part, dest).await.with_context(|| {
            format!(
                "Failed to replace {}, a running game may still use it",
                dest.display()
            )
        })
    }
    .await;
    if copied.is_err() {
        let _ = fs::remove_file(&part).await;
    }
    copied
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    #[cfg(windows)]
    use std::fs::OpenOptions;
    #[cfg(windows)]
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::SystemTime;

    use tempfile::tempdir;

    use super::*;

    #[tokio::test]
    async fn copies_only_what_changed() -> Result<()> {
        let dir = tempdir()?;
        let src = dir.path().join("source.jar");
        let dest = dir.path().join("LiquidBounce.jar");
        fs::write(&src, b"jar-v1").await?;

        copy_if_changed(&src, &dest).await?;
        assert_eq!(fs::read(&dest).await?, b"jar-v1");

        let past = SystemTime::UNIX_EPOCH + Duration::from_secs(86_400);
        File::options().write(true).open(&dest)?.set_modified(past)?;
        copy_if_changed(&src, &dest).await?;
        assert_eq!(fs::metadata(&dest).await?.modified()?, past);

        fs::write(&src, b"jar-v2").await?;
        copy_if_changed(&src, &dest).await?;
        assert_eq!(fs::read(&dest).await?, b"jar-v2");
        Ok(())
    }

    #[tokio::test]
    async fn replaces_a_read_only_jar() -> Result<()> {
        let dir = tempdir()?;
        let src = dir.path().join("source.jar");
        let dest = dir.path().join("LiquidBounce.jar");
        fs::write(&src, b"jar-v2").await?;
        fs::write(&dest, b"jar-v1").await?;
        let mut permissions = fs::metadata(&dest).await?.permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&dest, permissions).await?;

        copy_if_changed(&src, &dest).await?;
        assert_eq!(fs::read(&dest).await?, b"jar-v2");
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn an_open_jar_blocks_only_changes() -> Result<()> {
        let dir = tempdir()?;
        let src = dir.path().join("source.jar");
        let dest = dir.path().join("LiquidBounce.jar");
        fs::write(&src, b"jar-v1").await?;
        fs::write(&dest, b"jar-v1").await?;

        let jvm_share_mode = 1 | 2;
        let open_jar = OpenOptions::new()
            .read(true)
            .share_mode(jvm_share_mode)
            .open(&dest)?;

        copy_if_changed(&src, &dest).await?;

        fs::write(&src, b"jar-v2").await?;
        assert!(copy_if_changed(&src, &dest).await.is_err());
        assert!(!dest.with_added_extension("part").exists());

        drop(open_jar);
        copy_if_changed(&src, &dest).await?;
        assert_eq!(fs::read(&dest).await?, b"jar-v2");
        Ok(())
    }
}
