use backon::{ExponentialBuilder, Retryable};
use liquidbounce::builds::{self, BuildPage};
use liquidbounce::client_api::{Build, Changelog, Client};
use tauri::State;
use tracing::warn;

use super::failed;
use crate::options::Options;
use crate::AppState;

/// A page of the builds to choose from, releases or all of them as the options show them.
#[tauri::command]
pub async fn request_build_page(
    client: Client,
    options: Options,
    page: u32,
) -> Result<BuildPage, String> {
    builds::page(
        &client,
        page,
        options.launcher_options.show_nightly_builds,
        options.version_options.build_id,
    )
    .await
    .map_err(failed("request builds"))
}

#[tauri::command]
pub async fn setup_client(session_token: String) -> Result<Client, String> {
    Client::lookup(session_token).await
}

/// The build selected to launch, or `None` when the chosen one is gone.
#[tauri::command]
pub async fn request_build(
    client: Client,
    options: Options,
    app_state: State<'_, AppState>,
) -> Result<Option<Build>, String> {
    let chosen = options.version_options.build_id != -1;
    let is_gone = |error: &anyhow::Error| {
        chosen
            && error
                .downcast_ref::<reqwest::Error>()
                .and_then(reqwest::Error::status)
                == Some(reqwest::StatusCode::NOT_FOUND)
    };

    let build = (|| async {
        builds::fetch_selected(&client, options.build_choice(), &app_state.build).await
    })
    .retry(ExponentialBuilder::default())
    .when(|error| !is_gone(error))
    .notify(|err, dur| {
        warn!(
            "Failed to request the build. Retrying in {:?}. Error: {}",
            dur, err
        );
    })
    .await;

    match build {
        Ok(build) => Ok(Some(build)),
        Err(error) if is_gone(&error) => Ok(None),
        Err(error) => Err(format!("unable to request the build: {:?}", error)),
    }
}

#[tauri::command]
pub async fn fetch_changelog(client: Client, build_id: u32) -> Result<Changelog, String> {
    (|| async { client.fetch_changelog(build_id).await })
        .retry(ExponentialBuilder::default())
        .notify(|err, dur| {
            warn!(
                "Failed to fetch changelog. Retrying in {:?}. Error: {}",
                dur, err
            );
        })
        .await
        .map_err(|e| format!("unable to fetch changelog: {:?}", e))
}
