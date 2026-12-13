#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod bridge;
#[cfg(unix)]
mod ipc;
mod listeners;
mod manager;
mod run_logs;

use bridge::{Bridge, BridgeStatus};
use manager::{Manager, Result, Service, Status};
use std::{process::Command, sync::Arc};
use tauri::{Manager as _, State};

type Store<'a> = State<'a, Arc<Manager>>;
#[tauri::command]
fn list(state: Store<'_>) -> Vec<Status> {
    state.list(None)
}
#[tauri::command]
fn start(state: Store<'_>, id: String) -> Result<()> {
    state.inner().start(&id)
}
#[tauri::command]
fn save(state: Store<'_>, service: Service) -> Result<()> {
    state.save(service)
}
#[tauri::command]
async fn stop(state: Store<'_>, id: String) -> Result<()> {
    let manager = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || manager.stop(&id))
        .await
        .map_err(|e| manager::Failure::new("hearth_error", e.to_string()))?
}
#[tauri::command]
async fn remove(state: Store<'_>, id: String) -> Result<()> {
    let manager = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || manager.remove(&id))
        .await
        .map_err(|e| manager::Failure::new("hearth_error", e.to_string()))?
}
#[tauri::command]
fn logs(state: Store<'_>, id: String) -> Result<Vec<String>> {
    state.logs(&id, 2000)
}
#[tauri::command]
fn startup_warning(state: Store<'_>) -> Option<String> {
    state.warning.clone()
}

#[tauri::command]
fn mcp_status(app: tauri::AppHandle, state: State<'_, Arc<Bridge>>) -> BridgeStatus {
    #[cfg(unix)]
    let available = app.state::<ipc::Endpoint>().reachable();
    #[cfg(not(unix))]
    let available = {
        let _ = app;
        false
    };
    state.status(available)
}

#[tauri::command]
fn set_mcp_enabled(state: State<'_, Arc<Bridge>>, enabled: bool) -> Result<()> {
    state.set_enabled(enabled)
}

#[tauri::command]
fn ports() -> std::result::Result<String, String> {
    #[cfg(target_os = "macos")]
    let output = Command::new("/usr/sbin/lsof")
        .args(["-nP", "-iTCP", "-sTCP:LISTEN"])
        .output();
    #[cfg(target_os = "linux")]
    let output = Command::new("ss").args(["-ltnp"]).output();
    #[cfg(windows)]
    let output = Command::new("netstat").args(["-ano", "-p", "tcp"]).output();
    let o = output.map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&o.stdout);
    #[cfg(windows)]
    return Ok(text
        .lines()
        .filter(|l| l.contains("LISTENING"))
        .collect::<Vec<_>>()
        .join("\n"));
    #[cfg(not(windows))]
    Ok(if text.is_empty() {
        String::from_utf8_lossy(&o.stderr).into_owned()
    } else {
        text.into_owned()
    })
}
/// Hearth was called DevHub, with config under `local.devhub.manager`. Move that
/// folder to the new identifier's path once, so saved services carry over.
fn adopt_legacy_config(dir: &std::path::Path) {
    let Some(legacy) = dir.parent().map(|p| p.join("local.devhub.manager")) else {
        return;
    };
    if dir.exists() || !legacy.is_dir() {
        return;
    }
    if let Err(error) = std::fs::rename(&legacy, dir) {
        eprintln!(
            "Could not move {} to {}: {error}",
            legacy.display(),
            dir.display()
        );
    }
}
fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = match std::env::var_os("HEARTH_CONFIG_DIR") {
                Some(dir) => std::path::PathBuf::from(dir),
                None => {
                    let dir = app.path().app_config_dir()?;
                    adopt_legacy_config(&dir);
                    dir
                }
            };
            let manager = Manager::open(&dir)?;
            let bridge = Arc::new(Bridge::load(&dir)?);
            #[cfg(unix)]
            app.manage(ipc::listen(
                &ipc::directory(),
                manager.clone(),
                bridge.clone(),
            )?);
            app.manage(bridge);
            app.manage(manager);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list,
            save,
            start,
            stop,
            remove,
            logs,
            ports,
            startup_warning,
            mcp_status,
            set_mcp_enabled
        ])
        .build(tauri::generate_context!())
        .expect("Hearth startup failed")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                app.state::<Arc<Manager>>().shutdown();
            }
        });
}
