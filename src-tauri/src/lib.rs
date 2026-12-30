pub mod clients;
pub mod cleanup;
pub mod commands;
pub mod config;
pub mod engine;
pub mod error;
pub mod journal;
pub mod models;
pub mod proxy;
pub mod secrets;
pub mod tray;
pub mod window;

use std::sync::Arc;

use tauri::Manager;

use crate::engine::Engine;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            window::show_main_window(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .setup(|app| {
            let engine = Arc::new(Engine::new_real()?);
            engine.attach_app(app.handle().clone());
            if let Err(err) = engine.recover() {
                eprintln!("startup recovery failed: {err}");
            }
            // Re-register the Windows startup entry if it was lost (e.g. after
            // reinstalling the app, which clears the Run key on uninstall) or
            // if the exe moved. Rewriting refreshes the path to this exe.
            {
                use tauri_plugin_autostart::ManagerExt;
                if engine.config().autostart {
                    let _ = app.autolaunch().enable();
                }
            }
            let launched_hidden = std::env::args().any(|a| a == "--hidden");
            let should_autostart_proxy = launched_hidden && engine.config().autostart;
            app.manage(engine.clone());
            tray::build_tray(app)?;
            // Window is created lazily (`create: false` in tauri.conf.json).
            // Autostart launches stay windowless; normal launches open the UI.
            if !launched_hidden {
                window::show_main_window(app.handle());
            }
            // On Windows boot (autostart launch), turn the proxy ON so the
            // local server is ready before the user opens Claude Desktop.
            if should_autostart_proxy {
                tauri::async_runtime::spawn(async move {
                    if engine.status().running {
                        return;
                    }
                    if let Err(err) = engine.toggle_on().await {
                        eprintln!("autostart proxy failed: {err}");
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let close_to_tray = window
                    .app_handle()
                    .state::<Arc<Engine>>()
                    .inner()
                    .config()
                    .close_to_tray;
                if close_to_tray {
                    api.prevent_close();
                    // Destroy instead of hiding so WebView2 frees its
                    // processes. The tray reopens a fresh window.
                    let _ = window.destroy();
                } else {
                    window::allow_exit();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_config,
            commands::save_profile,
            commands::delete_profile,
            commands::set_active_profile,
            commands::fetch_models,
            commands::test_provider,
            commands::verify_model,
            commands::toggle,
            commands::get_status,
            commands::restart_client,
            commands::open_logs,
            commands::set_theme,
            commands::set_density,
            commands::set_accent,
            commands::set_tray_close_to_tray,
            commands::set_autostart,
            commands::get_version,
            commands::get_recovery_error,
            commands::complete_onboarding,
            commands::set_selected_model,
            commands::set_proxy_token,
            commands::has_key,
            commands::get_app_models,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, event| {
        // Destroying the main window (close-to-tray) makes Tauri request an
        // exit with no code. Keep the tray process alive until the user quits.
        if let tauri::RunEvent::ExitRequested { code: None, api, .. } = event {
            if !window::exit_allowed() {
                api.prevent_exit();
            }
        }
    });
}
