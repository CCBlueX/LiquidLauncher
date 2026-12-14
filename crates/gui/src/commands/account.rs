use liquidbounce::auth::{shared, ClientAccount, ClientAccountAuthenticator};
use liquidbounce::client_api::{Client, UserInformation};
use liquidbounce::game_dir::GameDir;
use tauri::State;
use tauri_plugin_opener::open_url;

use super::client::handle_error;
use crate::options::{Options, PremiumOptions};
use crate::runner::Runner;
use crate::AppState;

#[tauri::command]
pub async fn client_account(
    client: Client,
    options: Options,
    app_state: State<'_, AppState>,
) -> Result<Option<UserInformation>, String> {
    let (_, game) = app_state.folders(&options).await?;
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

    let (_, game) = app_state.folders(&options).await?;
    shared::write(&game, Some(&account))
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

    let (_, game) = app_state.folders(&options).await?;
    shared::write(&game, None)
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

async fn premium_account(client: &Client, game: &GameDir) -> anyhow::Result<Option<ClientAccount>> {
    let Some(account) = shared::read(game).await? else {
        return Ok(None);
    };
    let account = shared::renew(game, account).await?;
    let premium = client.fetch_user(&account).await?.premium;
    Ok(premium.then_some(account))
}
