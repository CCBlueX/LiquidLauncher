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
#[cfg(target_os = "linux")]
use anyhow::Result;
#[cfg(windows)]
use os_info::Version;
#[cfg(target_os = "macos")]
use tauri::window::EffectState;
#[cfg(any(windows, target_os = "macos"))]
use tauri::window::{Effect, EffectsBuilder};
use tauri::WebviewWindow;
#[cfg(target_os = "linux")]
use tauri::WindowEvent;
#[cfg(target_os = "linux")]
use tracing::info;
#[cfg(any(windows, target_os = "macos"))]
use tracing::warn;
#[cfg(target_os = "linux")]
use window_vibrancy::{apply_wayland_blur, clear_wayland_blur, RoundedRect};

pub fn apply_effects(window: &WebviewWindow) {
    // Acrylic lags while the window is dragged before Windows 11 22H2.
    #[cfg(windows)]
    {
        let acrylic = matches!(
            os_info::get().version(),
            Version::Semantic(_, _, build) if *build >= 22621
        );
        let effect = if acrylic {
            Effect::Acrylic
        } else {
            Effect::Blur
        };
        if let Err(error) = window.set_effects(EffectsBuilder::new().effect(effect).build())
        {
            warn!("Failed to blur the window: {error}");
        }
    }

    // Same corners as `.window.rounded` in Window.svelte.
    #[cfg(target_os = "macos")]
    if let Err(error) = window.set_effects(
        EffectsBuilder::new()
            .effect(Effect::HudWindow)
            .state(EffectState::Active)
            .radius(8.0)
            .build(),
    ) {
        warn!("Failed to blur the window: {error}");
    }

    // Inside the rounded corners of `.window.rounded` in Window.svelte, again on every resize.
    #[cfg(target_os = "linux")]
    {
        let blur = |window: &WebviewWindow| -> Result<()> {
            if !window.is_visible()? {
                return Ok(());
            }

            let size = window
                .inner_size()?
                .to_logical::<u32>(window.scale_factor()?);
            let rect = RoundedRect {
                width: size.width,
                height: size.height,
                radius: 8,
            };
            clear_wayland_blur(window)?;
            apply_wayland_blur(window, Some(rect))?;
            Ok(())
        };
        match blur(window) {
            Ok(()) => {
                let resized = window.clone();
                window.on_window_event(move |event| {
                    if matches!(
                        event,
                        WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }
                    ) {
                        let _ = blur(&resized);
                    }
                });
            }
            Err(error) => info!("No window blur: {error:#}"),
        }
    }
}
