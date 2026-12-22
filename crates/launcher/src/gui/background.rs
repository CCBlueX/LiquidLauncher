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

use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(target_os = "linux")]
use gdkx11::{functions::x11_get_server_time, X11Window};
#[cfg(target_os = "linux")]
use gtk::prelude::{Cast, WidgetExt};
use liquidlauncher_gui::AppState;
#[cfg(target_os = "linux")]
use tauri::WebviewWindow;
use tauri::{AppHandle, CloseRequestApi, Emitter, Manager, Window};

static HIDDEN: AtomicBool = AtomicBool::new(false);

pub(crate) fn hide(window: &Window) {
    HIDDEN.store(true, Ordering::SeqCst);
    let _ = window.hide();
}

pub(crate) fn show(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window("main") else {
            return;
        };

        HIDDEN.store(false, Ordering::SeqCst);
        #[cfg(target_os = "linux")]
        if !window.is_focused().unwrap_or(false) {
            // An open window often can't raise itself, but a newly shown one opens in front.
            let _ = window.hide();
            allow_focus(&window);
        }
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        let _ = window.emit("launcher-shown", ());
    });
}

#[cfg(target_os = "linux")]
fn allow_focus(window: &WebviewWindow) {
    let x11_window = window
        .gtk_window()
        .ok()
        .and_then(|window| window.window())
        .and_then(|window| window.downcast::<X11Window>().ok());

    if let Some(window) = x11_window {
        window.set_user_time(x11_get_server_time(&window));
    }
}

pub(crate) fn show_if_hidden(app: &AppHandle) {
    if HIDDEN.load(Ordering::SeqCst) {
        show(app);
    }
}

pub(crate) fn close(window: &Window, api: &CloseRequestApi) {
    if window.state::<AppState>().is_playing() {
        api.prevent_close();
        hide(window);
    } else {
        window.app_handle().exit(0);
    }
}

pub(crate) fn quit_after_last_game(window: &Window) {
    let is_visible = window.is_visible().unwrap_or(true);
    let is_hidden = !is_visible && HIDDEN.load(Ordering::SeqCst);

    if is_hidden && !window.state::<AppState>().has_instances() {
        window.app_handle().exit(0);
    }
}
