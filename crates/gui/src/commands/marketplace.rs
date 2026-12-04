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

use anyhow::Context;
use tauri::State;

use super::{failed, search_query};
use liquidbounce::builds;
use liquidbounce::client_api::Client;
use liquidbounce::game_dir::GameDir;
use crate::AppState;
use liquidbounce::marketplace::view::{self, Browse, Detail, Library, Remote, Selected};
use liquidbounce::marketplace::{self, api, ItemType, SubscribedItem};
use crate::options::Options;

/// Takes the options from the frontend, like `run_client`: Settings stores them only once it
/// closes, so the stored ones may point at another data directory.
async fn game_dir(app_state: &AppState, options: &Options) -> anyhow::Result<GameDir> {
    let (_, game) = app_state.folders(options).await.map_err(anyhow::Error::msg)?;
    Ok(game)
}

/// The installed add-ons, themes and scripts. Without `check` it reads the disk alone and returns at
/// once.
#[tauri::command]
pub async fn get_marketplace_library(
    client: Client,
    options: Options,
    check: bool,
    app_state: State<'_, AppState>,
) -> Result<Library, String> {
    let (build, remote) = if check {
        match builds::selected(&client, options.build_choice(), &app_state.build).await {
            Ok(build) => (Some(build), Remote::Check(&client)),
            Err(error) => {
                let error = format!("Unable to check the marketplace: {error:#}");
                (None, Remote::Failed(error))
            }
        }
    } else {
        (builds::kept(options.build_choice(), &app_state.build), Remote::Skip)
    };

    let selected = Selected {
        build: build.as_ref(),
        latest: options.version_options.build_id == -1,
    };
    async { view::library(&game_dir(&app_state, &options).await?, &selected, remote).await }
        .await
        .map_err(failed("read the marketplace subscriptions"))
}

#[tauri::command]
pub async fn browse_marketplace(
    client: Client,
    options: Options,
    item_type: ItemType,
    query: Option<String>,
    app_state: State<'_, AppState>,
) -> Result<Browse, String> {
    async {
        let build = builds::selected(&client, options.build_choice(), &app_state.build).await?;
        let game = game_dir(&app_state, &options).await?;
        view::browse(&client, &game, &build, item_type, search_query(&query)).await
    }
    .await
    .map_err(failed("browse the marketplace"))
}

#[tauri::command]
pub async fn get_marketplace_item(
    client: Client,
    options: Options,
    item_id: u32,
    app_state: State<'_, AppState>,
) -> Result<Detail, String> {
    async {
        let build = builds::selected(&client, options.build_choice(), &app_state.build).await?;
        view::detail(&client, &game_dir(&app_state, &options).await?, &build, item_id).await
    }
    .await
    .map_err(failed("load the item"))
}

/// Installs a theme or script at once, and an add-on in the revision that fits the selected build.
/// While the game runs, all of them wait until it exits.
#[tauri::command]
pub async fn install_marketplace_item(
    client: Client,
    options: Options,
    item_id: u32,
    name: String,
    item_type: ItemType,
    app_state: State<'_, AppState>,
) -> Result<(), String> {
    let item = SubscribedItem {
        name,
        id: item_id,
        item_type,
    };

    async {
        let revision = if marketplace::game_running() {
            None
        } else if item_type == ItemType::Addon {
            let build = builds::selected(&client, options.build_choice(), &app_state.build).await?;
            Some(marketplace::install_target(&client, &build, &item).await?)
        } else {
            let newest = api::revisions(&client, item_id, 1).await?;
            Some(newest.first().context("Nothing is published yet")?.id)
        };

        marketplace::add(&client, &game_dir(&app_state, &options).await?, item, revision).await
    }
    .await
    .map_err(failed("install marketplace item"))
}

#[tauri::command]
pub async fn remove_marketplace_item(
    options: Options,
    item_id: u32,
    app_state: State<'_, AppState>,
) -> Result<(), String> {
    async { marketplace::remove(&game_dir(&app_state, &options).await?, item_id).await }
        .await
        .map_err(failed("remove marketplace item"))
}
