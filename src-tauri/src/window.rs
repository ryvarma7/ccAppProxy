//! Main window lifecycle: lazy creation and close-to-tray.
//!
//! The window is created from the config only when the user opens the UI.
//! Autostart launches (`--hidden`) create no WebView at all, so the app uses
//! only the Rust core while it runs in the tray. Closing to tray destroys the
//! window so WebView2 releases its memory; the next open recreates it.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Manager, WebviewWindowBuilder};

/// Set when the app is genuinely quitting (tray Quit, or close with
/// close-to-tray disabled). Destroying the last window normally makes Tauri
/// emit `ExitRequested { code: None }`; we prevent that unless this is set.
static ALLOW_EXIT: AtomicBool = AtomicBool::new(false);

pub fn allow_exit() {
    ALLOW_EXIT.store(true, Ordering::SeqCst);
}

pub fn exit_allowed() -> bool {
    ALLOW_EXIT.load(Ordering::SeqCst)
}

/// Show the main window, creating it on first use.
pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        return;
    }
    let Some(config) = app.config().app.windows.first().cloned() else {
        return;
    };
    match WebviewWindowBuilder::from_config(app, &config).and_then(|b| b.build()) {
        Ok(window) => {
            let _ = window.show();
            let _ = window.set_focus();
        }
        Err(err) => eprintln!("failed to create main window: {err}"),
    }
}
