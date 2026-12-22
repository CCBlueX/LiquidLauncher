use anyhow::Result;
use liquidlauncher_minecraft::auth::{offline_uuid, MinecraftAccount};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::auth::auth_manager;

/// An entry of the list. `Other` is one the launcher cannot use, like a TheAltening account.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Entry {
    Account(StoredAccount),
    Other(Value),
}

impl Entry {
    pub(super) fn account(&self) -> Option<&StoredAccount> {
        match self {
            Self::Account(account) => Some(account),
            Self::Other(_) => None,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type")]
pub(super) enum StoredAccount {
    #[serde(rename = "MicrosoftAccount", rename_all = "camelCase")]
    Microsoft {
        name: String,
        uuid: Uuid,
        auth_manager: Value,
        #[serde(flatten)]
        rest: Rest,
    },
    #[serde(rename = "CrackedAccount")]
    Offline {
        name: String,
        /// LiquidBounce saves it after the first login.
        #[serde(skip_serializing_if = "Option::is_none")]
        uuid: Option<Uuid>,
        #[serde(flatten)]
        rest: Rest,
    },
    #[serde(rename = "SessionAccount", rename_all = "camelCase")]
    Session {
        name: String,
        uuid: Uuid,
        access_token: String,
        #[serde(flatten)]
        rest: Rest,
    },
}

/// What LiquidBounce keeps next to every account, such as its bans.
type Rest = Map<String, Value>;

impl StoredAccount {
    /// Type as the frontend names it, name and UUID.
    pub(super) fn profile(&self) -> (&'static str, &str, Uuid) {
        match self {
            Self::Microsoft { name, uuid, .. } => ("Microsoft", name, *uuid),
            Self::Offline { name, uuid, .. } => {
                ("Offline", name, uuid.unwrap_or_else(|| offline_uuid(name)))
            }
            Self::Session { name, uuid, .. } => ("Session", name, *uuid),
        }
    }

    pub(super) fn id(&self) -> String {
        let (kind, _, uuid) = self.profile();
        format!("{kind}:{uuid}")
    }

    pub(super) fn rest_mut(&mut self) -> &mut Rest {
        match self {
            Self::Microsoft { rest, .. }
            | Self::Offline { rest, .. }
            | Self::Session { rest, .. } => rest,
        }
    }

    pub(super) fn from_launcher(account: &MinecraftAccount) -> Result<Self> {
        Ok(match account {
            MinecraftAccount::MsaAccount { state, name, id } => Self::Microsoft {
                name: name.clone(),
                uuid: *id,
                auth_manager: auth_manager::to_java(state)?,
                rest: Rest::new(),
            },
            MinecraftAccount::OfflineAccount { name, id } => Self::Offline {
                name: name.clone(),
                uuid: Some(*id),
                rest: Rest::new(),
            },
            MinecraftAccount::SessionAccount { name, id, token } => Self::Session {
                name: name.clone(),
                uuid: *id,
                access_token: token.clone(),
                rest: Rest::new(),
            },
        })
    }

    pub(super) fn into_launcher(self) -> Result<MinecraftAccount> {
        let (_, _, id) = self.profile();

        Ok(match self {
            Self::Microsoft {
                name, auth_manager, ..
            } => MinecraftAccount::MsaAccount {
                state: auth_manager::to_rust(&auth_manager)?,
                name,
                id,
            },
            Self::Offline { name, .. } => MinecraftAccount::OfflineAccount { name, id },
            Self::Session {
                name, access_token, ..
            } => MinecraftAccount::SessionAccount {
                name,
                id,
                token: access_token,
            },
        })
    }
}
