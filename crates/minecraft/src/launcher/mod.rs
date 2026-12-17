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

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};

use path_absolutize::Absolutize;
use tokio::{fs::try_exists, io, spawn};
use tokio::task::JoinHandle;
use tokio::time::sleep;
use tracing::*;

use serde::{Deserialize, Serialize};

use crate::error::LauncherError;
use crate::java::DistributionSelection;
use crate::progress::{Label, ProgressReceiver, ProgressUpdate};
use crate::{join_and_mkdir, join_and_mkdir_vec};
use crate::utils::{downloaded_bytes, OS, OS_VERSION};
use self::assets::setup_assets;
use self::client_jar::setup_client_jar;
use self::options::setup_options;
use self::jre::load_jre;
pub use self::jre::JavaRequirement;
use self::libraries::setup_libraries;

use crate::version::{ArgumentDeclaration, VersionProfile};

mod assets;
mod client_jar;
mod jre;
mod libraries;
mod options;

pub struct LauncherData<D: Send + Sync> {
    pub on_stdout: fn(&D, &[u8]) -> Result<()>,
    pub on_stderr: fn(&D, &[u8]) -> Result<()>,
    pub on_progress: fn(&D, ProgressUpdate) -> Result<()>,
    pub on_log: fn(&D, &str) -> Result<()>,
    pub on_start: fn(&D, u32),
    pub hide_window: fn(&D),
    pub data: Box<D>,
    pub terminator: tokio::sync::oneshot::Receiver<()>,
}

impl<D: Send + Sync> LauncherData<D> {
    fn hide_window(&self) {
        (self.hide_window)(&self.data);
    }
}

impl<D: Send + Sync> ProgressReceiver for LauncherData<D> {
    fn progress_update(&self, progress_update: ProgressUpdate) {
        let _ = (self.on_progress)(&self.data, progress_update);
    }
    fn log(&self, msg: &str) {
        let _ = (self.on_log)(&self.data, msg);
    }
}

impl<D: Send + Sync + Clone + 'static> LauncherData<D> {
    pub fn start_speed_meter(&self) -> DownloadSpeedMeter<D> {
        const SPEED_SAMPLE_INTERVAL: Duration = Duration::from_millis(500);
        
        let data = (*self.data).clone();
        let on_progress = self.on_progress;

        let task = spawn({
            let data = data.clone();
            
            async move {
                let mut last_total = downloaded_bytes();
                let mut speed = 0u64;
                let mut reported = 0u64;
                
                loop {
                    sleep(SPEED_SAMPLE_INTERVAL).await;

                    let total = downloaded_bytes();
                    let delta = total.saturating_sub(last_total);
                    last_total = total;
                    
                    let sample = delta * 1000 / SPEED_SAMPLE_INTERVAL.as_millis() as u64;
                    speed = match (delta, speed) {
                        // Nothing moved: drop straight to zero so the meter
                        // clears between steps instead of decaying towards it.
                        (0, _) => 0,
                        (_, 0) => sample,
                        _ => (sample * 2 + speed * 3) / 5,
                    };
                    
                    if speed != reported {
                        reported = speed;
                        let _ = on_progress(&data, ProgressUpdate::SetDownloadSpeed(speed));
                    }
                }
            }
        });

        DownloadSpeedMeter {
            task,
            data,
            on_progress,
        }
    }
}

pub struct DownloadSpeedMeter<D: Send + Sync> {
    task: JoinHandle<()>,
    data: D,
    on_progress: fn(&D, ProgressUpdate) -> Result<()>,
}

impl<D: Send + Sync> Drop for DownloadSpeedMeter<D> {
    fn drop(&mut self) {
        self.task.abort();
        let _ = (self.on_progress)(&self.data, ProgressUpdate::SetDownloadSpeed(0));
    }
}

///
/// Launches the game
///
pub async fn launch<D: Send + Sync>(
    data: &Path,
    game_dir: &Path,
    java: JavaRequirement<'_>,
    version_profile: VersionProfile,
    launching_parameter: StartParameter,
    launcher_data: LauncherData<D>,
) -> Result<()> {
    let features = build_features(&launching_parameter);
    let mut class_path = String::new();

    launcher_data.progress_update(ProgressUpdate::SetLabel(Label::SettingUp));

    launcher_data.log(&format!(
        "Determined OS to be {} {}",
        OS,
        OS_VERSION.clone()
    ));

    let runtimes_folder = join_and_mkdir!(data, "runtimes");
    let client_folder = join_and_mkdir_vec!(data, vec!["versions", &version_profile.id]);
    let natives_folder = join_and_mkdir!(client_folder, "natives");
    let libraries_folder = join_and_mkdir!(data, "libraries");
    let assets_folder = join_and_mkdir!(data, "assets");
    crate::mkdir!(game_dir);

    // Setup vanilla integration symlinks
    setup_installation_link(game_dir, &launching_parameter.vanilla_integration, &launcher_data)?;

    let java_runtime = load_jre(
        &runtimes_folder,
        &java,
        &launching_parameter.java_distribution,
        &launcher_data,
    )
    .await
    .context("Failed to load JRE")?;

    launcher_data.log(&format!("Java Path: {}", java_runtime.path().display()));
    if !try_exists(java_runtime.path()).await? {
        bail!("Java binary not found");
    }

    // Check if json has client download (or doesn't require one)
    let client_jar = setup_client_jar(
        &client_folder,
        &natives_folder,
        &version_profile,
        &launcher_data,
        &mut class_path,
    )
    .await
    .context("Failed to setup client JAR")?;

    if let Err(error) = setup_options(&game_dir, &client_jar, &launching_parameter.language).await {
        warn!("Failed to set the game language: {error:#}");
    }

    // Libraries
    setup_libraries(
        &libraries_folder,
        &natives_folder,
        &version_profile,
        &launching_parameter,
        &launcher_data,
        &features,
        &mut class_path,
    )
    .await
    .context("Failed to setup libraries")?;

    // Assets
    let asset_index_location = setup_assets(
        &assets_folder,
        &version_profile,
        &launching_parameter,
        &launcher_data,
    )
    .await
    .context("Failed to setup assets")?;

    let mapped = build_launch_arguments(
        java.major,
        &version_profile,
        &launching_parameter,
        &features,
        game_dir,
        &assets_folder,
        &natives_folder,
        &asset_index_location.id,
        &class_path,
    )?;
    launcher_data.progress_update(ProgressUpdate::SetLabel(Label::Launching));
    launcher_data.progress_update(ProgressUpdate::set_to_max());

    let mut running_task = java_runtime.execute(mapped, game_dir).await?;
    if let Some(pid) = running_task.id() {
        (launcher_data.on_start)(&launcher_data.data, pid);
    }

    launcher_data.progress_update(ProgressUpdate::SetLabel(Label::Running));

    if !launching_parameter.keep_launcher_open {
        // Hide launcher window
        launcher_data.hide_window();
    }

    let terminator = launcher_data.terminator;
    let data = launcher_data.data;

    java_runtime
        .handle_io(
            &mut running_task,
            launcher_data.on_stdout,
            launcher_data.on_stderr,
            terminator,
            &data,
        )
        .await?;

    Ok(())
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSize {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct MinecraftInstallationOptions {
    #[serde(rename = "customPath", default)]
    pub custom_path: String,
    #[serde(rename = "useVanillaSaves", default)]
    pub use_vanilla_saves: bool,
    #[serde(rename = "useVanillaResourcePacks", default)]
    pub use_vanilla_resource_packs: bool,
    #[serde(rename = "useVanillaShaderPacks", default)]
    pub use_vanilla_shader_packs: bool,
}

pub struct StartParameter {
    pub launcher_name: &'static str,
    pub launcher_version: &'static str,
    pub java_distribution: DistributionSelection,
    pub jvm_args: Vec<String>,
    pub memory: u64,
    pub auth_player_name: String,
    pub auth_uuid: String,
    pub auth_access_token: String,
    pub auth_xuid: String,
    pub clientid: String,
    pub user_type: String,
    pub keep_launcher_open: bool,
    pub concurrent_downloads: u32,
    pub vanilla_integration: MinecraftInstallationOptions,
    pub window_size: Option<WindowSize>,
    /// Minecraft's code for the launcher language, `de_de`.
    pub language: String,
}

fn build_features(launching_parameter: &StartParameter) -> HashSet<String> {
    let mut features = HashSet::new();
    if launching_parameter.window_size.is_some() {
        features.insert("has_custom_resolution".to_string());
    }
    features
}

#[allow(clippy::too_many_arguments)]
fn build_launch_arguments(
    java_major: u32,
    version_profile: &VersionProfile,
    launching_parameter: &StartParameter,
    features: &HashSet<String>,
    game_dir: &Path,
    assets_folder: &Path,
    natives_folder: &Path,
    asset_index_id: &str,
    class_path: &str,
) -> Result<Vec<String>> {
    let mut command_arguments = default_jvm_args(
        java_major,
        launching_parameter.memory,
        &launching_parameter.jvm_args,
    );

    version_profile
        .arguments
        .add_jvm_args_to_vec(&mut command_arguments, features)?;

    command_arguments.extend(launching_parameter.jvm_args.iter().cloned());

    // Main class
    command_arguments.push(
        version_profile
            .main_class
            .as_ref()
            .ok_or_else(|| {
                LauncherError::InvalidVersionProfile("Main class unspecified".to_string())
            })?
            .to_owned(),
    );

    // Game args
    version_profile
        .arguments
        .add_game_args_to_vec(&mut command_arguments, features)?;

    if matches!(version_profile.arguments, ArgumentDeclaration::V14(_)) {
        if let Some(size) = launching_parameter.window_size {
            command_arguments.extend([
                "--width".to_string(),
                size.width.to_string(),
                "--height".to_string(),
                size.height.to_string(),
            ]);
        }
    }

    let mut mapped: Vec<String> = Vec::with_capacity(command_arguments.len());

    for x in command_arguments.iter() {
        mapped.push(process_templates(x, |output, param| {
            match param {
                "auth_player_name" => output.push_str(&launching_parameter.auth_player_name),
                "version_name" => output.push_str(&version_profile.id),
                "game_directory" => {
                    output.push_str(game_dir.absolutize().unwrap().to_str().unwrap())
                }
                "assets_root" => {
                    output.push_str(assets_folder.absolutize().unwrap().to_str().unwrap())
                }
                "assets_index_name" => output.push_str(asset_index_id),
                "auth_uuid" => output.push_str(&launching_parameter.auth_uuid),
                "auth_access_token" => output.push_str(&launching_parameter.auth_access_token),
                "user_type" => output.push_str(&launching_parameter.user_type),
                "version_type" => output.push_str(&version_profile.version_type),
                "natives_directory" => {
                    output.push_str(natives_folder.absolutize().unwrap().to_str().unwrap())
                }
                "launcher_name" => output.push_str(launching_parameter.launcher_name),
                "launcher_version" => output.push_str(launching_parameter.launcher_version),
                "classpath" => output.push_str(class_path),
                "user_properties" => output.push_str("{}"),
                "clientid" => output.push_str(&launching_parameter.clientid),
                "auth_xuid" => output.push_str(&launching_parameter.auth_xuid),
                "resolution_width" => {
                    let size = launching_parameter.window_size.ok_or_else(|| {
                        LauncherError::UnknownTemplateParameter(param.to_owned())
                    })?;
                    output.push_str(&size.width.to_string());
                }
                "resolution_height" => {
                    let size = launching_parameter.window_size.ok_or_else(|| {
                        LauncherError::UnknownTemplateParameter(param.to_owned())
                    })?;
                    output.push_str(&size.height.to_string());
                }
                _ => return Err(LauncherError::UnknownTemplateParameter(param.to_owned()).into()),
            };

            Ok(())
        })?);
    }

    Ok(mapped)
}

fn process_templates<F: Fn(&mut String, &str) -> Result<()>>(
    input: &String,
    retriever: F,
) -> Result<String> {
    let mut output = String::with_capacity(input.len() * 3 / 2);

    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '$' && chars.peek().map_or(false, |&x| x == '{') {
            // Consuuuuume the '{'
            chars.next();

            let mut template_arg = String::with_capacity(input.len() - 3);

            let mut c;

            loop {
                c = chars.next().ok_or_else(|| {
                    LauncherError::InvalidVersionProfile(
                        "invalid template, missing '}'".to_string(),
                    )
                })?;

                if c == '}' {
                    break;
                }
                if !matches!(c, 'a'..='z' | 'A'..='Z' | '_' | '0'..='9') {
                    return Err(LauncherError::InvalidVersionProfile(format!(
                        "invalid character in template: '{}'",
                        c
                    ))
                    .into());
                }

                template_arg.push(c);
            }

            retriever(&mut output, template_arg.as_str())?;
            continue;
        }

        output.push(c);
    }

    Ok(output)
}

fn setup_installation_link<D: Send + Sync>(
    game_dir: &Path,
    minecraft_installation: &MinecraftInstallationOptions,
    launcher_data: &LauncherData<D>,
) -> Result<()> {
    let vanilla_dir = if !minecraft_installation.custom_path.is_empty() {
        let custom = PathBuf::from(&minecraft_installation.custom_path);
        if custom.exists() { Some(custom) } else { None }
    } else {
        get_vanilla_minecraft_dir().filter(|p| p.exists())
    };

    let vanilla_dir = match vanilla_dir {
        Some(p) => p,
        None => return Ok(()),
    };

    let links = [
        ("saves", minecraft_installation.use_vanilla_saves),
        ("resourcepacks", minecraft_installation.use_vanilla_resource_packs),
        ("shaderpacks", minecraft_installation.use_vanilla_shader_packs),
    ];

    for (folder, enabled) in links {
        let target = game_dir.join(folder);
        let source = vanilla_dir.join(folder);

        if enabled && source.exists() {
            if target.exists() {
                if target.is_symlink() {
                    continue;
                }

                // To prevent losing our saves, resource packs or shader packs,
                // we need to copy the content of the target folder to the source folder.
                copy_dir_all(&target, &source).ok();
                fs::remove_dir_all(&target).ok();
            }
            
            #[cfg(unix)]
            std::os::unix::fs::symlink(&source, &target)?;
            
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(&source, &target)?;

            launcher_data.log(&format!("Linked vanilla {} folder", folder));
        } else if !enabled && target.is_symlink() {
            fs::remove_file(&target).ok();
            fs::create_dir_all(&target)?;
            launcher_data.log(&format!("Unlinked vanilla {} folder", folder));
        }
    }

    Ok(())
}

fn get_vanilla_minecraft_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        dirs::data_dir().map(|p| p.join(".minecraft"))
    }
    #[cfg(target_os = "macos")]
    {
        dirs::home_dir().map(|p| p.join("Library/Application Support/minecraft"))
    }
    #[cfg(target_os = "linux")]
    {
        dirs::home_dir().map(|p| p.join(".minecraft"))
    }
}

// Source - https://stackoverflow.com/a/65192210
// Posted by Simon Buchan, modified by community. See post 'Timeline' for change history
// Retrieved 2026-08-21, License - CC BY-SA 4.0
pub fn copy_dir_all(src: impl AsRef<Path>, dst: impl AsRef<Path>) -> io::Result<()> {
    fs::create_dir_all(&dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_dir() {
            copy_dir_all(entry.path(), dst.as_ref().join(entry.file_name()))?;
        } else {
            fs::copy(entry.path(), dst.as_ref().join(entry.file_name()))?;
        }
    }
    Ok(())
}

fn is_gc_flag(arg: &str) -> bool {
    (arg.starts_with("-XX:+Use") || arg.starts_with("-XX:-Use")) && arg.ends_with("GC")
}

fn default_jvm_args(java_major: u32, memory_mb: u64, custom_args: &[String]) -> Vec<String> {
    let mut args = Vec::new();

    if !custom_args.iter().any(|arg| arg.starts_with("-Xmx")) {
        args.push(format!("-Xmx{memory_mb}M"));
    }

    if !custom_args.iter().any(|arg| is_gc_flag(arg)) {
        if java_major >= 25 {
            // Generational ZGC keeps GC pauses sub-millisecond to avoid frame stutters
            // and matches the official Minecraft 26.1+ launcher default on Java 25+.
            args.push("-XX:+UseZGC".to_string());
        } else {
            args.extend(
                [
                    "-XX:+UnlockExperimentalVMOptions",
                    "-XX:+UseG1GC",
                    "-XX:G1NewSizePercent=20",
                    "-XX:G1ReservePercent=20",
                    "-XX:MaxGCPauseMillis=50",
                    "-XX:G1HeapRegionSize=32M",
                ]
                .into_iter()
                .map(str::to_owned),
            );
        }
    }

    if java_major >= 25
        && cfg!(target_pointer_width = "64")
        && !custom_args.iter().any(|arg| {
            matches!(
                arg.as_str(),
                "-XX:+UseCompactObjectHeaders" | "-XX:-UseCompactObjectHeaders"
            )
        })
    {
        args.push("-XX:+UseCompactObjectHeaders".to_string());
    }

    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_start_parameter(jvm_args: Vec<String>, window_size: Option<WindowSize>) -> StartParameter {
        StartParameter {
            launcher_name: "LiquidLauncher",
            launcher_version: "1.0.0",
            java_distribution: DistributionSelection::default(),
            jvm_args,
            memory: 4096,
            auth_player_name: "Player".to_string(),
            auth_uuid: "00000000-0000-0000-0000-000000000000".to_string(),
            auth_access_token: "token".to_string(),
            auth_xuid: "xuid".to_string(),
            clientid: "clientid".to_string(),
            user_type: "msa".to_string(),
            keep_launcher_open: false,
            concurrent_downloads: 10,
            vanilla_integration: MinecraftInstallationOptions::default(),
            window_size,
            language: "en_us".to_string(),
        }
    }

    fn v21_profile() -> VersionProfile {
        serde_json::from_str(
            r#"{
                "id": "1.21.4",
                "type": "release",
                "mainClass": "net.minecraft.client.main.Main",
                "libraries": [],
                "arguments": {
                    "jvm": ["-cp", "${classpath}"],
                    "game": [
                        "--username", "${auth_player_name}",
                        {
                            "rules": [
                                {
                                    "action": "allow",
                                    "features": { "has_custom_resolution": true }
                                }
                            ],
                            "value": ["--width", "${resolution_width}", "--height", "${resolution_height}"]
                        }
                    ]
                }
            }"#,
        )
        .unwrap()
    }

    fn v14_profile() -> VersionProfile {
        serde_json::from_str(
            r#"{
                "id": "1.8.9",
                "type": "release",
                "mainClass": "net.minecraft.client.main.Main",
                "libraries": [],
                "minecraftArguments": "--username ${auth_player_name} --version ${version_name}"
            }"#,
        )
        .unwrap()
    }

    fn build_args(profile: &VersionProfile, params: &StartParameter) -> Vec<String> {
        let features = build_features(params);
        build_launch_arguments(
            21,
            profile,
            params,
            &features,
            Path::new("game"),
            Path::new("assets"),
            Path::new("natives"),
            "1.21",
            "client.jar",
        )
        .unwrap()
    }

    #[test]
    fn v21_custom_resolution_sets_feature_and_substitutes_templates() {
        let profile = v21_profile();
        let params = test_start_parameter(
            vec![],
            Some(WindowSize {
                width: 1280,
                height: 720,
            }),
        );

        let features = build_features(&params);
        assert!(features.contains("has_custom_resolution"));

        let args = build_args(&profile, &params);
        let tail: Vec<&str> = args.iter().map(String::as_str).collect();
        assert!(tail.ends_with(&["--username", "Player", "--width", "1280", "--height", "720"]));

        let no_res_params = test_start_parameter(vec![], None);
        assert!(!build_features(&no_res_params).contains("has_custom_resolution"));
        let no_res_args = build_args(&profile, &no_res_params);
        assert!(!no_res_args.iter().any(|a| a == "--width" || a == "--height"));
    }

    #[test]
    fn v14_custom_resolution_appends_width_and_height() {
        let profile = v14_profile();
        let params = test_start_parameter(
            vec![],
            Some(WindowSize {
                width: 1920,
                height: 1080,
            }),
        );

        let args = build_args(&profile, &params);
        let tail: Vec<&str> = args.iter().map(String::as_str).collect();
        assert!(tail.ends_with(&[
            "--username",
            "Player",
            "--version",
            "1.8.9",
            "--width",
            "1920",
            "--height",
            "1080"
        ]));

        let no_res_params = test_start_parameter(vec![], None);
        let no_res_args = build_args(&profile, &no_res_params);
        assert!(!no_res_args.iter().any(|a| a == "--width" || a == "--height"));
    }

    #[test]
    fn custom_gc_flag_skips_default_g1gc_flags() {
        let profile = v21_profile();
        let default_g1_flags = [
            "-XX:+UseG1GC",
            "-XX:G1NewSizePercent=20",
            "-XX:G1ReservePercent=20",
            "-XX:MaxGCPauseMillis=50",
            "-XX:G1HeapRegionSize=32M",
        ];

        for gc_flag in [
            "-XX:+UseZGC",
            "-XX:+UseShenandoahGC",
            "-XX:+UseParallelGC",
            "-XX:+UseSerialGC",
            "-XX:+UseConcMarkSweepGC",
        ] {
            let params = test_start_parameter(vec![gc_flag.to_string()], None);
            let args = build_args(&profile, &params);

            assert!(args.iter().any(|a| a == "-Xmx4096M"));
            assert!(args.iter().any(|a| a == gc_flag));
            for g1_flag in default_g1_flags {
                assert!(
                    !args.iter().any(|a| a == g1_flag),
                    "expected {g1_flag} to be omitted when {gc_flag} is set"
                );
            }
        }

        let default_params = test_start_parameter(vec!["-Dfoo=bar".to_string()], None);
        let default_args = build_args(&profile, &default_params);
        for g1_flag in default_g1_flags {
            assert!(
                default_args.iter().any(|a| a == g1_flag),
                "expected {g1_flag} to be present when no custom GC is set"
            );
        }
        assert!(default_args.iter().any(|a| a == "-Dfoo=bar"));
    }

    #[test]
    fn java_25_uses_zgc_and_compact_object_headers() {
        let args = default_jvm_args(25, 4096, &[]);
        assert!(args.contains(&"-Xmx4096M".to_string()));
        assert!(args.contains(&"-XX:+UseZGC".to_string()));
        assert!(!args.contains(&"-XX:+UseG1GC".to_string()));
        if cfg!(target_pointer_width = "64") {
            assert!(args.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
        }
    }

    #[test]
    fn java_below_25_uses_g1gc() {
        let args = default_jvm_args(21, 4096, &[]);
        assert_eq!(
            args,
            vec![
                "-Xmx4096M",
                "-XX:+UnlockExperimentalVMOptions",
                "-XX:+UseG1GC",
                "-XX:G1NewSizePercent=20",
                "-XX:G1ReservePercent=20",
                "-XX:MaxGCPauseMillis=50",
                "-XX:G1HeapRegionSize=32M",
            ]
        );
    }

    #[test]
    fn custom_gc_heap_and_header_flags_override_defaults() {
        let custom = vec![
            "-Xmx8G".to_string(),
            "-XX:+UseG1GC".to_string(),
            "-XX:-UseCompactObjectHeaders".to_string(),
        ];
        assert!(default_jvm_args(25, 4096, &custom).is_empty());

        let custom_legacy = vec!["-XX:+UseShenandoahGC".to_string()];
        assert_eq!(
            default_jvm_args(21, 2048, &custom_legacy),
            vec!["-Xmx2048M"]
        );
    }
}
