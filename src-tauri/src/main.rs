#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Invoked by the NSIS uninstaller before installed files are removed.
    if std::env::args().any(|arg| arg == "--uninstall-cleanup") {
        ccappproxy_lib::cleanup::run_uninstall_cleanup();
        return;
    }
    ccappproxy_lib::run()
}
