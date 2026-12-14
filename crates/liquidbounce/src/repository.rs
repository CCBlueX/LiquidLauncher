use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use liquidlauncher_minecraft::error::LauncherError;
use liquidlauncher_minecraft::progress::ProgressReceiver;
use liquidlauncher_minecraft::utils::{download_file, get_maven_artifact_path};
use tokio::fs;

use crate::client_api::LaunchManifest;

pub async fn repository_jar(
    data: &Path,
    manifest: &LaunchManifest,
    repository: &str,
    artifact: &str,
    progress: &impl ProgressReceiver,
    on_progress: impl Fn(u64, u64),
) -> Result<PathBuf> {
    let maven_path = get_maven_artifact_path(artifact)?;
    let path = data.join("mod_cache").join(&maven_path);
    if path.exists() {
        return Ok(path);
    }

    progress.log(&format!("Downloading {} from {}", artifact, repository));
    let url = format!("{}{}", repository_url(manifest, repository)?, maven_path);
    let contents = download_file(&url, on_progress).await?;

    fs::create_dir_all(path.parent().context("a Maven path has a parent")?).await?;
    fs::write(&path, contents)
        .await
        .with_context(|| format!("Failed to write {}", artifact))?;
    Ok(path)
}

pub fn repository_url<'a>(manifest: &'a LaunchManifest, repository: &str) -> Result<&'a str> {
    let url = manifest.repositories.get(repository).ok_or_else(|| {
        LauncherError::InvalidVersionProfile(format!(
            "There is no repository specified with the name {}",
            repository
        ))
    })?;
    Ok(url)
}
