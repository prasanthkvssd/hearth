use crate::{
    listeners::{self, Probe},
    run_logs::{self, Logs},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fmt, fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Failure {
    pub code: String,
    pub message: String,
}
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Failure {}
impl Failure {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
    fn internal(e: impl fmt::Display) -> Self {
        Self::new("devhub_error", e.to_string())
    }
}
pub type Result<T> = std::result::Result<T, Failure>;

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Policy {
    Fixed,
    Automatic,
    Process,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Service {
    pub id: String,
    pub name: String,
    pub folder: String,
    pub command: String,
    pub port: Option<u16>,
    pub group: String,
    #[serde(default)]
    pub port_policy: Option<Policy>,
}
impl Service {
    fn policy(&self) -> Policy {
        self.port_policy.unwrap_or(if self.port.is_some() {
            Policy::Fixed
        } else {
            Policy::Process
        })
    }
    /// Automatic without `$PORT` in the command: the server picks its own port, as it
    /// would in a terminal, and DevHub follows it. Windows cannot see a server's ports,
    /// so there DevHub always assigns one.
    fn follows_server(&self) -> bool {
        cfg!(unix) && self.policy() == Policy::Automatic && !uses_port(&self.command)
    }
}

/// Whether a command passes DevHub's port on, as `$PORT`, `${PORT}` or `${PORT:-…}`.
fn uses_port(command: &str) -> bool {
    let bare = command.match_indices("$PORT").any(|(i, m)| {
        !command[i + m.len()..].starts_with(|c: char| c == '_' || c.is_ascii_alphanumeric())
    });
    bare || ["${PORT}", "${PORT:", "${PORT-"]
        .iter()
        .any(|form| command.contains(form))
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Starting,
    Ready,
    Running,
    Stopping,
    Stopped,
    Failed,
}
impl Phase {
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Starting | Self::Ready | Self::Running | Self::Stopping
        )
    }
}
#[derive(Clone, Serialize)]
pub struct Runtime {
    pub state: Phase,
    pub pid: Option<u32>,
    pub port: Option<u16>,
    pub url: Option<String>,
    pub error: Option<Failure>,
    #[serde(skip)]
    probe_requested: bool,
    #[serde(skip)]
    probe_number: u64,
}
impl Default for Runtime {
    fn default() -> Self {
        Self {
            state: Phase::Stopped,
            pid: None,
            port: None,
            url: None,
            error: None,
            probe_requested: false,
            probe_number: 0,
        }
    }
}
#[derive(Serialize)]
pub struct Status {
    pub service: Service,
    #[serde(flatten)]
    pub runtime: Runtime,
}
struct Run {
    launched: Service,
    status: Mutex<Runtime>,
    changed: Condvar,
    logs: Logs,
}
impl Run {
    fn update(&self, f: impl FnOnce(&mut Runtime)) {
        f(&mut self.status.lock().unwrap());
        self.changed.notify_all();
    }
    fn cancel(&self) {
        self.update(|s| {
            if s.state.active() {
                s.state = Phase::Stopping;
                s.url = None;
            }
        });
    }
    fn wait_for_readiness(&self) -> Runtime {
        let mut status = self.status.lock().unwrap();
        let observed = status.probe_number;
        if status.state == Phase::Ready {
            // A previously published URL may have gone offline between dashboard polls.
            status.probe_requested = true;
            self.changed.notify_all();
        }
        self.changed
            .wait_while(status, |s| {
                s.state == Phase::Starting
                    || (s.state == Phase::Ready && s.probe_number == observed)
            })
            .unwrap()
            .clone()
    }
    fn wait(&self, until: impl Fn(&Runtime) -> bool) -> Runtime {
        let s = self
            .changed
            .wait_while(self.status.lock().unwrap(), |s| !until(s))
            .unwrap();
        s.clone()
    }
}
#[derive(Default)]
struct Data {
    services: Vec<Service>,
    runs: HashMap<String, Arc<Run>>,
    removing: HashSet<String>,
    closing: bool,
}
pub struct Manager {
    data: Mutex<Data>,
    path: PathBuf,
    log_dir: PathBuf,
    pub warning: Option<String>,
}

fn folder_key(folder: &str) -> PathBuf {
    fs::canonicalize(folder).unwrap_or_else(|_| PathBuf::from(folder))
}
fn unknown(id: &str) -> Failure {
    Failure::new(
        "service_not_registered",
        format!("Unknown service {id:?}. Add it once in the DevHub dashboard."),
    )
}

impl Manager {
    pub fn open(dir: &Path) -> Result<Arc<Self>> {
        fs::create_dir_all(dir).map_err(Failure::internal)?;
        let path = dir.join("services.json");
        let mut warning = None;
        let services = match fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(s) => s,
                Err(e) => {
                    let stamp = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos();
                    let backup = dir.join(format!("services.json.unreadable-{stamp}"));
                    let action = match fs::rename(&path, &backup) {
                        Ok(()) => format!("Moved to {}.", backup.display()),
                        Err(err) => format!("Backup failed ({err}). Saving will replace the unreadable configuration."),
                    };
                    warning = Some(format!("Saved services could not be read ({e}). {action} Starting with an empty list."));
                    vec![]
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(Failure::internal(e)),
        };
        Ok(Arc::new(Self {
            data: Mutex::new(Data {
                services,
                ..Default::default()
            }),
            log_dir: dir.join("logs"),
            path,
            warning,
        }))
    }
    pub fn list(&self, folder: Option<&str>) -> Vec<Status> {
        let filter = folder.map(folder_key);
        let data = self.data.lock().unwrap();
        data.services
            .iter()
            .filter(|s| filter.as_ref().is_none_or(|f| *f == folder_key(&s.folder)))
            .map(|s| Status {
                service: s.clone(),
                runtime: data
                    .runs
                    .get(&s.id)
                    .map(|r| r.status.lock().unwrap().clone())
                    .unwrap_or_default(),
            })
            .collect()
    }
    fn persist(&self, data: &mut Data, services: Vec<Service>) -> Result<()> {
        let tmp = self.path.with_extension("tmp");
        fs::write(
            &tmp,
            serde_json::to_vec_pretty(&services).map_err(Failure::internal)?,
        )
        .map_err(Failure::internal)?;
        fs::rename(tmp, &self.path).map_err(Failure::internal)?;
        data.services = services;
        Ok(())
    }
    pub fn save(&self, service: Service) -> Result<()> {
        if service.id.is_empty()
            || service.id.len() > 120
            || service.name.trim().is_empty()
            || service.command.trim().is_empty()
            || !Path::new(&service.folder).is_absolute()
            || !Path::new(&service.folder).is_dir()
            || (service.policy() == Policy::Fixed && service.port.unwrap_or(0) == 0)
        {
            return Err(Failure::new("invalid_service","Enter a name, command, existing absolute folder and a valid fixed port when selected."));
        }
        let mut data = self.data.lock().unwrap();
        if data.removing.contains(&service.id) || data.closing {
            return Err(Failure::new("busy", "DevHub is stopping this service."));
        }
        if data.services.iter().any(|s| {
            s.id != service.id
                && folder_key(&s.folder) == folder_key(&service.folder)
                && s.name == service.name
        }) {
            return Err(Failure::new(
                "duplicate_service",
                "A service with that name already exists in this folder.",
            ));
        }
        let mut next = data.services.clone();
        if let Some(s) = next.iter_mut().find(|s| s.id == service.id) {
            *s = service;
        } else {
            next.push(service);
        }
        self.persist(&mut data, next)
    }
    fn begin(
        self: &Arc<Self>,
        mut data: MutexGuard<Data>,
        service: Service,
        needs_url: bool,
    ) -> Result<Arc<Run>> {
        if data.closing || data.removing.contains(&service.id) {
            return Err(Failure::new(
                "busy",
                "DevHub is shutting down or removing this service.",
            ));
        }
        if let Some(run) = data.runs.get(&service.id) {
            let s = run.status.lock().unwrap();
            if s.state == Phase::Stopping {
                return Err(Failure::new(
                    "stopping",
                    "The service is stopping. Retry shortly.",
                ));
            }
            if s.state.active() {
                if needs_url {
                    if run.launched.policy() == Policy::Process {
                        return Err(port_required());
                    }
                    if folder_key(&run.launched.folder) != folder_key(&service.folder)
                        || run.launched.command != service.command
                        || run.launched.policy() != service.policy()
                        || run.launched.port != service.port
                    {
                        return Err(Failure::new("configuration_changed",
                            "The service definition changed since this run started. Restart it in DevHub to use the saved configuration."));
                    }
                }
                return Ok(run.clone());
            }
        }
        if needs_url && service.policy() == Policy::Process {
            return Err(port_required());
        }
        let logs = run_logs::create(&self.log_dir, &service.id).map_err(Failure::internal)?;
        let run = Arc::new(Run {
            launched: service.clone(),
            status: Mutex::new(Runtime {
                state: Phase::Starting,
                ..Default::default()
            }),
            changed: Condvar::new(),
            logs,
        });
        data.runs.insert(service.id.clone(), run.clone());
        let worker = run.clone();
        let owner = self.clone();
        thread::spawn(move || {
            let outcome = owner.supervise(&service, &worker);
            if let Err(error) = &outcome {
                run_logs::append(&worker.logs, format!("[devhub] {error}"));
            }
            worker.update(|s| {
                let error = outcome.err();
                *s = Runtime {
                    state: if error.is_some() {
                        Phase::Failed
                    } else {
                        Phase::Stopped
                    },
                    error,
                    ..Default::default()
                };
            });
        });
        Ok(run)
    }
    pub fn start(self: &Arc<Self>, id: &str) -> Result<()> {
        let data = self.data.lock().unwrap();
        let s = data
            .services
            .iter()
            .find(|s| s.id == id)
            .cloned()
            .ok_or_else(|| unknown(id))?;
        self.begin(data, s, false)?;
        Ok(())
    }
    pub fn ensure(self: &Arc<Self>, folder: &str, name: &str) -> Result<Status> {
        if !Path::new(folder).is_absolute() {
            return Err(Failure::new(
                "invalid_arguments",
                "Use the absolute project folder.",
            ));
        }
        let data = self.data.lock().unwrap();
        let folder_path = folder_key(folder);
        let mut matches = data
            .services
            .iter()
            .filter(|s| folder_key(&s.folder) == folder_path && (s.name == name || s.id == name));
        let service = matches.next().cloned().ok_or_else(|| {
            Failure::new(
                "service_not_registered",
                format!("Add {name:?} for {folder:?} once in the DevHub dashboard."),
            )
        })?;
        if matches.next().is_some() {
            return Err(Failure::new(
                "ambiguous_service",
                "Multiple services match. Use the service ID from list_services.",
            ));
        }
        let run = self.begin(data, service.clone(), true)?;
        let runtime = run.wait_for_readiness();
        match runtime.state {
            Phase::Ready => Ok(Status { service, runtime }),
            Phase::Running => Err(port_required()),
            _ => Err(runtime.error.unwrap_or_else(|| {
                Failure::new("stopped", "The service was stopped during startup.")
            })),
        }
    }
    fn assign(&self, service: &Service, run: &Run, previous: &[u16]) -> Result<Option<u16>> {
        if service.policy() == Policy::Process {
            return Ok(None);
        }
        let data = self.data.lock().unwrap();
        let mut reserved = previous.to_vec();
        for (id, r) in &data.runs {
            if *id != service.id {
                let s = r.status.lock().unwrap();
                if s.state.active() {
                    reserved.extend(s.port);
                }
            }
        }
        let fixed = service.policy() == Policy::Fixed;
        let port = listeners::select_port(if fixed { service.port } else { None }, &reserved)
            .map_err(|e| {
                Failure::new(
                    if fixed {
                        "port_conflict"
                    } else {
                        "port_unavailable"
                    },
                    e,
                )
            })?;
        run.update(|s| s.port = Some(port));
        Ok(Some(port))
    }

    fn supervise(&self, service: &Service, run: &Run) -> Result<()> {
        let mut used = vec![];
        loop {
            if run.status.lock().unwrap().state == Phase::Stopping {
                return Ok(());
            }
            let follow = service.follows_server();
            let port = if follow {
                None
            } else {
                self.assign(service, run, &used)?
            };
            let mut child =
                spawn(service, port).map_err(|e| Failure::new("startup_failed", e.to_string()))?;
            let leader = child.id();
            if let Some(pipe) = child.stdout.take() {
                run_logs::capture(pipe, run.logs.clone(), "");
            }
            if let Some(pipe) = child.stderr.take() {
                run_logs::capture(pipe, run.logs.clone(), "[stderr] ");
            }
            run.update(|s| {
                s.pid = Some(leader);
                if port.is_none() && !follow && s.state != Phase::Stopping {
                    s.state = Phase::Running;
                }
            });
            let outcome = monitor(&mut child, port, service.policy(), follow, run);
            run.update(|s| {
                if s.state != Phase::Stopping {
                    s.state = Phase::Starting;
                    s.url = None;
                }
            });
            terminate(&mut child).map_err(Failure::internal)?;
            if run.status.lock().unwrap().state == Phase::Stopping {
                return Ok(());
            }
            if let Err(e) = &outcome {
                if service.policy() == Policy::Automatic
                    && e.code == "port_conflict"
                    && used.len() < 3
                {
                    run_logs::append(&run.logs, format!("[devhub] {e}. Trying another port."));
                    used.extend(port);
                    continue;
                }
            }
            return outcome;
        }
    }
    pub fn stop(&self, id: &str) -> Result<()> {
        let run = {
            let data = self.data.lock().unwrap();
            if !data.services.iter().any(|s| s.id == id) {
                return Err(unknown(id));
            }
            data.runs.get(id).inspect(|r| r.cancel()).cloned()
        };
        if let Some(r) = run {
            let s = r.wait(|s| !s.state.active());
            if let Some(error) = s.error.filter(|e| e.code == "devhub_error") {
                return Err(error);
            }
        }
        Ok(())
    }
    pub fn remove(&self, id: &str) -> Result<()> {
        if !self.data.lock().unwrap().removing.insert(id.into()) {
            return Err(Failure::new("busy", "Service removal in progress."));
        }
        let stopped = self.stop(id);
        let mut d = self.data.lock().unwrap();
        d.removing.remove(id);
        stopped?;
        let next = d.services.iter().filter(|s| s.id != id).cloned().collect();
        self.persist(&mut d, next)?;
        d.runs.remove(id);
        Ok(())
    }
    pub fn logs(&self, id: &str, count: usize) -> Result<Vec<String>> {
        let limit = count.clamp(1, 2000);
        let data = self.data.lock().unwrap();
        if !data.services.iter().any(|s| s.id == id) {
            return Err(unknown(id));
        }
        if let Some(r) = data.runs.get(id) {
            return Ok(run_logs::tail(&r.logs, limit));
        }
        drop(data);
        run_logs::latest(&self.log_dir, id, limit).map_err(Failure::internal)
    }
    pub fn shutdown(&self) {
        let runs: Vec<_> = {
            let mut d = self.data.lock().unwrap();
            d.closing = true;
            d.runs.values().inspect(|r| r.cancel()).cloned().collect()
        };
        for r in runs {
            r.wait(|s| !s.state.active());
        }
    }
}

fn port_required() -> Failure {
    Failure::new("port_policy_required","Choose a fixed or automatic port in DevHub and restart the service to enable verified URLs.")
}
fn spawn(s: &Service, port: Option<u16>) -> std::io::Result<Child> {
    #[cfg(unix)]
    let mut cmd = {
        use std::os::unix::process::CommandExt;
        let mut c = Command::new(std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into()));
        c.args(["-lc", &s.command]).process_group(0);
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("cmd.exe");
        c.args(["/D", "/S", "/C", &s.command]);
        c
    };
    if let Some(port) = port {
        cmd.env("PORT", port.to_string());
    }
    cmd.current_dir(&s.folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

/// How long a server may listen only on an unexpected port before DevHub acts on it.
/// Some servers open a debugger or helper port before their main one.
const STRAY_GRACE: Duration = Duration::from_secs(2);
/// How long a server that picks its own port gets to open all its ports before
/// DevHub takes the lowest one.
const FOLLOW_SETTLE: Duration = Duration::from_secs(1);

fn adopt(run: &Run, actual: u16, url: String, note: String) {
    run_logs::append(&run.logs, note);
    run.update(|s| {
        if s.state != Phase::Stopping {
            s.state = Phase::Ready;
            s.probe_number += 1;
            s.port = Some(actual);
            s.url = Some(url);
        }
    });
}

fn no_listener() -> Failure {
    Failure::new("startup_timeout", "No listener from this server after 30 seconds. Check that the startup command starts a server, and inspect get_logs.")
}

/// Watches one launch. `port` is the port DevHub assigned, if any. With `follow`,
/// DevHub assigned none and waits for the server to open its own.
fn monitor(
    child: &mut Child,
    port: Option<u16>,
    policy: Policy,
    follow: bool,
    run: &Run,
) -> Result<()> {
    let mut deadline = Instant::now() + Duration::from_secs(30);
    let mut was_ready = false;
    // Automatic follows the server to the port it chose; Fixed must use its port.
    let mut current = port;
    let mut stray_since: Option<Instant> = None;
    let mut next_scan = Instant::now();
    loop {
        {
            let mut state = run.status.lock().unwrap();
            if state.state == Phase::Stopping {
                return Ok(());
            }
            state.probe_requested = false;
        }
        let status = child.try_wait().map_err(Failure::internal)?;
        if let Some(port) = current {
            let leader = child.id();
            let probe = listeners::probe(port, leader).map_err(Failure::internal)?;
            let serving = matches!(probe, Probe::Owned(_)) && status.is_none();
            // Look for the server on other ports while its expected port is not serving.
            let mut moved = None;
            let foreign = matches!(probe, Probe::Foreign(_));
            if !serving && status.is_none() && (foreign || Instant::now() >= next_scan) {
                next_scan = Instant::now() + Duration::from_millis(500);
                moved = listeners::elsewhere(port, leader).map_err(Failure::internal)?;
                if moved.is_none() {
                    stray_since = None;
                }
            }
            if let Some((actual, url)) = moved {
                let since = *stray_since.get_or_insert_with(Instant::now);
                // A foreign listener on the expected port means the server has already moved.
                let settled = foreign || since.elapsed() >= STRAY_GRACE;
                if settled && policy == Policy::Automatic {
                    adopt(run, actual, url, format!("[devhub] The server is listening on port {actual}, not the suggested port {port}. Using port {actual}."));
                    current = Some(actual);
                    stray_since = None;
                    was_ready = true;
                    continue;
                }
                if settled {
                    return Err(Failure::new(
                        "wrong_port",
                        format!("The server is listening on port {actual}, not on its fixed port {port}. Make the startup command use $PORT or port {port}, e.g. add --port \"$PORT\" --strictPort for Vite."),
                    ));
                }
            }
            match probe {
                Probe::Foreign(owner) => {
                    return Err(Failure::new(
                        "port_conflict",
                        format!("Port {port} is occupied by {owner}"),
                    ))
                }
                Probe::Owned(url) if status.is_none() => {
                    was_ready = true;
                    stray_since = None;
                    run.update(|s| {
                        if s.state != Phase::Stopping {
                            s.state = Phase::Ready;
                            s.probe_number += 1;
                            s.url = Some(url);
                        }
                    });
                }
                _ => {
                    if was_ready {
                        deadline = Instant::now() + Duration::from_secs(30);
                        was_ready = false;
                    }
                    run.update(|s| {
                        if s.state != Phase::Stopping {
                            s.state = Phase::Starting;
                            s.url = None;
                        }
                    });
                    if Instant::now() >= deadline {
                        return Err(if policy == Policy::Automatic {
                            no_listener()
                        } else {
                            Failure::new("startup_timeout", format!("Nothing listening on fixed port {port} after 30 seconds. Check the command uses PORT or port {port}, and inspect get_logs."))
                        });
                    }
                }
            }
        } else if follow && status.is_none() {
            if Instant::now() >= next_scan {
                next_scan = Instant::now() + Duration::from_millis(250);
                match listeners::elsewhere(0, child.id()).map_err(Failure::internal)? {
                    Some((actual, url)) => {
                        let since = *stray_since.get_or_insert_with(Instant::now);
                        if since.elapsed() >= FOLLOW_SETTLE {
                            adopt(
                                run,
                                actual,
                                url,
                                format!("[devhub] The server chose port {actual}."),
                            );
                            current = Some(actual);
                            stray_since = None;
                            was_ready = true;
                            continue;
                        }
                    }
                    None => stray_since = None,
                }
            }
            if Instant::now() >= deadline {
                return Err(no_listener());
            }
        }
        if let Some(exit) = status {
            if port.is_none() && !follow && exit.success() {
                return Ok(());
            }
            return Err(Failure::new(
                "process_exited",
                format!("Server exited with {exit}. See get_logs for its output."),
            ));
        }
        let interval = if was_ready || (port.is_none() && !follow) {
            Duration::from_secs(1)
        } else {
            Duration::from_millis(100)
        };
        drop(
            run.changed
                .wait_timeout_while(run.status.lock().unwrap(), interval, |s| {
                    s.state != Phase::Stopping && !s.probe_requested
                })
                .unwrap(),
        );
    }
}
fn terminate(child: &mut Child) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let group = -(child.id() as i32);
        if unsafe { libc::kill(group, libc::SIGTERM) } != 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() != Some(libc::ESRCH) {
                return Err(e);
            }
        } else {
            for _ in 0..20 {
                child.try_wait()?;
                if unsafe { libc::kill(group, 0) } != 0 {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
            if unsafe { libc::kill(group, libc::SIGKILL) } != 0 {
                let e = std::io::Error::last_os_error();
                if e.raw_os_error() != Some(libc::ESRCH) {
                    return Err(e);
                }
            }
        }
    }
    #[cfg(windows)]
    if child.try_wait()?.is_none()
        && !Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .status()?
            .success()
    {
        return Err(std::io::Error::other("taskkill failed"));
    }
    child.wait()?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn serve(port: u16) -> String {
        format!("exec python3 -m http.server {port} --bind 127.0.0.1")
    }

    /// A manager in a private config folder with one service.
    fn fixture(
        name: &str,
        policy: Policy,
        fixed: Option<u16>,
        command: String,
    ) -> (Arc<Manager>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("devhub-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let manager = Manager::open(&dir).unwrap();
        manager
            .save(Service {
                id: name.into(),
                name: name.into(),
                folder: dir.to_string_lossy().into(),
                command,
                port: fixed,
                group: "Test".into(),
                port_policy: Some(policy),
            })
            .unwrap();
        (manager, dir)
    }

    fn finish(manager: &Manager, dir: &Path, id: &str) -> String {
        let logs = manager.logs(id, 50).unwrap().join("\n");
        manager.shutdown();
        fs::remove_dir_all(dir).unwrap();
        logs
    }

    #[test]
    fn automatic_without_port_variable_follows_the_server() {
        let chosen = free_port();
        let command = format!("printenv PORT || echo no-port-set; {}", serve(chosen));
        let (manager, dir) = fixture("follow", Policy::Automatic, None, command);
        let status = manager.ensure(&dir.to_string_lossy(), "follow").unwrap();
        let logs = finish(&manager, &dir, "follow");
        assert_eq!(status.runtime.port, Some(chosen));
        assert_eq!(
            status.runtime.url,
            Some(format!("http://127.0.0.1:{chosen}"))
        );
        assert!(logs.contains("no-port-set"), "PORT was set: {logs}");
        assert!(logs.contains(&format!("chose port {chosen}")), "{logs}");
    }

    #[test]
    fn automatic_adopts_a_server_that_ignores_its_suggested_port() {
        let chosen = free_port();
        let command = format!("echo \"suggested $PORT\"; {}", serve(chosen));
        let (manager, dir) = fixture("ignores", Policy::Automatic, None, command);
        let status = manager.ensure(&dir.to_string_lossy(), "ignores").unwrap();
        let logs = finish(&manager, &dir, "ignores");
        assert_eq!(status.runtime.port, Some(chosen));
        assert!(logs.contains("not the suggested port"), "{logs}");
    }

    #[test]
    fn fixed_port_reports_a_server_on_another_port() {
        let (fixed, actual) = (free_port(), free_port());
        let (manager, dir) = fixture("fixed-moves", Policy::Fixed, Some(fixed), serve(actual));
        let started = Instant::now();
        let error = manager
            .ensure(&dir.to_string_lossy(), "fixed-moves")
            .err()
            .unwrap();
        finish(&manager, &dir, "fixed-moves");
        assert_eq!(error.code, "wrong_port");
        assert!(
            error.message.contains(&actual.to_string())
                && error.message.contains(&fixed.to_string())
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn port_variable_detection() {
        for yes in [
            "vite --port $PORT",
            "x --port \"$PORT\"",
            "x -p ${PORT}",
            "x -p ${PORT:-3000}",
            "x -p $PORT/",
        ] {
            assert!(uses_port(yes), "{yes}");
        }
        for no in [
            "npm run dev",
            "printenv PORT",
            "echo $PORTAL",
            "echo $PORT_NUMBER",
        ] {
            assert!(!uses_port(no), "{no}");
        }
    }
}
