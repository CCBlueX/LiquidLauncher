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

use anyhow::Result as AnyResult;
use liquidbounce::auth::{shared, ClientAccount, ClientAccountAuthenticator};
use liquidbounce::client_api::{Client, UserInformation};
use liquidbounce::game_dir::GameDir;
use tauri::State;
use tauri_plugin_opener::open_url;

use super::client::handle_error;
use super::game_dir;
use crate::options::{Options, PremiumOptions};
use crate::runner::Runner;
use crate::AppState;

#[tauri::command]
pub async fn client_account(
    client: Client,
    options: Options,
) -> Result<Option<UserInformation>, String> {
    let game = game_dir(&options).await?;
    let Some(mut account) = shared::read(&game)
        .await
        .map_err(|e| format!("unable to read client account: {:?}", e))?
    else {
        return Ok(None);
    };

    if account.is_expired() {
        account = shared::renew(&game, account)
            .await
            .map_err(|e| format!("unable to update access token: {:?}", e))?;
    }

    client
        .fetch_user(&account)
        .await
        .map(Some)
        .map_err(|e| format!("unable to fetch user information: {:?}", e))
}

#[tauri::command]
pub async fn client_account_authenticate(
    client: Client,
    options: Options,
    app_state: State<'_, AppState>,
) -> Result<UserInformation, String> {
    ensure_client_stopped(&app_state)?;

    let account = ClientAccountAuthenticator::start_auth(|uri| {
        let _ = open_url(uri, None::<&str>);
    })
    .await
    .map_err(|e| format!("{}", e))?;

    let user = client
        .fetch_user(&account)
        .await
        .map_err(|e| format!("unable to fetch user information: {:?}", e))?;

    shared::write(&game_dir(&options).await?, Some(&account))
        .await
        .map_err(|e| format!("unable to store client account: {:?}", e))?;
    Ok(user)
}

#[tauri::command]
pub async fn client_account_logout(
    options: Options,
    app_state: State<'_, AppState>,
) -> Result<(), String> {
    ensure_client_stopped(&app_state)?;

    shared::write(&game_dir(&options).await?, None)
        .await
        .map_err(|e| format!("unable to store client account: {:?}", e))
}

fn ensure_client_stopped(app_state: &AppState) -> Result<(), String> {
    let running = !app_state
        .runner_instances
        .lock()
        .map_err(|e| format!("unable to lock runner instances: {:?}", e))?
        .is_empty();

    if running {
        return Err(
            "close LiquidBounce first, it would overwrite the account when it exits".to_string(),
        );
    }
    Ok(())
}

pub async fn skip_account(
    client: &Client,
    options: &PremiumOptions,
    game: &GameDir,
    runner: &Runner,
) -> Option<ClientAccount> {
    if !options.skip_advertisement {
        return None;
    }

    premium_account(client, game).await.unwrap_or_else(|e| {
        let message = format!("Failed to authenticate client account: {:?}", e);
        let _ = handle_error(runner, &message);
        None
    })
}

async fn premium_account(client: &Client, game: &GameDir) -> AnyResult<Option<ClientAccount>> {
    let Some(account) = shared::read(game).await? else {
        return Ok(None);
    };
    let account = shared::renew(game, account).await?;
    let premium = client.fetch_user(&account).await?.premium;
    Ok(premium.then_some(account))
}
