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

use anyhow::{Context, Result};
use tempfile::NamedTempFile;
use tokio::fs::{self, File};
use tokio::io::{AsyncBufReadExt, BufReader};

pub(crate) async fn files_equal(a: &Path, b: &Path) -> io::Result<bool> {
    let (meta_a, meta_b) = match (fs::metadata(a).await, fs::metadata(b).await) {
        (Ok(a), Ok(b)) if a.is_file() && b.is_file() => (a, b),
        _ => return Ok(false),
    };
    if meta_a.len() != meta_b.len() {
        return Ok(false);
    }

    let mut a = BufReader::new(File::open(a).await?);
    let mut b = BufReader::new(File::open(b).await?);

    loop {
        let chunk_a = a.fill_buf().await?;
        let chunk_b = b.fill_buf().await?;
        match (chunk_a.len(), chunk_b.len()) {
            (0, 0) => return Ok(true),
            (0, _) | (_, 0) => return Ok(false),
            (na, nb) => {
                let n = na.min(nb);
                if chunk_a[..n] != chunk_b[..n] {
                    return Ok(false);
                }
                a.consume(n);
                b.consume(n);
            }
        }
    }
}

pub(crate) async fn copy_if_changed(src: &Path, dest: &Path) -> Result<()> {
    if files_equal(src, dest).await.unwrap_or(false) {
        return Ok(());
    }

    let parent = dest
        .parent()
        .context("Destination path has no parent directory")?;
    let staged = NamedTempFile::new_in(parent)?.into_temp_path();
    fs::copy(src, &staged).await?;
    staged.persist(dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use std::fs::OpenOptions;
    #[cfg(unix)]
    use std::fs::Permissions;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    #[cfg(windows)]
    use std::os::windows::fs::OpenOptionsExt;

    use tempfile::tempdir;

    use super::*;

    #[tokio::test]
    async fn copy_if_changed_skips_identical_and_updates_when_different() -> Result<()> {
        let dir = tempdir()?;
        let src = dir.path().join("source.jar");
        let dest_dir = dir.path().join("mods");
        fs::create_dir_all(&dest_dir).await?;
        let dest = dest_dir.join("LiquidBounce.jar");

        let payload = vec![0xAB; 128 * 1024 + 17];
        fs::write(&src, &payload).await?;

        copy_if_changed(&src, &dest).await?;
        assert_eq!(fs::read(&dest).await?, payload);

        #[cfg(unix)]
        {
            // Block creating/renaming temp files in `mods/` to prove identical files skip persist.
            fs::set_permissions(&dest_dir, Permissions::from_mode(0o555)).await?;
            let skip_result = copy_if_changed(&src, &dest).await;
            fs::set_permissions(&dest_dir, Permissions::from_mode(0o755)).await?;
            skip_result?;
        }

        let updated = vec![0xCD; 128 * 1024 + 17];
        fs::write(&src, &updated).await?;
        copy_if_changed(&src, &dest).await?;
        assert_eq!(fs::read(&dest).await?, updated);
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn copy_if_changed_allows_identical_open_jar_on_windows() -> Result<()> {
        let dir = tempdir()?;
        let src = dir.path().join("source.jar");
        let dest = dir.path().join("LiquidBounce.jar");
        fs::write(&src, b"jar-v1").await?;
        fs::write(&dest, b"jar-v1").await?;

        // Match HotSpot's FILE_SHARE_READ | FILE_SHARE_WRITE share mode (without FILE_SHARE_DELETE).
        let open_jar = OpenOptions::new()
            .read(true)
            .share_mode(1 | 2)
            .open(&dest)?;

        copy_if_changed(&src, &dest).await?;

        fs::write(&src, b"jar-v2").await?;
        assert!(copy_if_changed(&src, &dest).await.is_err());

        drop(open_jar);
        copy_if_changed(&src, &dest).await?;
        assert_eq!(fs::read(&dest).await?, b"jar-v2");
        Ok(())
    }
}
