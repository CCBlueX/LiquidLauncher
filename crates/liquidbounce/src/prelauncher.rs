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
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use async_zip::base::read::mem::ZipFileReader;
use tokio::fs;
use tracing::*;

use crate::client_api::{Client, LaunchManifest, LoaderMod, LoaderSubsystem, ModSource};
#[cfg(feature = "marketplace")]
use crate::marketplace;
use crate::auth::ClientAccount;
use liquidlauncher_minecraft::error::LauncherError;
use crate::game_dir::GameDir;
use liquidlauncher_minecraft::launcher;
use liquidlauncher_minecraft::launcher::{JavaRequirement, LauncherData, StartParameter};
use liquidlauncher_minecraft::progress::{
    get_max, get_progress, ProgressReceiver, ProgressUpdate, ProgressUpdateSteps,
};
use liquidlauncher_minecraft::version::{VersionManifest, VersionProfile};
use liquidlauncher_minecraft::utils::{download_file, download_request, get_maven_artifact_path};
use liquidlauncher_minecraft::HTTP_CLIENT;

use backon::{ExponentialBuilder, Retryable};

pub trait DownloadPage: Send + Sync + Sized {
    fn open(launcher_data: &LauncherData<Self>, url: &str) -> impl Future<Output = Result<String>>;
}

///
/// Prelaunching client
///
pub async fn launch<D: DownloadPage + Clone + 'static>(
    data_directory: &Path,
    launch_manifest: LaunchManifest,
    client: &Client,
    client_account: &Option<ClientAccount>,
    mut launching_parameter: StartParameter,
    additional_mods: Vec<LoaderMod>,
    launcher_data: LauncherData<D>,
) -> Result<()> {
    // Starts the speed meter, kills it when the launch is completed.
    let _speed_meter = launcher_data.start_speed_meter();

    launcher_data.progress_update(ProgressUpdate::set_max());
    launcher_data.progress_update(ProgressUpdate::SetProgress(0));
    launcher_data.progress_update(ProgressUpdate::set_label("Loading version manifest..."));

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

    setup_mods(
        data_directory,
        &GameDir::new(data_directory),
        &launch_manifest,
        &additional_mods,
        client,
        client_account,
        &launcher_data,
    )
    .await?;

    launcher_data.progress_update(ProgressUpdate::set_label("Loading version profile..."));
    let manifest_url = match subsystem {
        LoaderSubsystem::Fabric { manifest, .. } => manifest
            .replace("{MINECRAFT_VERSION}", &build.mc_version)
            .replace(
                "{FABRIC_LOADER_VERSION}",
                &build.subsystem_specific_data.fabric_loader_version,
            ),
        LoaderSubsystem::Forge { manifest, .. } => manifest.clone(),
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

    launcher_data.progress_update(ProgressUpdate::set_label(format!(
        "Launching {}...",
        launch_manifest.build.commit_id
    )));
    launching_parameter.jvm_args.splice(
        0..0,
        [
            format!("-Dnet.ccbluex.liquidbounce.api.url={}", client.url()),
            format!("-Dnet.ccbluex.liquidbounce.api.secure={}", client.is_secure()),
            format!("-Dnet.ccbluex.liquidbounce.api.token={}", client.session_token()),
        ],
    );
    launcher::launch(
        data_directory,
        &GameDir::new(data_directory).path(),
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

pub async fn setup_mods<D: DownloadPage>(
    data: &Path,
    game: &GameDir,
    manifest: &LaunchManifest,
    additional_mods: &[LoaderMod],
    client: &Client,
    client_account: &Option<ClientAccount>,
    launcher_data: &LauncherData<D>,
) -> Result<()> {
    // Copy retrieve and copy mods from manifest
    clear_mods(game).await?;
    retrieve_and_copy_mods(
        data,
        game,
        manifest,
        &manifest.mods,
        client,
        client_account,
        launcher_data,
    )
    .await?;
    retrieve_and_copy_mods(
        data,
        game,
        manifest,
        additional_mods,
        client,
        client_account,
        launcher_data,
    )
    .await?;

    // Add-ons are ordinary Fabric mods and belong in the directory clear_mods just emptied.
    // A failure here must not stop the game from starting.
    #[cfg(feature = "marketplace")]
    if let Err(error) =
        marketplace::stage_addons(client, data, game, &manifest.build, launcher_data).await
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
    data: &Path,
    game: &GameDir,
    manifest: &LaunchManifest,
    mods: &[LoaderMod],
    client: &Client,
    client_account: &Option<ClientAccount>,
    launcher_data: &LauncherData<D>,
) -> Result<()> {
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

            // Copy the mod.
            fs::copy(path, mods_path.join(file_name))
                .await
                .with_context(|| format!("Failed to copy custom mod {}", current_mod.name))?;
            launcher_data.progress_update(ProgressUpdate::set_label(format!(
                "Copied custom mod {}",
                current_mod.name
            )));
            continue;
        }

        launcher_data.progress_update(ProgressUpdate::set_label(format!(
            "Downloading recommended mod {}",
            current_mod.name
        )));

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
                    launcher_data.progress_update(ProgressUpdate::set_label(format!(
                        "Opening download page for mod {}",
                        current_mod.name
                    )));

                    let (url, account) = match client_account {
                        Some(account) => (format!("{}/files/skips/{skip_id}", client.url()), Some(account)),
                        None => {
                            let pid = D::open(launcher_data, url).await?;
                            (format!("{}/files/{pid}", client.url()), None)
                        }
                    };
                    launcher_data.progress_update(ProgressUpdate::set_label(format!(
                        "Downloading mod {}",
                        current_mod.name
                    )));
                    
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
                        let reader = ZipFileReader::new(retrieved_bytes).await?;

                        // Find .JAR file in archive and get index of it
                        let index_of_file_to_extract = reader
                            .file()
                            .entries()
                            .iter()
                            .position(|x| {
                                x.filename()
                                    .as_str()
                                    .is_ok_and(|name| name.ends_with(".jar"))
                            })
                            .ok_or_else(|| {
                                LauncherError::InvalidVersionProfile(
                                    "There is no JAR in the downloaded archive".to_string(),
                                )
                            })?;
                        let entry = &reader.file().entries()[index_of_file_to_extract];

                        // Read file to extract
                        let mut output = Vec::with_capacity(entry.uncompressed_size() as usize);
                        reader
                            .reader_with_entry(index_of_file_to_extract)
                            .await?
                            .read_to_end_checked(&mut output)
                            .await?;

                        output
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

        // Copy the mod.
        fs::copy(
            &current_mod_path,
            mods_path.join(format!("{}.jar", current_mod.name)),
        )
        .await
        .with_context(|| format!("Failed to copy mod {}", current_mod.name))?;
    }

    Ok(())
}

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
