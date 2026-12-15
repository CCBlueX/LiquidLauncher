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

use anyhow::{bail, Result};

use minecraft_auth::java::{JavaAuthManager, MinecraftProfile};
use minecraft_auth::msa::MsaDeviceCode;
use reqwest::{StatusCode, Url};
use serde::{Deserialize, Serialize};
use uuid::{Builder, Uuid};

use crate::HTTP_CLIENT;

const PROFILE_URL: &str = "https://api.minecraftservices.com/minecraft/profile";

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum MinecraftAccount {
    #[serde(rename = "Premium")]
    MsaAccount {
        /// The serialized `JavaAuthManager` (MSA/Xbox Live/Minecraft Services
        /// tokens), refreshed lazily and re-saved after every login/refresh.
        state: serde_json::Value,
        name: String,
        id: Uuid,
    },
    #[serde(rename = "Offline")]
    OfflineAccount {
        name: String,
        #[serde(alias = "uuid")]
        id: Uuid,
    },
    /// A Minecraft access token without a Microsoft sign-in behind it.
    #[serde(rename = "Session")]
    SessionAccount {
        name: String,
        id: Uuid,
        token: String,
    },
}

impl MinecraftAccount {
    /// Authenticate using a Microsoft account via the device code flow.
    /// `on_code` is called once the code has been requested, and should
    /// display it and its verification URL to the user.
    ///
    /// WARNING: This will block until the user logs in or the code expires.
    pub async fn auth_msa_device_code<F>(on_code: F) -> Result<Self>
    where
        F: FnOnce(&MsaDeviceCode),
    {
        let manager = JavaAuthManager::builder(HTTP_CLIENT.clone())
            .login_device_code(on_code)
            .await?;

        Self::from_manager(manager).await
    }

    /// Authenticate using a Microsoft account via an embedded sign-in
    /// window. `show` opens Microsoft's login page in a webview and returns
    /// the URL it ends on.
    pub async fn auth_msa_webview<F, Fut>(show: F) -> Result<Self>
    where
        F: FnOnce(Url) -> Fut,
        Fut: Future<Output = Result<Url>>,
    {
        let manager = JavaAuthManager::builder(HTTP_CLIENT.clone())
            .login_webview(move |authorize_url| async move {
                show(authorize_url)
                    .await
                    .map_err(|e| minecraft_auth::Error::Webview(e.to_string()))
            })
            .await?;

        Self::from_manager(manager).await
    }

    /// Authenticate using an offline account
    /// Generates UUID from following format: OfflinePlayer:<username>
    /// Java/Kotlin equivalent: UUID.nameUUIDFromBytes("OfflinePlayer:$name".toByteArray())
    ///
    /// Explanation: [nameUUIDFromBytes] uses MD5 to generate a UUID from the input bytes.
    /// The input bytes are the UTF-8 bytes of the string "OfflinePlayer:$name".
    /// The UUID generated is a version 3 UUID, which is based on the MD5 hash of the input bytes.
    ///
    /// Returns a `MinecraftAccount::OfflineAccount` if successful
    pub fn auth_offline(username: String) -> Self {
        // Return offline account
        MinecraftAccount::OfflineAccount {
            id: offline_uuid(&username),
            name: username,
        }
    }

    pub async fn auth_msa_refresh_token(refresh_token: &str) -> Result<Self> {
        let manager = JavaAuthManager::builder(HTTP_CLIENT.clone())
            .login_refresh_token(refresh_token)
            .await?;

        Self::from_manager(manager).await
    }

    pub async fn auth_session(token: String) -> Result<Self> {
        let response = HTTP_CLIENT
            .get(PROFILE_URL)
            .bearer_auth(&token)
            .send()
            .await?;

        match response.status() {
            StatusCode::NOT_FOUND => return Err(minecraft_auth::Error::ProfileNotFound.into()),
            StatusCode::UNAUTHORIZED => bail!("This token is invalid or expired."),
            _ => {}
        }

        let profile: MinecraftProfile = response.error_for_status()?.json().await?;
        Ok(MinecraftAccount::SessionAccount {
            name: profile.name,
            id: profile.id,
            token,
        })
    }

    /// Refresh the access token if necessary
    pub async fn refresh(self) -> Result<MinecraftAccount> {
        match self {
            MinecraftAccount::MsaAccount { state, .. } => {
                let manager = JavaAuthManager::from_json(HTTP_CLIENT.clone(), &state)?;
                Self::from_manager(manager).await
            }
            offline @ MinecraftAccount::OfflineAccount { .. } => Ok(offline),
            session @ MinecraftAccount::SessionAccount { .. } => Ok(session),
        }
    }

    pub fn get_username(&self) -> &str {
        match self {
            MinecraftAccount::MsaAccount { name, .. } => name,
            MinecraftAccount::OfflineAccount { name, .. } => name,
            MinecraftAccount::SessionAccount { name, .. } => name,
        }
    }

    async fn from_manager(manager: JavaAuthManager) -> Result<Self> {
        manager.minecraft_token().await?;
        let profile = manager.profile().await?;
        let state = manager.to_json().await?;

        Ok(MinecraftAccount::MsaAccount {
            state,
            name: profile.name,
            id: profile.id,
        })
    }
}

/// Same as Java's `UUID.nameUUIDFromBytes("OfflinePlayer:<name>")`.
pub fn offline_uuid(username: &str) -> Uuid {
    let name = format!("OfflinePlayer:{username}");
    Builder::from_md5_bytes(md5::compute(name).into()).into_uuid()
}

#[cfg(test)]
mod tests {
    use super::offline_uuid;

    #[test]
    fn offline_uuid_matches_java() {
        assert_eq!(
            offline_uuid("Notch").to_string(),
            "b50ad385-829d-3141-a216-7e7d7539ba7f"
        );
    }
}
