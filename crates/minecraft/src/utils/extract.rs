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

use anyhow::{Context, Result};
use async_compression::tokio::bufread::GzipDecoder;
use async_zip::base::read1::seek::ZipArchiveReader;
use std::path::{Path, PathBuf};
use tokio::fs::{create_dir_all, OpenOptions};
use tokio::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeek, BufReader};
use tokio_util::compat::{FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};

/// Extracts everything from the ZIP archive to the output directory
///
/// Taken from https://github.com/Majored/rs-async-zip/blob/main/examples/file_extraction.rs
pub async fn zip_extract<R>(archive: R, out_dir: &Path) -> Result<()>
where
    R: AsyncRead + AsyncSeek + Unpin,
{
    let mut reader = ZipArchiveReader::open(BufReader::new(archive).compat()).await?;
    for index in 0..reader.cdrs().len() {
        let file_name = reader.cdrs()[index]
            .insecure_file_name
            .as_str()
            .context("A ZIP entry name is not UTF-8")?
            .to_owned();

        let path = out_dir.join(sanitize_file_path(&file_name));
        // If the filename of the entry ends with '/', it is treated as a directory.
        // This is implemented by previous versions of this crate and the Python Standard Library.
        // https://docs.rs/async_zip/0.0.8/src/async_zip/read/mod.rs.html#63-65
        // https://github.com/python/cpython/blob/820ef62833bd2d84a141adedd9a05998595d6b6d/Lib/zipfile.py#L528
        let entry_is_dir = file_name.ends_with('/');

        let mut entry_reader = reader.file(index).await?.compat();

        if entry_is_dir {
            // The directory may have been created if iteration is out of order.
            if !path.exists() {
                create_dir_all(&path).await?;
            }
        } else {
            // Creates parent directories. They may not exist if iteration is out of order
            // or the archive does not contain directory entries.
            let parent = path.parent().unwrap();
            if !parent.is_dir() {
                create_dir_all(parent).await?;
            }

            let mut writer = OpenOptions::new()
                .write(true)
                .create(true)
                .open(&path)
                .await
                .context("Failed to create extracted file")?;
            io::copy(&mut entry_reader, &mut writer).await?;
        }
    }
    Ok(())
}

/// The contents of the first ZIP entry whose name `matches`, if there is one.
pub async fn zip_entry<R>(archive: R, matches: impl Fn(&str) -> bool) -> Result<Option<Vec<u8>>>
where
    R: AsyncRead + AsyncSeek + Unpin,
{
    let mut reader = ZipArchiveReader::open(BufReader::new(archive).compat()).await?;
    let Some(index) = reader
        .cdrs()
        .iter()
        .position(|cdr| cdr.insecure_file_name.as_str().is_some_and(&matches))
    else {
        return Ok(None);
    };
    let mut contents = Vec::new();
    reader.file(index).await?.compat().read_to_end(&mut contents).await?;
    Ok(Some(contents))
}

pub async fn tar_gz_extract<R>(archive: R, out_dir: &Path) -> Result<()>
where
    R: AsyncRead + AsyncSeek + Unpin,
{
    let decoder = GzipDecoder::new(BufReader::new(archive));
    let mut ar = tokio_tar::Archive::new(decoder);
    ar.unpack(out_dir).await?;
    Ok(())
}

/// Returns a relative path without reserved names, redundant separators, ".", or "..".
fn sanitize_file_path(path: &str) -> PathBuf {
    // Replaces backwards slashes
    path.replace('\\', "/")
        // Sanitizes each component
        .split('/')
        .map(sanitize_filename::sanitize)
        .collect()
}
