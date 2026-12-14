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
use std::path::PathBuf;

use crate::options::Options;
use liquidbounce::game_dir::GameDir;

mod account;
mod builds;
mod client;
pub mod marketplace;

pub use account::*;
pub use builds::*;
pub use client::*;

/// A search query, or `None` when it is blank.
pub fn search_query(query: &Option<String>) -> Option<&str> {
    query
        .as_deref()
        .map(str::trim)
        .filter(|query| !query.is_empty())
}

/// Turns an error into the message the frontend shows: `Unable to <action>: <error>`.
pub fn failed(action: &str) -> impl FnOnce(anyhow::Error) -> String + '_ {
    move |error| format!("Unable to {action}: {error:#}")
}

/// The data directory of the options, once the `gameDir` an older launcher left in it is moved.
/// For every command that uses a game directory: its options may name another data directory
/// than the stored ones.
pub async fn data_directory(options: &Options) -> Result<PathBuf, String> {
    let data = options.start_options.data_directory();
    GameDir::migrate(&data)
        .await
        .map_err(|error| format!("{error:#}"))?;
    Ok(data)
}
