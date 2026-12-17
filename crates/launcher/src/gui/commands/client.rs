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

use std::path::PathBuf;
use std::process::exit;
use std::thread;

use backon::{ExponentialBuilder, Retryable};
use liquidbounce::builds;
use liquidbounce::client_api::{BlogPost, Client, JavaVendor, LoaderMod, PaginatedResponse};
use liquidbounce::fabric::{self, FabricConstraints, FabricLoaderVersion};
use liquidbounce::instance::{Instance, InstanceState};
use liquidbounce::modrinth::{self, CustomMod};
use liquidbounce::prelauncher;
use liquidlauncher_gui::commands::{
    add_runner, client_exited, client_failed, failed, game_dir, launcher_data, skip_account,
};
use liquidlauncher_gui::options::Options;
use liquidlauncher_gui::runner::Runner;
use liquidlauncher_gui::AppState;
use liquidlauncher_minecraft::auth::MinecraftAccount;
use liquidlauncher_minecraft::launcher::{LauncherData, StartParameter};
use liquidlauncher_minecraft::HTTP_CLIENT;
use minecraft_auth::java::JavaAuthManager;
use minecraft_auth::msa::constants::JAVA_TITLE_ID;
use serde::Serialize;
use tauri::{State, Window};
use tokio::fs;
use tokio::runtime::Builder;
use tracing::{info, warn};
use uuid::Uuid;

use crate::LAUNCHER_VERSION;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FabricVersionOptions {
    pub recommended: Option<String>,
    pub versions: Vec<FabricLoaderVersion>,
}

#[tauri::command]
pub(crate) async fn get_fabric_versions(
    client: Client,
    options: Options,
    app_state: State<'_, AppState>,
) -> Result<FabricVersionOptions, String> {
    let build = builds::selected(&client, options.build_choice(), &app_state.build)
        .await
        .map_err(failed("load selected build"))?;

    if build.subsystem != "fabric" {
        return Ok(FabricVersionOptions {
            recommended: None,
            versions: Vec::new(),
        });
    }

    let (versions_res, recommended_mods_res) = tokio::join!(
        fabric::fetch_loader_versions(&build.mc_version),
        client.fetch_mods(&build.mc_version, &build.subsystem),
    );
    let versions = versions_res.map_err(failed("load Fabric loader versions"))?;

    let data = options.start_options.data_directory();
    let branch_options = options
        .version_options
        .options
        .get(&build.branch)
        .cloned()
        .unwrap_or_default();

    let mut constraints = FabricConstraints::default();

    let custom_dir = prelauncher::custom_mods_directory(&data, &build.branch, &build.mc_version);
    if let Ok(mut entries) = fs::read_dir(&custom_dir).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jar") {
                continue;
            }
            if !entry
                .file_type()
                .await
                .map(|ft| ft.is_file())
                .unwrap_or(false)
            {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            if !branch_options
                .custom_mod_states
                .get(name)
                .copied()
                .unwrap_or(true)
            {
                continue;
            }
            if let Ok(Some(jar_constraints)) = fabric::read_jar_constraints(&path).await {
                constraints.merge(jar_constraints);
            }
        }
    }

    let mod_cache = data.join("mod_cache");

    if let Some(installed) = branch_options.modrinth_mods.get(&build.mc_version) {
        for installed_mod in installed {
            if !branch_options
                .custom_mod_states
                .get(&installed_mod.slug)
                .copied()
                .unwrap_or(true)
            {
                continue;
            }
            let rel = format!(
                "maven/modrinth/{}/{}/{}-{}.jar",
                installed_mod.project_id,
                installed_mod.version_id,
                installed_mod.project_id,
                installed_mod.version_id
            );
            let path = mod_cache.join(rel);
            if path.is_file() {
                if let Ok(Some(jar_constraints)) = fabric::read_jar_constraints(&path).await {
                    constraints.merge(jar_constraints);
                }
            }
        }
    }

    if let Ok(recommended_mods) = recommended_mods_res {
        for recommended_mod in recommended_mods {
            let enabled = recommended_mod.required
                || branch_options
                    .mod_states
                    .get(&recommended_mod.name)
                    .copied()
                    .unwrap_or(recommended_mod.enabled);
            if !enabled {
                continue;
            }
            if let Ok(rel) = recommended_mod.source.get_path() {
                let path = mod_cache.join(rel);
                if path.is_file() {
                    if let Ok(Some(jar_constraints)) = fabric::read_jar_constraints(&path).await {
                        constraints.merge(jar_constraints);
                    }
                }
            }
        }
    }

    let build_loader = &build.subsystem_specific_data.fabric_loader_version;
    let recommended = fabric::resolve_fabric_loader(build_loader, &constraints, &versions)
        .map(|v| v.version.clone())
        .or_else(|| (!build_loader.is_empty()).then(|| build_loader.clone()));

    Ok(FabricVersionOptions {
        recommended,
        versions,
    })
}

#[tauri::command]
pub(crate) async fn get_java_distributions(client: Client) -> Result<Vec<JavaVendor>, String> {
    client
        .java_distributions()
        .await
        .map_err(failed("load Java distributions"))
}

#[tauri::command]
pub(crate) async fn fetch_blog_posts(
    client: Client,
    page: u32,
) -> Result<PaginatedResponse<BlogPost>, String> {
    (|| async { client.blog_posts(page).await })
        .retry(ExponentialBuilder::default())
        .notify(|err, dur| {
            warn!(
                "Failed to fetch blog posts. Retrying in {:?}. Error: {}",
                dur, err
            );
        })
        .await
        .map_err(|e| format!("unable to fetch blog posts: {:?}", e))
}

#[tauri::command]
pub(crate) async fn request_mods(
    client: Client,
    mc_version: &str,
    subsystem: &str,
) -> Result<Vec<LoaderMod>, String> {
    let mods = (|| async { client.fetch_mods(mc_version, subsystem).await })
        .retry(ExponentialBuilder::default())
        .notify(|err, dur| {
            warn!(
                "Failed to request mods. Retrying in {:?}. Error: {}",
                dur, err
            );
        })
        .await
        .map_err(|e| format!("unable to request mods: {:?}", e))?;

    Ok(mods)
}

/// The mods from Modrinth and from files. Without `check` it reads the options and the disk alone
/// and returns at once.
#[tauri::command]
pub(crate) async fn get_custom_mods(
    options: Options,
    branch: &str,
    mc_version: &str,
    subsystem: &str,
    check: bool,
) -> Result<Vec<CustomMod>, String> {
    let branch_options = options
        .version_options
        .options
        .get(branch)
        .cloned()
        .unwrap_or_default();
    let installed = branch_options
        .modrinth_mods
        .get(mc_version)
        .map(Vec::as_slice)
        .unwrap_or_default();

    modrinth::custom_mods(
        &prelauncher::custom_mods_directory(
            &options.start_options.data_directory(),
            branch,
            mc_version,
        ),
        installed,
        &branch_options.custom_mod_states,
        mc_version,
        subsystem,
        check,
    )
    .await
    .map_err(|e| format!("unable to read custom mods: {:?}", e))
}

#[tauri::command]
pub(crate) async fn install_custom_mod(
    options: Options,
    branch: &str,
    mc_version: &str,
    path: PathBuf,
) -> Result<(), String> {
    let mod_cache_path = prelauncher::custom_mods_directory(
        &options.start_options.data_directory(),
        branch,
        mc_version,
    );

    if !mod_cache_path.exists() {
        fs::create_dir_all(&mod_cache_path).await.unwrap();
    }

    if let Some(file_name) = path.file_name() {
        let dest_path = mod_cache_path.join(file_name.to_str().unwrap());

        fs::copy(path, dest_path)
            .await
            .map_err(|e| format!("unable to copy custom mod: {:?}", e))?;
        return Ok(());
    }

    Err("unable to copy custom mod: invalid path".to_string())
}

#[tauri::command]
pub(crate) async fn delete_custom_mod(
    options: Options,
    branch: &str,
    mc_version: &str,
    mod_name: &str,
) -> Result<(), String> {
    let mod_cache_path = prelauncher::custom_mods_directory(
        &options.start_options.data_directory(),
        branch,
        mc_version,
    );

    if !mod_cache_path.exists() {
        return Ok(());
    }

    let mod_path = mod_cache_path.join(mod_name);

    if mod_path.exists() {
        fs::remove_file(mod_path)
            .await
            .map_err(|e| format!("unable to delete custom mod: {:?}", e))?;
    }

    Ok(())
}

#[tauri::command]
pub(crate) async fn run_client(
    client: Client,
    build_id: u32,
    options: Options,
    mods: Vec<LoaderMod>,
    language: String,
    window: Window,
    app_state: State<'_, AppState>,
) -> Result<u32, String> {
    let game = game_dir(&options).await?;

    let minecraft_account = options
        .start_options
        .minecraft_account
        .ok_or("no account selected")?;
    let (account_name, uuid, token, user_type) = match minecraft_account {
        MinecraftAccount::MsaAccount { state, name, id } => {
            let manager = JavaAuthManager::from_json(HTTP_CLIENT.clone(), &state)
                .map_err(|e| format!("unable to load account: {}", e))?;
            let token = manager
                .minecraft_token()
                .await
                .map_err(|e| format!("unable to refresh account: {}", e))?;
            (name, id.to_string(), token.access_token, "msa".to_string())
        }
        MinecraftAccount::OfflineAccount { name, id, .. } => {
            (name, id.to_string(), "-".to_string(), "legacy".to_string())
        }
    };

    // Random XUID
    let xuid = Uuid::new_v4().to_string();

    info!("Loading launch manifest...");
    let launch_manifest = client.fetch_launch_manifest(build_id).await.map_err(|e| {
        format!(
            "failed to fetch launch manifest of build {}: {:?}",
            build_id, e
        )
    })?;

    let (runner, terminator_rx) = add_runner(
        &app_state.runner_instances,
        window,
        Instance {
            version: Some(launch_manifest.build.mc_version.clone()),
            lb_version: Some(launch_manifest.build.lb_version.clone()),
            username: Some(account_name.clone()),
            state: InstanceState::Starting,
            ..Default::default()
        },
    )?;

    let client_account = skip_account(&client, &options.premium_options, &game, &runner).await;

    let id = runner.id;

    let fabric_loader_override = options
        .version_options
        .options
        .get(&launch_manifest.build.branch)
        .and_then(|b| b.fabric_loader_versions.get(&launch_manifest.build.mc_version))
        .cloned();

    let parameters = StartParameter {
        launcher_name: "LiquidLauncher",
        launcher_version: LAUNCHER_VERSION,
        java_distribution: options.start_options.java_distribution,
        jvm_args: options.start_options.jvm_args.unwrap_or_default(),
        memory: options.start_options.memory,
        auth_player_name: account_name,
        auth_uuid: uuid,
        auth_access_token: token,
        auth_xuid: xuid,
        clientid: JAVA_TITLE_ID.to_string(),
        user_type,
        keep_launcher_open: options.launcher_options.keep_launcher_open,
        concurrent_downloads: options.launcher_options.concurrent_downloads,
        vanilla_integration: options.start_options.installation,
        window_size: options.start_options.window_size,
        language,
    };

    thread::spawn(move || {
        Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let keep_launcher_open = parameters.keep_launcher_open;

                let launcher_data: LauncherData<Runner> = LauncherData {
                    on_start: |runner, pid| {
                        runner.update(|instance| {
                            instance.pid = Some(pid);
                            instance.state = InstanceState::Started;
                        })
                    },
                    hide_window: |runner| runner.window.lock().unwrap().hide().unwrap(),
                    ..launcher_data(&runner, terminator_rx)
                };

                let launched = prelauncher::launch(
                    &game,
                    launch_manifest,
                    &client,
                    &client_account,
                    parameters,
                    mods,
                    fabric_loader_override,
                    launcher_data,
                )
                .await;
                let quits = launched.is_ok() && !keep_launcher_open;
                if let Err(e) = launched {
                    if !keep_launcher_open {
                        runner.window.lock().unwrap().show().unwrap();
                    }

                    let message = format!("An error occurred:\n\n{:?}", e);
                    client_failed(&runner, &message);
                };
                client_exited(&runner, &game).await;
                if quits {
                    exit(0);
                }
            });
    });

    Ok(id)
}
