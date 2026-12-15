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

use anyhow::Result;
use sha1::{Digest, Sha1};
use sha2::{Sha256, Sha512};
use std::path::PathBuf;

pub fn sha1sum(path: &PathBuf) -> Result<String> {
    let hash = Sha1::digest(std::fs::read(path)?);
    Ok(base16ct::lower::encode_string(&hash))
}

/// Lowercase hex.
pub fn sha256(bytes: &[u8]) -> String {
    base16ct::lower::encode_string(&Sha256::digest(bytes))
}

pub fn sha512(bytes: &[u8]) -> String {
    base16ct::lower::encode_string(&Sha512::digest(bytes))
}
