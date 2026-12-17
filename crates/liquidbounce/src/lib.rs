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
#[cfg(feature = "attach")]
pub mod attach;
pub mod auth;
pub mod builds;
pub mod client_api;
pub mod client_api_target;
pub mod fabric;
pub mod game_dir;
pub mod instance;
#[cfg(feature = "marketplace")]
pub mod marketplace;
#[cfg(feature = "modrinth")]
pub mod modrinth;
pub mod prelauncher;
mod repository;
pub mod utils;
