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

use tauri::State;
use tracing::warn;

use liquidlauncher_gui::commands::{failed, search_query};
use liquidbounce::builds;
use liquidbounce::client_api::Client;
use liquidlauncher_gui::AppState;
use liquidbounce::modrinth::{self, Held, ModrinthMod, Search};
use liquidlauncher_gui::options::Options;
use liquidbounce::prelauncher;

/// Modrinth mods for the selected build that it does not come with, and whether each is installed.
#[tauri::command]
pub(crate) async fn modrinth_search(
    client: Client,
    options: Options,
    query: Option<String>,
    app_state: State<'_, AppState>,
) -> Result<Search, String> {
    async {
        let build = builds::selected(&client, options.build_choice(), &app_state.build).await?;
        let query = search_query(&query);
        // A file the user added counts as installed once Modrinth knows it.
        let files = async {
            let dir = prelauncher::custom_mods_directory(
                &options.start_options.data_directory(),
                &build.branch,
                &build.mc_version,
            );
            anyhow::Ok(
                modrinth::file_projects(&dir)
                    .await
                    .inspect_err(|error| warn!("Failed to look up mod files: {:?}", error))
                    .unwrap_or_default(),
            )
        };
        let (hits, manifest, recommended, mut installed) = tokio::try_join!(
            modrinth::search(query, &build.mc_version, &build.subsystem),
            client.fetch_launch_manifest(build.build_id),
            client.fetch_mods(&build.mc_version, &build.subsystem),
            files,
        )?;

        let branch = options.version_options.options.get(&build.branch);
        installed.extend(
            branch
                .and_then(|branch| branch.modrinth_mods.get(&build.mc_version))
                .into_iter()
                .flatten()
                .map(|installed| installed.project_id.clone()),
        );

        let hits = modrinth::tell(
            hits,
            &Held {
                launched: &manifest.mods,
                recommended: &recommended,
                installed: &installed,
            },
        );
        anyhow::Ok(Search::new(hits, query, &build.mc_version, &build.subsystem))
    }
    .await
    .map_err(failed("search Modrinth"))
}

/// The newest version of a project for the selected build, to install or to update to.
#[tauri::command]
pub(crate) async fn modrinth_install(
    client: Client,
    options: Options,
    project_id: String,
    app_state: State<'_, AppState>,
) -> Result<ModrinthMod, String> {
    async {
        let build = builds::selected(&client, options.build_choice(), &app_state.build).await?;
        modrinth::newest(&project_id, &build.mc_version, &build.subsystem).await
    }
    .await
    .map_err(failed("install from Modrinth"))
}
