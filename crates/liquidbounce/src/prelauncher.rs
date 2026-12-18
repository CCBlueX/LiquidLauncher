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

use std::future::Future;
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use tempfile::NamedTempFile;
use tokio::fs;
use tokio::io::AsyncReadExt;
use tracing::*;

use crate::client_api::{Client, LaunchManifest, LoaderMod, LoaderSubsystem, ModSource};
use crate::fabric;
#[cfg(feature = "marketplace")]
use crate::marketplace;
use crate::auth::ClientAccount;
use liquidlauncher_minecraft::error::LauncherError;
use crate::game_dir::GameDir;
use liquidlauncher_minecraft::launcher;
use liquidlauncher_minecraft::launcher::{JavaRequirement, LauncherData, StartParameter};
use liquidlauncher_minecraft::progress::{
    get_max, get_progress, Label, ProgressReceiver, ProgressUpdate, ProgressUpdateSteps,
};
use liquidlauncher_minecraft::version::{VersionManifest, VersionProfile};
use liquidlauncher_minecraft::utils::{download_request, is_safe_filename, zip_entry};
pub use crate::repository::{repository_jar, repository_url};
use liquidlauncher_minecraft::HTTP_CLIENT;

use backon::{ExponentialBuilder, Retryable};

pub trait DownloadPage: Send + Sync + Sized {
    fn open(launcher_data: &LauncherData<Self>, url: &str) -> impl Future<Output = Result<String>>;
}

///
/// Prelaunching client
///
pub async fn launch<D: DownloadPage + Clone + 'static>(
    game: &GameDir,
    launch_manifest: LaunchManifest,
    client: &Client,
    client_account: &Option<ClientAccount>,
    mut launching_parameter: StartParameter,
    additional_mods: Vec<LoaderMod>,
    fabric_loader_override: Option<String>,
    launcher_data: LauncherData<D>,
) -> Result<()> {
    // Starts the speed meter, kills it when the launch is completed.
    let _speed_meter = launcher_data.start_speed_meter();

    launcher_data.progress_update(ProgressUpdate::set_max());
    launcher_data.progress_update(ProgressUpdate::SetProgress(0));
    launcher_data.progress_update(ProgressUpdate::SetLabel(Label::LoadingVersionManifest));

    let mc_version_manifest = VersionManifest::fetch
        .retry(ExponentialBuilder::default())
        .notify(|err, dur| {
            launcher_data.log(&format!(
                "Failed to load version manifest. Retrying in {:?}. Error: {}",
                dur, err
            ));
        })
        .await?;

    let build = &launch_manifest.build;
    let subsystem = &launch_manifest.subsystem;

    let manifest_url = match subsystem {
        LoaderSubsystem::Fabric { manifest, .. } => {
            let chosen_loader = setup_fabric_mods(
                game,
                &launch_manifest,
                &additional_mods,
                fabric_loader_override,
                client,
                client_account,
                &launcher_data,
            )
            .await?;

            launcher_data.progress_update(ProgressUpdate::SetLabel(Label::LoadingVersionProfile));
            manifest
                .replace("{MINECRAFT_VERSION}", &build.mc_version)
                .replace("{FABRIC_LOADER_VERSION}", &chosen_loader)
        }
        LoaderSubsystem::Forge { manifest, .. } => {
            setup_mods(
                game,
                &launch_manifest,
                &additional_mods,
                client,
                client_account,
                &launcher_data,
            )
            .await?;

            launcher_data.progress_update(ProgressUpdate::SetLabel(Label::LoadingVersionProfile));
            manifest.clone()
        }
    };
    let mut version = (|| async { VersionProfile::load(&manifest_url).await })
        .retry(ExponentialBuilder::default())
        .notify(|err, dur| {
            launcher_data.log(&format!(
                "Failed to load version profile: {}. Retrying in {:?}. Error: {}",
                manifest_url, dur, err
            ));
        })
        .await?;

    if let Some(inherited_version) = &version.inherits_from {
        let url = mc_version_manifest
            .versions
            .iter()
            .find(|x| &x.id == inherited_version)
            .map(|x| &x.url)
            .ok_or_else(|| {
                LauncherError::InvalidVersionProfile(format!(
                    "unable to find inherited version manifest {}",
                    inherited_version
                ))
            })?;

        debug!(
            "Determined {}'s download url to be {}",
            inherited_version, url
        );
        launcher_data.log(&format!(
            "Downloading inherited version {}...",
            inherited_version
        ));

        let parent_version = (|| async { VersionProfile::load(url).await })
            .retry(ExponentialBuilder::default())
            .notify(|err, dur| {
                launcher_data.log(&format!(
                    "Failed to load inherited version profile: {}. Retrying in {:?}. Error: {}",
                    inherited_version, dur, err
                ));
            })
            .await?;
        version.merge(parent_version)?;
    }
    version.apply_library_patches(&launch_manifest.library_patches);

    launcher_data.progress_update(ProgressUpdate::SetLabel(Label::LaunchingBuild {
        commit: launch_manifest.build.commit_id.clone(),
    }));
    launching_parameter.jvm_args.splice(
        0..0,
        [
            format!("-Dnet.ccbluex.liquidbounce.api.url={}", client.url()),
            format!("-Dnet.ccbluex.liquidbounce.api.secure={}", client.is_secure()),
            format!("-Dnet.ccbluex.liquidbounce.api.token={}", client.session_token()),
        ],
    );
    launcher::launch(
        game.data(),
        &game.path(),
        JavaRequirement {
            major: launch_manifest.build.jre_version,
            preferred: launch_manifest.build.jre_distribution.as_ref(),
            packages: &launch_manifest.java_packages,
        },
        version,
        launching_parameter,
        launcher_data,
    )
    .await?;
    Ok(())
}

fn merge_mods(manifest_mods: &[LoaderMod], additional_mods: &[LoaderMod]) -> Vec<LoaderMod> {
    let mut merged = Vec::with_capacity(manifest_mods.len() + additional_mods.len());

    for manifest_mod in manifest_mods {
        if !manifest_mod.required && additional_mods.iter().any(|m| m.name == manifest_mod.name) {
            continue;
        }
        merged.push(manifest_mod.clone());
    }

    for additional_mod in additional_mods {
        if manifest_mods
            .iter()
            .any(|m| m.required && m.name == additional_mod.name)
        {
            continue;
        }
        merged.push(additional_mod.clone());
    }

    merged
}

fn is_fabric_api_mod(loader_mod: &LoaderMod) -> bool {
    if loader_mod.name == "Fabric API" {
        return true;
    }
    match &loader_mod.source {
        ModSource::Repository { artifact, .. } => {
            artifact.starts_with("maven.modrinth:fabric-api:")
                || artifact.starts_with("maven.modrinth:P7dR8mSH:")
        }
        _ => false,
    }
}

async fn setup_fabric_mods<D: DownloadPage>(
    game: &GameDir,
    manifest: &LaunchManifest,
    additional_mods: &[LoaderMod],
    fabric_loader_override: Option<String>,
    client: &Client,
    client_account: &Option<ClientAccount>,
    launcher_data: &LauncherData<D>,
) -> Result<String> {
    let build = &manifest.build;
    let (mut fabric_api_mods, other_mods): (Vec<LoaderMod>, Vec<LoaderMod>) =
        merge_mods(&manifest.mods, additional_mods)
            .into_iter()
            .partition(is_fabric_api_mod);

    clear_mods(game).await?;
    retrieve_and_copy_mods(
        game,
        manifest,
        &other_mods,
        client,
        client_account,
        launcher_data,
    )
    .await?;

    // Add-ons are ordinary Fabric mods and belong in the directory clear_mods just emptied.
    // A failure here must not stop the game from starting.
    #[cfg(feature = "marketplace")]
    if let Err(error) =
        marketplace::stage_addons(client, game, build, launcher_data).await
    {
        warn!("Failed to stage marketplace add-ons: {:?}", error);
    }

    let mut constraints = fabric::read_dir_constraints(&game.mods()).await;

    if !fabric_api_mods.is_empty() {
        let build_api_version = &build.subsystem_specific_data.fabric_api_version;
        if !build_api_version.is_empty() && constraints.satisfies_api(build_api_version) {
            info!(
                "Keeping build default Fabric API {} (satisfies all mod constraints)",
                build_api_version
            );
            launcher_data.log(&format!("Using Fabric API {}", build_api_version));
        } else {
            match fabric::fetch_api_versions(&build.mc_version).await {
                Ok(available) => {
                    match fabric::resolve_fabric_api(build_api_version, &constraints, &available) {
                        Some(resolved) => {
                            info!(
                                "Resolved Fabric API version {} (build default: {})",
                                resolved.version_number, build_api_version
                            );
                            launcher_data
                                .log(&format!("Using Fabric API {}", resolved.version_number));
                            if resolved.version_number != *build_api_version
                                && manifest.repositories.contains_key("modrinth")
                            {
                                for api_mod in &mut fabric_api_mods {
                                    api_mod.source = ModSource::Repository {
                                        repository: "modrinth".to_owned(),
                                        artifact: format!(
                                            "maven.modrinth:P7dR8mSH:{}",
                                            resolved.version_id
                                        ),
                                    };
                                }
                            }
                        }
                        None => {
                            warn!(
                                "No compatible Fabric API version found for MC {} (build default: {}); keeping default",
                                build.mc_version, build_api_version
                            );
                        }
                    }
                }
                Err(err) => {
                    warn!(
                        "Failed to fetch Fabric API versions for MC {}: {:?}; keeping build default {}",
                        build.mc_version, err, build_api_version
                    );
                }
            }
        }

        retrieve_and_copy_mods(
            game,
            manifest,
            &fabric_api_mods,
            client,
            client_account,
            launcher_data,
        )
        .await?;

        for api_mod in &fabric_api_mods {
            if !api_mod.required && !api_mod.enabled {
                continue;
            }
            let jar_path = game.mods().join(format!("{}.jar", api_mod.name));
            match fabric::read_jar_constraints(&jar_path).await {
                Ok(Some(api_constraints)) => constraints.merge(api_constraints),
                Ok(None) => {}
                Err(err) => {
                    warn!(
                        "Failed to read fabric.mod.json from {}: {:?}",
                        jar_path.display(),
                        err
                    );
                }
            }
        }
    }

    let build_loader_version = &build.subsystem_specific_data.fabric_loader_version;
    let chosen_loader = match fabric_loader_override.filter(|v| !v.trim().is_empty()) {
        Some(override_version) => {
            info!("Using overridden Fabric Loader version {}", override_version);
            launcher_data.log(&format!(
                "Using Fabric Loader {} (override)",
                override_version
            ));
            override_version
        }
        None => match fabric::fetch_loader_versions(&build.mc_version).await {
            Ok(available) => {
                match fabric::resolve_fabric_loader(build_loader_version, &constraints, &available)
                {
                    Some(resolved) => {
                        info!(
                            "Resolved Fabric Loader version {} (build default: {})",
                            resolved.version, build_loader_version
                        );
                        launcher_data.log(&format!("Using Fabric Loader {}", resolved.version));
                        resolved.version.clone()
                    }
                    None => {
                        warn!(
                            "No compatible stable Fabric Loader version found for MC {} (build default: {}); keeping default",
                            build.mc_version, build_loader_version
                        );
                        build_loader_version.clone()
                    }
                }
            }
            Err(err) => {
                warn!(
                    "Failed to fetch Fabric Loader versions for MC {}: {:?}; keeping build default {}",
                    build.mc_version, err, build_loader_version
                );
                build_loader_version.clone()
            }
        },
    };

    Ok(chosen_loader)
}

pub async fn setup_mods<D: DownloadPage>(
    game: &GameDir,
    manifest: &LaunchManifest,
    additional_mods: &[LoaderMod],
    client: &Client,
    client_account: &Option<ClientAccount>,
    launcher_data: &LauncherData<D>,
) -> Result<()> {
    let mods = merge_mods(&manifest.mods, additional_mods);
    clear_mods(game).await?;
    retrieve_and_copy_mods(
        game,
        manifest,
        &mods,
        client,
        client_account,
        launcher_data,
    )
    .await?;

    // Add-ons are ordinary Fabric mods and belong in the directory clear_mods just emptied.
    // A failure here must not stop the game from starting.
    #[cfg(feature = "marketplace")]
    if let Err(error) =
        marketplace::stage_addons(client, game, &manifest.build, launcher_data).await
    {
        warn!("Failed to stage marketplace add-ons: {:?}", error);
    }
    Ok(())
}

pub async fn clear_mods(game: &GameDir) -> Result<()> {
    let mods_path = game.mods();

    if !mods_path.exists() {
        return Ok(());
    }

    // Clear mods directory
    let mut mods_read = fs::read_dir(&mods_path).await?;
    while let Some(entry) = mods_read.next_entry().await? {
        if entry.file_type().await?.is_file() {
            let _ = fs::remove_file(entry.path()).await;
        }
    }
    Ok(())
}

/// Where the custom mods of a branch and Minecraft version are kept.
pub fn custom_mods_directory(data: &Path, branch: &str, mc_version: &str) -> PathBuf {
    data.join("custom_mods").join(format!("{}-{}", branch, mc_version))
}

pub async fn retrieve_and_copy_mods<D: DownloadPage>(
    game: &GameDir,
    manifest: &LaunchManifest,
    mods: &[LoaderMod],
    client: &Client,
    client_account: &Option<ClientAccount>,
    launcher_data: &LauncherData<D>,
) -> Result<()> {
    let data = game.data();
    let mod_cache_path = data.join("mod_cache");
    let mod_custom_path =
        custom_mods_directory(data, &manifest.build.branch, &manifest.build.mc_version);
    let mods_path = game.mods();

    fs::create_dir_all(&mod_cache_path).await.with_context(|| {
        format!(
            "Failed to create mod cache directory {}",
            mod_cache_path.display()
        )
    })?;
    fs::create_dir_all(&mods_path)
        .await
        .with_context(|| format!("Failed to create mods directory {}", mods_path.display()))?;
    fs::create_dir_all(&mod_custom_path)
        .await
        .with_context(|| {
            format!(
                "Failed to create custom mods directory {}",
                mod_custom_path.display()
            )
        })?;

    // Download and copy mods
    let max = get_max(mods.len());

    for (mod_idx, current_mod) in mods.iter().enumerate() {
        // Skip mods that are not needed
        if !current_mod.required && !current_mod.enabled {
            continue;
        }

        if let ModSource::Local { file_name } = &current_mod.source {
            let path = mod_custom_path.join(file_name);

            // Check if local mod exists
            if !path.exists() {
                error!("File of local mod {} does not exist", current_mod.name);
                continue;
            }

            copy_if_changed(&path, &mods_path.join(file_name))
                .await
                .with_context(|| format!("Failed to copy custom mod {}", current_mod.name))?;
            launcher_data.progress_update(ProgressUpdate::SetLabel(Label::CopiedCustomMod {
                name: current_mod.name.clone(),
            }));
            continue;
        }

        let filename = format!("{}.jar", current_mod.name);
        ensure!(is_safe_filename(&filename), "Invalid mod filename: {filename}");
        launcher_data.progress_update(ProgressUpdate::SetLabel(Label::DownloadingRecommendedMod {
            name: current_mod.name.clone(),
        }));

        let current_mod_path = match &current_mod.source {
            ModSource::Repository {
                repository,
                artifact,
            } => {
                repository_jar(data, manifest, repository, artifact, launcher_data, |a, b| {
                    launcher_data.progress_update(ProgressUpdate::set_for_step(
                        ProgressUpdateSteps::DownloadLiquidBounceMods,
                        get_progress(mod_idx, a, b),
                        max,
                    ))
                })
                .await?
            }
            source => mod_cache_path.join(source.get_path()?),
        };

        // Do we need to download the mod?
        if !current_mod_path.exists() {
            // Make sure that the parent directory exists
            fs::create_dir_all(&current_mod_path.parent().unwrap()).await?;

            let contents = match &current_mod.source {
                ModSource::SkipAd {
                    skip_id,
                    url,
                    extract, ..
                } => {
                    launcher_data.log(&format!(
                        "Opening download page for mod {} on {}",
                        current_mod.name, url
                    ));
                    launcher_data.progress_update(ProgressUpdate::SetLabel(Label::OpeningModDownloadPage {
                        name: current_mod.name.clone(),
                    }));

                    let (url, account) = match client_account {
                        Some(account) => (format!("{}/files/skips/{skip_id}", client.url()), Some(account)),
                        None => {
                            let pid = D::open(launcher_data, url).await?;
                            (format!("{}/files/{pid}", client.url()), None)
                        }
                    };
                    launcher_data.progress_update(ProgressUpdate::SetLabel(Label::DownloadingMod {
                        name: current_mod.name.clone(),
                    }));
                    
                    let retrieved_bytes = download_request(|| {
                        let request = HTTP_CLIENT.get(&url);
                        match account {
                            Some(account) => account.authenticate_request(request),
                            None => Ok(request),
                        }
                    }, |a, b| {
                        launcher_data.progress_update(ProgressUpdate::set_for_step(
                            ProgressUpdateSteps::DownloadLiquidBounceMods,
                            get_progress(mod_idx, a, b),
                            max,
                        ))
                    })
                    .await?;

                    // Extract bytes
                    if *extract {
                        // Find .JAR file in archive
                        zip_entry(Cursor::new(retrieved_bytes), |name| name.ends_with(".jar"))
                            .await?
                            .ok_or_else(|| {
                                LauncherError::InvalidVersionProfile(
                                    "There is no JAR in the downloaded archive".to_string(),
                                )
                            })?
                    } else {
                        retrieved_bytes
                    }
                }
                _ => bail!("unsupported mod source: {:?}", current_mod.source),
            };

            fs::write(&current_mod_path, contents)
                .await
                .with_context(|| format!("Failed to write mod {}", current_mod.name))?;
        }

        copy_if_changed(&current_mod_path, &mods_path.join(filename))
            .await
            .with_context(|| format!("Failed to copy mod {}", current_mod.name))?;
    }

    Ok(())
}

pub(crate) async fn files_equal(a: &Path, b: &Path) -> io::Result<bool> {
    let (meta_a, meta_b) = match (fs::metadata(a).await, fs::metadata(b).await) {
        (Ok(a), Ok(b)) if a.is_file() && b.is_file() => (a, b),
        _ => return Ok(false),
    };
    if meta_a.len() != meta_b.len() {
        return Ok(false);
    }

    let mut file_a = fs::File::open(a).await?;
    let mut file_b = fs::File::open(b).await?;
    let mut buf_a = vec![0u8; 64 * 1024];
    let mut buf_b = vec![0u8; 64 * 1024];

    loop {
        let n = read_chunk(&mut file_a, &mut buf_a).await?;
        let m = read_chunk(&mut file_b, &mut buf_b).await?;
        if n != m || buf_a[..n] != buf_b[..m] {
            return Ok(false);
        }
        if n == 0 {
            return Ok(true);
        }
    }
}

async fn read_chunk(file: &mut fs::File, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = file.read(&mut buf[filled..]).await?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

async fn copy_if_changed(src: &Path, dest: &Path) -> Result<()> {
    if files_equal(src, dest).await.unwrap_or(false) {
        return Ok(());
    }

    let parent = dest
        .parent()
        .context("Mod destination path has no parent directory")?;
    let staged = NamedTempFile::new_in(parent)?.into_temp_path();
    fs::copy(src, &staged).await?;
    staged.persist(dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_mod(name: &str, required: bool, enabled: bool) -> LoaderMod {
        LoaderMod {
            name: name.to_owned(),
            required,
            enabled,
            source: ModSource::Repository {
                repository: "modrinth".to_owned(),
                artifact: format!("maven.modrinth:{name}:1.0.0"),
            },
        }
    }

    #[test]
    fn merge_mods_respects_user_toggles_and_deduplicates_required() {
        let manifest = vec![
            repo_mod("LiquidBounce", true, true),
            repo_mod("CEF-patch", true, true),
            repo_mod("ExploitPreventer", false, true),
            repo_mod("Sodium", false, true),
            repo_mod("Baritone", false, false),
        ];
        let additional = vec![
            repo_mod("CEF-patch", true, false),
            repo_mod("ExploitPreventer", false, false),
            repo_mod("Sodium", false, true),
            repo_mod("Baritone", false, true),
            LoaderMod {
                name: "Custom".to_owned(),
                required: false,
                enabled: true,
                source: ModSource::Local {
                    file_name: "custom.jar".to_owned(),
                },
            },
        ];

        let active: Vec<String> = merge_mods(&manifest, &additional)
            .into_iter()
            .filter(|m| m.required || m.enabled)
            .map(|m| m.name)
            .collect();

        assert_eq!(
            active,
            vec!["LiquidBounce", "CEF-patch", "Sodium", "Baritone", "Custom"]
        );
    }

    #[test]
    fn merge_mods_keeps_manifest_defaults_when_additional_is_empty() {
        let manifest = vec![
            repo_mod("LiquidBounce", true, true),
            repo_mod("ExploitPreventer", false, true),
            repo_mod("Baritone", false, false),
        ];

        let active: Vec<String> = merge_mods(&manifest, &[])
            .into_iter()
            .filter(|m| m.required || m.enabled)
            .map(|m| m.name)
            .collect();

        assert_eq!(active, vec!["LiquidBounce", "ExploitPreventer"]);
    }

    #[tokio::test]
    async fn copy_if_changed_skips_identical_and_updates_when_different() -> Result<()> {
        let dir = tempfile::tempdir()?;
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
            use std::os::unix::fs::PermissionsExt;

            // Block creating/renaming temp files in `mods/` to prove identical files skip persist.
            fs::set_permissions(&dest_dir, std::fs::Permissions::from_mode(0o555)).await?;
            let skip_result = copy_if_changed(&src, &dest).await;
            fs::set_permissions(&dest_dir, std::fs::Permissions::from_mode(0o755)).await?;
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
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir()?;
        let src = dir.path().join("source.jar");
        let dest = dir.path().join("LiquidBounce.jar");
        fs::write(&src, b"jar-v1").await?;
        fs::write(&dest, b"jar-v1").await?;

        // Match HotSpot's FILE_SHARE_READ | FILE_SHARE_WRITE share mode (without FILE_SHARE_DELETE).
        let open_jar = std::fs::OpenOptions::new()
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
