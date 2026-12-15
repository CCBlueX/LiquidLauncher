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

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::map_into_connection_error;
use crate::{http_client_builder, HTTP_CLIENT};
use anyhow::{ensure, Error, Result};
use backon::{ExponentialBuilder, Retryable};
use reqwest::{Client, RequestBuilder};
use tokio::fs;
use tokio::sync::OnceCell;
use tracing::{debug, warn};

static DOWNLOADED_BYTES: AtomicU64 = AtomicU64::new(0);

pub fn downloaded_bytes() -> u64 {
    DOWNLOADED_BYTES.load(Ordering::Relaxed)
}

/// Download a file using HTTP_CLIENT without any progress tracking
pub async fn download_file_untracked(url: &str, path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref().to_owned();
    let mut response = HTTP_CLIENT.get(url).send().await?.error_for_status()?;

    let mut content = Vec::with_capacity(response.content_length().unwrap_or(0) as usize);
    while let Some(chunk) = response.chunk().await? {
        DOWNLOADED_BYTES.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        content.extend_from_slice(&chunk);
    }

    fs::write(path, content).await?;
    Ok(())
}

pub async fn download_file<F>(url: &str, on_progress: F) -> Result<Vec<u8>>
where
    F: Fn(u64, u64),
{
    debug!("Downloading file {:?}", url);
    download_request(|| Ok(HTTP_CLIENT.get(url.trim())), on_progress).await
}

pub async fn download_request(
    request: impl Fn() -> Result<RequestBuilder>,
    on_progress: impl Fn(u64, u64),
) -> Result<Vec<u8>> {
    download_request_limited(request, u64::MAX, on_progress).await
}

pub async fn download_https(
    url: &str,
    limit: u64,
    on_progress: impl Fn(u64, u64),
) -> Result<Vec<u8>> {
    static CLIENT: OnceCell<Client> = OnceCell::const_new();
    let client = CLIENT
        .get_or_try_init(|| async { http_client_builder().https_only(true).build() })
        .await?;
    download_request_limited(|| Ok(client.get(url)), limit, on_progress).await
}

async fn download_request_limited(
    request: impl Fn() -> Result<RequestBuilder>,
    limit: u64,
    on_progress: impl Fn(u64, u64),
) -> Result<Vec<u8>> {
    let mut response = (|| async { Ok::<_, Error>(request()?.send().await?.error_for_status()?) })
        .retry(ExponentialBuilder::default())
        .notify(|err, dur| {
            warn!("Download failed; retrying in {dur:?}: {err}");
        })
        .await
        .map_err(map_into_connection_error)?;

    debug!("Response received from url");

    ensure!(
        response.status().is_success(),
        "Unexpected HTTP status {}",
        response.status()
    );
    let max_len = response.content_length().unwrap_or(0);
    ensure!(max_len <= limit, "Download exceeds {limit} bytes");
    let mut output = Vec::with_capacity(max_len.min(1024 * 1024) as usize);
    let mut curr_len = 0;

    on_progress(0, max_len);

    debug!("Reading data from response chunk...");
    while let Some(data) = response
        .chunk()
        .await
        .map_err(|e| map_into_connection_error(e.into()))?
    {
        DOWNLOADED_BYTES.fetch_add(data.len() as u64, Ordering::Relaxed);
        curr_len += data.len();
        ensure!(curr_len as u64 <= limit, "Download exceeds {limit} bytes");
        output.extend_from_slice(&data);
        on_progress(curr_len as u64, max_len);
    }

    debug!("Downloaded file");
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::time::timeout;
    use tokio::try_join;

    #[tokio::test]
    async fn bounds_declared_and_chunked_downloads() -> Result<()> {
        let client = Client::builder().no_proxy().build()?;
        for body in [
            "Content-Length: 5\r\n\r\n12345",
            "Transfer-Encoding: chunked\r\n\r\n2\r\n12\r\n3\r\n345\r\n0\r\n\r\n",
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let url = format!("http://{}/", listener.local_addr()?);
            let serve = async {
                let (mut socket, _) = listener.accept().await?;
                let mut lines = BufReader::new(&mut socket).lines();
                while lines
                    .next_line()
                    .await?
                    .is_some_and(|line| !line.is_empty())
                {}
                socket
                    .write_all(format!("HTTP/1.1 200 OK\r\n{body}").as_bytes())
                    .await?;
                Ok::<_, Error>(())
            };
            let download = async {
                let error = download_request_limited(|| Ok(client.get(&url)), 4, |_, _| {})
                    .await
                    .unwrap_err();
                assert!(error.to_string().contains("exceeds 4 bytes"));
                Ok::<_, Error>(())
            };
            timeout(Duration::from_secs(5), async { try_join!(serve, download) }).await??;
        }
        Ok(())
    }
}
