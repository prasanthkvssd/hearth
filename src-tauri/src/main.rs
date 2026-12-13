#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};
use tauri::{Manager, State};
#[derive(Clone, Serialize, Deserialize)]
struct Service {
    id: String,
    name: String,
    folder: String,
    command: String,
    port: Option<u16>,
    group: String,
}
struct Running {
    child: Child,
    logs: Arc<Mutex<Vec<String>>>,
}
#[derive(Default)]
struct Data {
    services: Vec<Service>,
    running: HashMap<String, Running>,
}
struct Store {
    data: Mutex<Data>,
    path: PathBuf,
    startup_warning: Option<String>,
}
type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn persist(path: &PathBuf, services: &Vec<Service>) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(services).map_err(err)?).map_err(err)?;
    std::fs::rename(tmp, path).map_err(err)
}
fn reader<R: Read + Send + 'static>(
    stream: R,
    logs: Arc<Mutex<Vec<String>>>,
    prefix: &'static str,
) {
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines() {
            match line {
                Ok(line) => {
                    if let Ok(mut l) = logs.lock() {
                        l.push(format!("{prefix}{line}"));
                        if l.len() > 2000 {
                            l.drain(..500);
                        }
                    }
                }
                Err(_) => break,
            }
        }
    });
}
#[derive(Serialize)]
struct Status {
    service: Service,
    running: bool,
    pid: Option<u32>,
}
#[tauri::command]
fn list(state: State<Store>) -> Result<Vec<Status>> {
    let mut d = state.data.lock().map_err(err)?;
    let services = d.services.clone();
    Ok(services
        .into_iter()
        .map(|service| {
            let pid = d
                .running
                .get_mut(&service.id)
                .and_then(|r| match r.child.try_wait() {
                    Ok(None) => Some(r.child.id()),
                    _ => None,
                });
            Status {
                service,
                running: pid.is_some(),
                pid,
            }
        })
        .collect())
}
#[tauri::command]
fn save(state: State<Store>, service: Service) -> Result<()> {
    if service.name.trim().is_empty()
        || service.command.trim().is_empty()
        || !std::path::Path::new(&service.folder).is_dir()
    {
        return Err("Enter a name, command and existing absolute folder".into());
    }
    if !std::path::Path::new(&service.folder).is_absolute() {
        return Err("Use an absolute folder path".into());
    }
    let mut d = state.data.lock().map_err(err)?;
    let mut next = d.services.clone();
    if let Some(s) = next.iter_mut().find(|s| s.id == service.id) {
        *s = service;
    } else {
        next.push(service);
    }
    persist(&state.path, &next)?;
    d.services = next;
    Ok(())
}
#[tauri::command]
fn start(state: State<Store>, id: String) -> Result<()> {
    let mut d = state.data.lock().map_err(err)?;
    if let Some(r) = d.running.get_mut(&id) {
        if r.child.try_wait().map_err(err)?.is_none() {
            return Ok(());
        }
    }
    let s = d
        .services
        .iter()
        .find(|s| s.id == id)
        .cloned()
        .ok_or("Unknown service")?;
    #[cfg(unix)]
    let mut cmd = {
        use std::os::unix::process::CommandExt;
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let mut c = Command::new(shell);
        c.args(["-lc", &s.command]);
        c.process_group(0);
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("cmd.exe");
        c.args(["/D", "/S", "/C", &s.command]);
        c
    };
    let mut child = cmd
        .current_dir(&s.folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(err)?;
    let logs = Arc::new(Mutex::new(Vec::new()));
    if let Some(o) = child.stdout.take() {
        reader(o, logs.clone(), "");
    }
    if let Some(o) = child.stderr.take() {
        reader(o, logs.clone(), "[stderr] ");
    }
    d.running.insert(id, Running { child, logs });
    Ok(())
}
fn terminate(r: &mut Running) -> Result<()> {
    if r.child.try_wait().map_err(err)?.is_some() {
        return Ok(());
    }
    let pid = r.child.id();
    #[cfg(unix)]
    {
        if unsafe { libc::kill(-(pid as i32), libc::SIGTERM) } != 0 {
            return Err(err(std::io::Error::last_os_error()));
        }
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if unsafe { libc::kill(-(pid as i32), 0) } != 0 {
                let _ = r.child.wait();
                return Ok(());
            }
            let _ = r.child.try_wait();
        }
        unsafe {
            libc::kill(-(pid as i32), libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        let status = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .status()
            .map_err(err)?;
        if !status.success() {
            return Err("taskkill failed".into());
        }
    }
    let _ = r.child.wait();
    Ok(())
}
#[tauri::command]
fn stop(state: State<Store>, id: String) -> Result<()> {
    // Terminate outside the lock: terminate() can block for up to ~2s waiting
    // for the process group to exit, and holding the data mutex that long
    // would freeze every other command (the UI polls list/logs every 1.5s).
    let r = {
        let mut d = state.data.lock().map_err(err)?;
        d.running.remove(&id)
    };
    if let Some(mut r) = r {
        terminate(&mut r)?;
        // Keep the (dead) entry so its logs stay readable until the next
        // start; don't clobber an instance started in the meantime.
        let mut d = state.data.lock().map_err(err)?;
        d.running.entry(id).or_insert(r);
    }
    Ok(())
}
#[tauri::command]
fn remove(state: State<Store>, id: String) -> Result<()> {
    // Take the running entry out first so terminate() runs without the lock.
    let r = {
        let mut d = state.data.lock().map_err(err)?;
        d.running.remove(&id)
    };
    if let Some(mut r) = r {
        terminate(&mut r)?;
    }
    let mut d = state.data.lock().map_err(err)?;
    let mut next = d.services.clone();
    next.retain(|s| s.id != id);
    persist(&state.path, &next)?;
    d.services = next;
    Ok(())
}
#[tauri::command]
fn logs(state: State<Store>, id: String) -> Result<Vec<String>> {
    let d = state.data.lock().map_err(err)?;
    match d.running.get(&id) {
        Some(r) => Ok(r.logs.lock().map_err(err)?.clone()),
        None => Ok(vec![]),
    }
}
#[tauri::command]
fn startup_warning(state: State<Store>) -> Result<Option<String>> {
    Ok(state.startup_warning.clone())
}
#[tauri::command]
fn ports() -> Result<String> {
    #[cfg(target_os = "macos")]
    let output = Command::new("/usr/sbin/lsof")
        .args(["-nP", "-iTCP", "-sTCP:LISTEN"])
        .output();
    #[cfg(target_os = "linux")]
    let output = Command::new("ss").args(["-ltnp"]).output();
    #[cfg(windows)]
    let output = Command::new("netstat").args(["-ano", "-p", "tcp"]).output();
    let o = output.map_err(err)?;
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
fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            std::fs::create_dir_all(&dir)?;
            let path = dir.join("services.json");
            let mut startup_warning = None;
            let services: Vec<Service> = if path.exists() {
                let bytes = std::fs::read(&path)?;
                match serde_json::from_slice(&bytes) {
                    Ok(services) => services,
                    Err(e) => {
                        // A corrupt config must not brick the app: quarantine it,
                        // start with an empty list and tell the user what happened.
                        let stamp = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or_default();
                        let backup = dir.join(format!("services.json.unreadable-{stamp}"));
                        let moved = match std::fs::rename(&path, &backup) {
                            Ok(()) => format!("moved to {}", backup.display()),
                            Err(rename_err) => format!(
                                "could not be moved ({rename_err}); it will be overwritten on the next save"
                            ),
                        };
                        startup_warning = Some(format!(
                            "Saved services could not be read ({e}). The file was {moved}. \
                             Starting with an empty list; restore the backup file manually \
                             if you need the old entries."
                        ));
                        vec![]
                    }
                }
            } else {
                vec![]
            };
            app.manage(Store {
                path,
                data: Mutex::new(Data {
                    services,
                    running: HashMap::new(),
                }),
                startup_warning,
            });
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
            startup_warning
        ])
        .build(tauri::generate_context!())
        .expect("DevHub startup failed")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                let state = app.state::<Store>();
                // Intentionally holds the lock while terminating: at exit
                // there is nothing left to keep responsive, and blocking
                // in-flight commands prevents a start from sneaking in a
                // process we would then orphan.
                if let Ok(mut d) = state.data.lock() {
                    for r in d.running.values_mut() {
                        let _ = terminate(r);
                    }
                };
            }
        });
}
