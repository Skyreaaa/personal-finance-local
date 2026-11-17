#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod store;
mod finance_adapter;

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

// Financial command transport only. The adapter reads synthetic local data
// with DTO fields matching the current Rust API; it is NOT a production
// replacement for the existing opening/current balance service.
#[tauri::command]
fn get_finance_overview_preview(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, SyntheticDb>,
) -> Result<finance_adapter::FinanceOverviewPreview, String> {
    if window.label() != "main" {
        return Err("This experimental command is restricted to the main window".into());
    }
    finance_adapter::overview(&state.0).map_err(|_| "Synthetic overview read failed".into())
}

#[tauri::command]
fn get_finance_transactions_preview(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, SyntheticDb>,
) -> Result<Vec<finance_adapter::TransactionPreview>, String> {
    if window.label() != "main" {
        return Err("This experimental command is restricted to the main window".into());
    }
    finance_adapter::recent_transactions(&state.0)
        .map_err(|_| "Synthetic transaction preview read failed".into())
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
        .invoke_handler(tauri::generate_handler![
            get_demo_snapshot,
            get_finance_overview_preview,
            get_finance_transactions_preview,
        ])
        .run(tauri::generate_context!())
        .expect("Failed to start isolated Pennyglide IPC experiment");
}
