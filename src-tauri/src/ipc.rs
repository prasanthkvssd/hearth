use crate::bridge::Bridge;
use crate::manager::{Failure, Manager, Result, Status};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{self, BufRead, BufReader, Read, Write},
    os::fd::AsRawFd,
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

#[derive(Deserialize)]
#[serde(
    tag = "tool",
    content = "arguments",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum Request {
    ListServices { folder: Option<String> },
    EnsureRunning { folder: String, service: String },
    StopService { id: String },
    GetLogs { id: String, lines: Option<usize> },
}
fn summary(s: Status) -> Value {
    let mut value = json!(s.runtime);
    value["id"] = json!(s.service.id);
    value["name"] = json!(s.service.name);
    value["folder"] = json!(s.service.folder);
    value
}
fn dispatch(manager: &Arc<Manager>, bridge: &Bridge, request: Request) -> Result<Value> {
    let tool = match &request {
        Request::ListServices { .. } => "list_services",
        Request::EnsureRunning { .. } => "ensure_running",
        Request::StopService { .. } => "stop_service",
        Request::GetLogs { .. } => "get_logs",
    };
    let _call = bridge.admit(tool)?;

    match request {
        Request::ListServices { folder } => Ok(
            json!({"services": manager.list(folder.as_deref()).into_iter().map(summary).collect::<Vec<_>>()}),
        ),
        Request::EnsureRunning { folder, service } => {
            manager.ensure(&folder, &service).map(summary)
        }
        Request::StopService { id } => {
            manager.stop(&id)?;
            Ok(json!({"id":id, "stopped":true}))
        }
        Request::GetLogs { id, lines } => {
            Ok(json!({"id":id,"lines":manager.logs(&id,lines.unwrap_or(100))?}))
        }
    }
}
fn reply(stream: &mut UnixStream, manager: &Arc<Manager>, bridge: &Bridge) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut frame = Vec::new();
    BufReader::new(&*stream)
        .take(65537)
        .read_until(b'\n', &mut frame)?;
    if frame.is_empty() {
        return Ok(());
    }
    let result = if frame.len() > 65536 || frame.last() != Some(&b'\n') {
        Err(Failure::new(
            "invalid_request",
            "Expected one newline-delimited request of at most 64 KiB.",
        ))
    } else {
        serde_json::from_slice(&frame)
            .map_err(|e| Failure::new("invalid_request", e.to_string()))
            .and_then(|r| dispatch(manager, bridge, r))
    };
    let response = match result {
        Ok(value) => json!({"result":value}),
        Err(error) => json!({"error":error}),
    };
    serde_json::to_writer(&mut *stream, &response)?;
    stream.write_all(b"\n")
}

// The instance lock outlives the listening socket and serializes stale-socket cleanup.
pub struct Endpoint {
    path: PathBuf,
    _lock: File,
}
impl Endpoint {
    pub fn reachable(&self) -> bool {
        // An empty connection probes the actual listener without admitting a tool call.
        UnixStream::connect(&self.path).is_ok()
    }
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
pub fn directory() -> PathBuf {
    std::env::var_os("DEVHUB_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/tmp/devhub-{}", unsafe { libc::geteuid() })))
}
pub fn listen(dir: &Path, manager: Arc<Manager>, bridge: Arc<Bridge>) -> io::Result<Endpoint> {
    match DirBuilder::new().mode(0o700).create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "DevHub needs a private, user-owned runtime directory (0700).",
        ));
    }
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join("instance.lock"))?;
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::other(
            "Another DevHub instance is already running.",
        ));
    }
    let path = dir.join("control.sock");
    if let Ok(meta) = fs::symlink_metadata(&path) {
        if !meta.file_type().is_socket() {
            return Err(io::Error::other(
                "Expected a Unix socket at DevHub's control path.",
            ));
        }
        fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, Permissions::from_mode(0o600))?;
    let clients = Arc::new(AtomicUsize::new(0));
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            if clients.fetch_add(1, Ordering::Relaxed) >= 32 {
                clients.fetch_sub(1, Ordering::Relaxed);
                let _=stream.write_all(b"{\"error\":{\"code\":\"busy\",\"message\":\"Too many active requests. Retry shortly.\"}}\n");
                continue;
            }
            let clients = clients.clone();
            let manager = manager.clone();
            let bridge = bridge.clone();
            thread::spawn(move || {
                let _ = reply(&mut stream, &manager, &bridge);
                clients.fetch_sub(1, Ordering::Relaxed);
            });
        }
    });
    Ok(Endpoint { path, _lock: lock })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashboard_switch_blocks_all_tools_and_persists() {
        let config = std::env::temp_dir().join(format!(
            "devhub-access-test-{}-{:?}",
            std::process::id(),
            thread::current().id()
        ));
        fs::create_dir(&config).unwrap();
        let manager = Manager::open(&config).unwrap();
        let bridge = Bridge::load(&config).unwrap();
        let list = || Request::ListServices { folder: None };

        assert!(dispatch(&manager, &bridge, list()).is_ok());
        let running_call = bridge.admit("ensure_running").unwrap();
        bridge.set_enabled(false).unwrap();
        let status = json!(bridge.status(true));
        assert_eq!(status["active_calls"], 1);
        assert_eq!(status["last_call"]["tool"], "ensure_running");
        drop(running_call);

        for request in [
            list(),
            Request::EnsureRunning {
                folder: "/".into(),
                service: "test".into(),
            },
            Request::StopService { id: "test".into() },
            Request::GetLogs {
                id: "test".into(),
                lines: None,
            },
        ] {
            assert_eq!(
                dispatch(&manager, &bridge, request).unwrap_err().code,
                "mcp_disabled"
            );
        }
        assert_eq!(json!(bridge.status(true))["active_calls"], 0);
        assert_eq!(
            json!(Bridge::load(&config).unwrap().status(true))["enabled"],
            false
        );

        bridge.set_enabled(true).unwrap();
        assert!(dispatch(&manager, &bridge, list()).is_ok());
        assert_eq!(
            json!(Bridge::load(&config).unwrap().status(true))["enabled"],
            true
        );

        // A failed preference write must leave the UI and request admission in agreement.
        let marker = config.join("agent-access.disabled");
        fs::create_dir(&marker).unwrap();
        assert_eq!(
            bridge.set_enabled(false).unwrap_err().code,
            "preference_error"
        );
        assert!(dispatch(&manager, &bridge, list()).is_ok());
        fs::remove_dir(marker).unwrap();
        fs::remove_dir(config).unwrap();
    }
}
