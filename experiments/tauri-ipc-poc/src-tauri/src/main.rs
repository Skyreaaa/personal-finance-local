#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod store;

use std::{io, path::PathBuf};
use tauri::Manager;

struct SyntheticDb(PathBuf);

#[tauri::command]
fn get_demo_snapshot(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, SyntheticDb>,
) -> Result<store::DemoSnapshot, String> {
    // Registered Tauri commands are not automatically isolated by window.
    // Enforce the intended window at the command boundary as well.
    if window.label() != "main" {
        return Err("This experimental command is restricted to the main window".into());
    }
    store::read_snapshot(&state.0).map_err(|_| "Synthetic read failed".into())
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let dir = app.path().app_local_data_dir()?;
            let db = store::prepare_synthetic_db(&dir)
                .map_err(|error| io::Error::other(error.to_string()))?;
            app.manage(SyntheticDb(db));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![get_demo_snapshot])
        .run(tauri::generate_context!())
        .expect("Failed to start isolated Pennyglide IPC experiment");
}
