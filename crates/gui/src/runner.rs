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
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};
use serde::Serialize;
use serde_json::json;
use tauri::{Emitter, Window};
use tokio::sync::oneshot;

use liquidbounce::instance::Instance;

pub type ShareableWindow = Arc<Mutex<Window>>;

pub struct RunnerInstance {
    pub terminator: Option<oneshot::Sender<()>>,
    pub instance: Instance,
}

pub type RunnerInstances = Arc<Mutex<BTreeMap<u32, RunnerInstance>>>;

#[derive(Clone)]
pub struct Runner {
    pub id: u32,
    pub window: ShareableWindow,
    pub instances: RunnerInstances,
}

impl Runner {
    pub fn emit(&self, event: &str, payload: impl Serialize + Clone) -> Result<()> {
        self.window
            .lock()
            .map_err(|_| anyhow!("Window lock is poisoned"))?
            .emit(event, payload)?;
        Ok(())
    }

    pub fn update(&self, change: impl FnOnce(&mut Instance)) {
        if let Some(runner) = self.instances.lock().unwrap().get_mut(&self.id) {
            change(&mut runner.instance);
        }
        let _ = self.emit("client-running", json!({ "id": self.id }));
    }
}
