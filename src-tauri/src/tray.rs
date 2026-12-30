//! System tray icon: Open, Toggle Proxy, Quit.

use std::sync::Arc;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Emitter, Manager};

use crate::engine::Engine;

const TRAY_ID: &str = "main-tray";
const MENU_OPEN: &str = "open";
const MENU_TOGGLE: &str = "toggle";
const MENU_QUIT: &str = "quit";

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn toggle_from_tray(app: &AppHandle) {
    let engine = app.state::<Arc<Engine>>().inner().clone();
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = if engine.status().running {
            engine.toggle_off().await
        } else {
            engine.toggle_on().await
        };
        if let Err(err) = result {
            let _ = handle.emit("error", err.to_string());
        }
        let _ = handle.emit("status-changed", ());
    });
}

fn quit_from_tray(app: &AppHandle) {
    let engine = app.state::<Arc<Engine>>().inner().clone();
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        match engine.toggle_off().await {
            Ok(_) => handle.exit(0),
            Err(err) => {
                let _ = handle.emit("error", format!("Restore failed: {err}"));
                let _ = handle.emit("status-changed", ());
            }
        }
    });
}

pub fn build_tray(app: &App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, MENU_OPEN, "Open", true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, MENU_TOGGLE, "Toggle Proxy", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, MENU_QUIT, "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &toggle, &quit])?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("ccAppProxy")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            MENU_OPEN => show_main_window(app),
            MENU_TOGGLE => toggle_from_tray(app),
            MENU_QUIT => quit_from_tray(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}
