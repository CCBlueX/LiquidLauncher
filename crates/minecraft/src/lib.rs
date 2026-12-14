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
use std::sync::{LazyLock, OnceLock};
use std::time::Duration;

use reqwest::{Client, ClientBuilder};

#[cfg(feature = "auth")]
pub mod auth;
pub mod error;
pub mod java;
pub mod launcher;
pub mod log;
pub mod progress;
mod rule_interpreter;
pub mod utils;
pub mod version;

pub static USER_AGENT: OnceLock<String> = OnceLock::new();

fn http_client_builder() -> ClientBuilder {
    let user_agent = USER_AGENT.get_or_init(|| {
        concat!("liquidlauncher-minecraft/", env!("CARGO_PKG_VERSION")).to_owned()
    });
    Client::builder()
        .user_agent(user_agent)
        .connect_timeout(Duration::from_secs(15))
        // Stall between reads, not a whole-request timeout: this client also
        // downloads large assets, which are slow but not stuck.
        .read_timeout(Duration::from_secs(60))
}

pub static HTTP_CLIENT: LazyLock<Client> = LazyLock::new(|| {
    http_client_builder().build().unwrap_or_else(|_| Client::new())
});
