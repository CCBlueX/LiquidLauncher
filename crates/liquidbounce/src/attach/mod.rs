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

mod artifact;
mod discovery;
mod jars;

use std::io;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use modloader::{Error, Loaded, ModLoader};
use path_absolutize::Absolutize;
use tokio::fs;
use tokio::task::spawn_blocking;

use self::artifact::artifact;
use self::jars::{grouped, has_runtime_mod, jars_in, Jars};
use crate::auth::ClientAccount;
use crate::client_api::{Client, LaunchManifest, LoaderMod};
use crate::game_dir::GameDir;
use crate::prelauncher::{self, DownloadPage};
use liquidlauncher_minecraft::launcher::LauncherData;
use liquidlauncher_minecraft::progress::{Label, ProgressReceiver, ProgressUpdate};

/// Where a portable app keeps LiquidBounce for a Flatpak game, which sees its own data folder alone.
pub fn sandbox_folder(pid: u32) -> Option<PathBuf> {
    let info = std::fs::read_to_string(format!("/proc/{pid}/root/.flatpak-info")).ok()?;
    flatpak_folder(&info)
}

fn flatpak_folder(info: &str) -> Option<PathBuf> {
    let instance = info
        .lines()
        .find_map(|line| line.strip_prefix("instance-path="))?;
    Some(Path::new(instance).join("data").join("LiquidBounce"))
}

pub struct Target<'a> {
    pub pid: u32,
    pub data: &'a Path,
    pub game: &'a GameDir,
    pub is_portable: bool,
}

pub async fn load<D: DownloadPage + Clone + 'static>(
    target: Target<'_>,
    manifest: &LaunchManifest,
    additional_mods: &[LoaderMod],
    client: &Client,
    client_account: &Option<ClientAccount>,
    launcher_data: &LauncherData<D>,
) -> Result<(ModLoader, Loaded)> {
    let Target {
        pid,
        data,
        game,
        is_portable,
    } = target;
    let _speed_meter = launcher_data.start_speed_meter();

    launcher_data.progress_update(ProgressUpdate::set_max());
    launcher_data.progress_update(ProgressUpdate::SetProgress(0));

    let build = &manifest.build;
    let agent = artifact(data, manifest, "modloader", launcher_data).await?;
    let (receiver, on_progress) = ((*launcher_data.data).clone(), launcher_data.on_progress);
    let loader = ModLoader::new(pid, agent)
        .with_injection()
        .with_progress(move |step| {
            let _ = on_progress(
                &receiver,
                ProgressUpdate::SetLabel(Label::GameMessage {
                    text: step.to_owned(),
                }),
            );
        });

    launcher_data.progress_update(ProgressUpdate::SetLabel(Label::AskingGameVersion));
    let instance = spawn_blocking({
        let loader = loader.clone();
        move || loader.instance()
    })
    .await?
    .context("Failed to reach the game")?;
    if !instance.is_client {
        bail!("LiquidBounce cannot be loaded into a server");
    }
    if instance.version != build.mc_version {
        bail!(
            "LiquidBounce {} is made for Minecraft {}, the game is Minecraft {}",
            build.lb_version,
            build.mc_version,
            instance.version
        );
    }

    prelauncher::setup_mods(
        data,
        game,
        manifest,
        additional_mods,
        client,
        client_account,
        launcher_data,
    )
    .await?;

    let folder = game.client();
    let modloader = data.join("modloader");
    fs::create_dir_all(&folder).await?;
    fs::create_dir_all(&modloader).await?;
    let mut properties = vec![
        ("net.ccbluex.liquidbounce.api.url", client.url().to_owned()),
        (
            "net.ccbluex.liquidbounce.api.secure",
            client.is_secure().to_string(),
        ),
        (
            "net.ccbluex.liquidbounce.api.token",
            client.session_token().to_owned(),
        ),
    ];
    if loader.can_see(&folder) && loader.can_see(&modloader) {
        properties.push(("liquidbounce.folder", absolute(&folder)?));
        properties.push(("modloader.directory", absolute(&modloader)?));
    } else if is_portable {
        bail!(
            "The game runs in a sandbox that cannot see {}",
            folder.display()
        );
    } else {
        launcher_data.log(
            "The game runs in a sandbox without the launcher's files: \
             LiquidBounce keeps its settings in the game's own folder.",
        );
    }

    let Jars {
        optional,
        required,
        addons,
    } = grouped(jars_in(&game.mods()).await?, &manifest.mods);
    let mut client_jars = Vec::new();
    if !has_runtime_mod(&required).await {
        client_jars.push(artifact(data, manifest, "modloader-liquidbounce", launcher_data).await?);
    }

    if !optional.is_empty() {
        let names: Vec<_> = optional
            .iter()
            .filter_map(|jar| jar.file_stem())
            .map(|name| name.to_string_lossy())
            .collect();
        launcher_data.log(&format!(
            "Not loaded into a running game, as most mods cannot be and some break it: {}. \
             A game LiquidLauncher starts has them, another game has those in its own mods folder.",
            names.join(", ")
        ));
    }

    launcher_data.progress_update(ProgressUpdate::SetLabel(Label::LoadingIntoGame {
        commit: build.commit_id.clone(),
    }));
    client_jars.extend(required);
    let with_addons = client_jars.iter().chain(&addons).cloned().collect();
    let part = match load_jars(&loader, with_addons, &properties).await {
        Err(Error::Refused(reason)) if !addons.is_empty() => {
            launcher_data.log(&format!("The add-ons were left out: {reason}"));
            load_jars(&loader, client_jars, &properties).await
        }
        result => result,
    };
    let loaded = part.context("Failed to load the client into the game")?;

    launcher_data.progress_update(ProgressUpdate::set_to_max());
    launcher_data.progress_update(ProgressUpdate::SetLabel(Label::RunningInGame {
        version: instance.version.clone(),
    }));
    Ok((loader, loaded))
}

pub async fn unload(loader: &ModLoader) -> Result<Vec<String>, Error> {
    let loader = loader.clone();
    spawn_blocking(move || loader.unload("liquidbounce"))
        .await
        .map_err(io::Error::other)?
}

fn absolute(path: &Path) -> Result<String> {
    Ok(path
        .absolutize()?
        .to_str()
        .with_context(|| format!("{} is not UTF-8", path.display()))?
        .to_owned())
}

async fn load_jars(
    loader: &ModLoader,
    jars: Vec<PathBuf>,
    properties: &[(&'static str, String)],
) -> Result<Loaded, Error> {
    let (loader, properties) = (loader.clone(), properties.to_vec());
    spawn_blocking(move || {
        let properties: Vec<_> = properties
            .iter()
            .map(|(key, value)| (*key, value.as_str()))
            .collect();
        loader.load(&jars, &properties)
    })
    .await
    .map_err(io::Error::other)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_flatpak_games_files_in_its_data_folder() {
        let info = "[Application]\nname=org.example.Game\n\n[Instance]\ninstance-id=1\ninstance-path=/home/steve/.var/app/org.example.Game\n";
        assert_eq!(
            flatpak_folder(info),
            Some(PathBuf::from(
                "/home/steve/.var/app/org.example.Game/data/LiquidBounce"
            ))
        );
        assert_eq!(
            flatpak_folder("[Application]\nname=org.example.Game\n"),
            None
        );
    }
}
