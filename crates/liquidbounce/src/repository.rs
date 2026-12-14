use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use liquidlauncher_minecraft::error::LauncherError;
use liquidlauncher_minecraft::progress::ProgressReceiver;
use liquidlauncher_minecraft::utils::{
    download_https, get_maven_artifact_path, sha512, validate_jar,
};
use reqwest::Url;
use tempfile::NamedTempFile;
use tokio::fs::{self, File};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::client_api::LaunchManifest;

const MAX_JAR_SIZE: u64 = 256 * 1024 * 1024;

pub async fn repository_jar(
    data: &Path,
    manifest: &LaunchManifest,
    repository: &str,
    artifact: &str,
    progress: &impl ProgressReceiver,
    on_progress: impl Fn(u64, u64),
) -> Result<PathBuf> {
    let maven_path = get_maven_artifact_path(artifact)?;
    let base = repository_url(manifest, repository)?;
    let url = format!("{}/{}", base.trim_end_matches('/'), maven_path);
    let path = cache_path(data, &maven_path).await?;
    let receipt = path.with_added_extension("sha512");
    let digest = cached_digest(&path).await?;
    if let Some(hash) = &digest {
        let recorded = read_cached(&receipt, 4096).await?;
        if recorded.as_deref() == Some(format!("{hash}  {url}").as_bytes()) {
            return Ok(path);
        }
    }

    let checksum = download_https(&format!("{url}.sha512"), 4096, |_, _| {})
        .await
        .with_context(|| format!("Failed to fetch SHA-512 for {artifact} from {repository}"))?;
    let expected = parse_sha512(&checksum)?;
    if digest.as_ref() != Some(&expected) {
        progress.log(&format!("Downloading {artifact} from {repository}"));
        let contents = download_https(&url, MAX_JAR_SIZE, on_progress).await?;
        install_jar(&path, &contents, &expected)
            .await
            .with_context(|| format!("Failed to install {artifact} from {repository}"))?;
    }
    replace(&receipt, format!("{expected}  {url}").as_bytes()).await?;
    Ok(path)
}

async fn cached_digest(path: &Path) -> Result<Option<String>> {
    let Some(bytes) = read_cached(path, MAX_JAR_SIZE).await? else {
        return Ok(None);
    };
    if validate_jar(&bytes).await.is_err() {
        return Ok(None);
    }
    Ok(Some(sha512(&bytes)))
}

async fn install_jar(path: &Path, contents: &[u8], expected: &str) -> Result<()> {
    ensure!(sha512(contents) == expected, "SHA-512 mismatch");
    validate_jar(contents).await.context("Invalid JAR")?;
    replace(path, contents).await
}

fn parse_sha512(bytes: &[u8]) -> Result<String> {
    let hash = str::from_utf8(bytes)?
        .split_ascii_whitespace()
        .next()
        .unwrap_or_default();
    ensure!(
        hash.len() == 128 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid SHA-512 checksum"
    );
    Ok(hash.to_ascii_lowercase())
}

async fn cache_path(data: &Path, maven_path: &str) -> Result<PathBuf> {
    fs::create_dir_all(data).await?;
    let relative = Path::new("mod_cache").join(maven_path);
    let mut path = data.to_owned();
    for component in relative.parent().context("Missing Maven directory")? {
        path.push(component);
        if let Err(error) = fs::create_dir(&path).await {
            if error.kind() != ErrorKind::AlreadyExists {
                return Err(error.into());
            }
            ensure!(
                fs::symlink_metadata(&path).await?.is_dir(),
                "Invalid cache directory {}",
                path.display()
            );
        }
    }
    Ok(data.join(relative))
}

async fn read_cached(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    let metadata = match fs::symlink_metadata(path).await {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(metadata.is_file(), "Invalid cache file {}", path.display());
    if metadata.len() > limit {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    File::open(path)
        .await?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .await?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

async fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let (file, temp) =
        NamedTempFile::new_in(path.parent().context("Missing cache directory")?)?.into_parts();
    let mut file = File::from_std(file);
    file.write_all(bytes).await?;
    file.flush().await?;
    drop(file);
    temp.persist(path)?;
    Ok(())
}

pub fn repository_url<'a>(manifest: &'a LaunchManifest, repository: &str) -> Result<&'a str> {
    let url = manifest.repositories.get(repository).ok_or_else(|| {
        LauncherError::InvalidVersionProfile(format!(
            "There is no repository specified with the name {}",
            repository
        ))
    })?;
    validate_repository(url)?;
    Ok(url)
}

fn validate_repository(base: &str) -> Result<()> {
    let url = Url::parse(base)?;
    ensure!(
        base.starts_with("https://")
            && !base.starts_with("https:///")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && !base.contains('\\')
            && !base.chars().any(|c| c.is_control() || c.is_whitespace()),
        "Invalid HTTPS repository URL"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_zip::base::write::ZipFileWriter;
    use async_zip::{Compression, ZipEntryBuilder};
    use tempfile::tempdir;
    #[cfg(unix)]
    use tokio::fs::symlink;

    #[test]
    fn only_accepts_https_repository_bases() {
        assert!(validate_repository("https://example.org/releases/").is_ok());
        for base in [
            "http://example.org/",
            "file:///tmp/",
            "https://",
            "https://user:pass@example.org/",
            "https://example.org/?path=",
            "https://example.org/#path",
            "https://example.org/\n",
            "https://example.org\\path",
        ] {
            assert!(validate_repository(base).is_err(), "{base}");
        }
    }

    #[test]
    fn parses_maven_checksums() -> Result<()> {
        let hash = "ab".repeat(64);
        assert_eq!(parse_sha512(hash.as_bytes())?, hash);
        let line = format!("{}  sample.jar\n", hash.to_uppercase());
        assert_eq!(parse_sha512(line.as_bytes())?, hash);
        for invalid in ["", "not a checksum", &hash[..127], &"z".repeat(128)] {
            assert!(parse_sha512(invalid.as_bytes()).is_err());
        }
        Ok(())
    }

    #[tokio::test]
    async fn only_installs_verified_jars() -> Result<()> {
        let dir = tempdir()?;
        let path = cache_path(dir.path(), "org/example/sample/1/sample-1.jar").await?;
        let mut writer = ZipFileWriter::new(Vec::new());
        let entry = ZipEntryBuilder::new("fabric.mod.json".into(), Compression::Stored);
        writer.write_entry_whole(entry, b"{}").await?;
        let jar = writer.close().await?;
        let digest = sha512(&jar);
        install_jar(&path, &jar, &digest).await?;
        assert_eq!(cached_digest(&path).await?.as_ref(), Some(&digest));

        let html = b"<html>not a jar</html>";
        assert!(install_jar(&path, &jar, &sha512(html)).await.is_err());
        assert!(install_jar(&path, html, &sha512(html)).await.is_err());
        assert_eq!(fs::read(&path).await?, jar);
        assert!(read_cached(&path, 8).await?.is_none());
        fs::write(&path, &jar[..jar.len() / 2]).await?;
        assert!(cached_digest(&path).await?.is_none());
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rejects_symlinks_in_the_cache() -> Result<()> {
        let dir = tempdir()?;
        let outside = tempdir()?;
        let path = cache_path(dir.path(), "org/sample.jar").await?;
        symlink(outside.path(), path.parent().unwrap().join("example")).await?;
        assert!(cache_path(dir.path(), "org/example/sample/1/sample-1.jar")
            .await
            .is_err());
        assert!(!outside.path().join("sample").exists());
        symlink(outside.path().join("other.jar"), &path).await?;
        assert!(cached_digest(&path).await.is_err());
        Ok(())
    }
}
