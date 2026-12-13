use std::{
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream},
    process::Command,
    time::Duration,
};

pub struct Listener {
    pub pid: u32,
    pub command: String,
    pub address: String,
    pub port: u16,
    pub group: Option<u32>,
}

#[cfg(target_os = "macos")]
pub fn listeners(port: u16) -> io::Result<Vec<Listener>> {
    lsof(&[&format!("-iTCP:{port}")])
}

/// Every TCP port that the process group led by `leader` listens on.
#[cfg(target_os = "macos")]
fn group_listeners(leader: u32) -> io::Result<Vec<Listener>> {
    lsof(&["-g", &leader.to_string(), "-iTCP"])
}

#[cfg(target_os = "macos")]
fn lsof(filter: &[&str]) -> io::Result<Vec<Listener>> {
    let out = Command::new("/usr/sbin/lsof")
        .args(["-nP", "-a"])
        .args(filter)
        .args(["-sTCP:LISTEN", "-Fpcgnt"])
        .output()?;
    if !out.status.success() && !(out.status.code() == Some(1) && out.stderr.is_empty()) {
        return Err(io::Error::other(String::from_utf8_lossy(&out.stderr)));
    }
    let mut result = Vec::new();
    let (mut pid, mut group, mut command, mut ipv6) = (0, None, "", false);
    let fields = String::from_utf8_lossy(&out.stdout);
    for line in fields.lines() {
        if let Some(value) = line.strip_prefix('p') {
            pid = value.parse().unwrap_or(0);
            group = None;
            command = "";
        } else if let Some(value) = line.strip_prefix('c') {
            command = value;
        } else if let Some(value) = line.strip_prefix('g') {
            group = value.parse().ok();
        } else if let Some(value) = line.strip_prefix('t') {
            ipv6 = value == "IPv6";
        } else if let Some(value) = line.strip_prefix('n') {
            let Some((host, port)) = value.rsplit_once(':') else {
                continue;
            };
            let host = if host == "*" && ipv6 { "[::]" } else { host };
            result.push(Listener {
                pid,
                group,
                command: command.into(),
                address: host.into(),
                port: port.parse().unwrap_or(0),
            });
        }
    }
    Ok(result)
}

#[cfg(target_os = "linux")]
pub fn listeners(port: u16) -> io::Result<Vec<Listener>> {
    ss(&[&format!("sport = :{port}")])
}

#[cfg(target_os = "linux")]
fn group_listeners(leader: u32) -> io::Result<Vec<Listener>> {
    Ok(ss(&[])?
        .into_iter()
        .filter(|l| l.group == Some(leader))
        .collect())
}

#[cfg(target_os = "linux")]
fn ss(filter: &[&str]) -> io::Result<Vec<Listener>> {
    let out = Command::new("ss")
        .args(["-H", "-ltnp"])
        .args(filter)
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let (addr, port) = line.split_whitespace().nth(3)?.rsplit_once(':')?;
            let pid = line
                .split("pid=")
                .nth(1)
                .and_then(|v| v.split(',').next()?.parse().ok())
                .unwrap_or(0);
            let group = if pid > 0 {
                u32::try_from(unsafe { libc::getpgid(pid as i32) }).ok()
            } else {
                None
            };
            Some(Listener {
                pid,
                group,
                command: line.split('"').nth(1).unwrap_or("unknown process").into(),
                address: addr.into(),
                port: port.parse().ok()?,
            })
        })
        .collect())
}

#[cfg(windows)]
pub fn listeners(port: u16) -> io::Result<Vec<Listener>> {
    let output = Command::new("netstat")
        .args(["-ano", "-p", "tcp"])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&output.stderr)));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() != 5 || fields[3] != "LISTENING" {
                return None;
            }
            let (host, value) = fields[1].rsplit_once(':')?;
            if value.parse::<u16>().ok()? != port {
                return None;
            }
            let port: u16 = value.parse().ok()?;
            Some(Listener {
                pid: fields[4].parse().ok()?,
                group: None,
                command: "process".into(),
                address: host.into(),
                port,
            })
        })
        .collect())
}

/// Windows has no cheap process-group lookup, so a server is only seen on its assigned port.
#[cfg(windows)]
fn group_listeners(_leader: u32) -> io::Result<Vec<Listener>> {
    Ok(vec![])
}

impl Listener {
    fn owned(&self, leader: u32) -> bool {
        #[cfg(unix)]
        {
            self.group == Some(leader)
        }
        #[cfg(windows)]
        {
            if self.pid == leader {
                return true;
            }
            let script = format!("$n={}; while ($n -gt 0) {{ if ($n -eq {}) {{ exit 0 }}; $p=Get-CimInstance Win32_Process -Filter \"ProcessId=$n\"; if (!$p) {{break}}; $n=$p.ParentProcessId }}; exit 1", self.pid, leader);
            Command::new("powershell.exe")
                .args(["-NoProfile", "-Command", &script])
                .status()
                .is_ok_and(|s| s.success())
        }
    }

    pub fn describe(&self) -> String {
        format!("{} (PID {})", self.command, self.pid)
    }
}

pub enum Probe {
    Pending,
    Owned(String),
    Foreign(String),
}

/// The loopback URL of a listener that accepts connections, if any.
fn reachable(entry: &Listener) -> Option<String> {
    let addr: SocketAddr = match entry.address.as_str() {
        "*" | "0.0.0.0" | "127.0.0.1" => (Ipv4Addr::LOCALHOST, entry.port).into(),
        "[::]" | "[::1]" => (Ipv6Addr::LOCALHOST, entry.port).into(),
        _ => return None,
    };
    TcpStream::connect_timeout(&addr, Duration::from_millis(100))
        .ok()
        .map(|_| format!("http://{addr}"))
}

pub fn probe(port: u16, leader: u32) -> io::Result<Probe> {
    let entries = listeners(port)?;
    if let Some(other) = entries.iter().find(|l| !l.owned(leader)) {
        return Ok(Probe::Foreign(other.describe()));
    }
    Ok(entries
        .iter()
        .find_map(reachable)
        .map_or(Probe::Pending, Probe::Owned))
}

/// A port other than `port` on which this server accepts connections, with its URL.
/// The lowest port wins, so a web server beats a debugger such as Node's 9229.
pub fn elsewhere(port: u16, leader: u32) -> io::Result<Option<(u16, String)>> {
    let mut entries: Vec<_> = group_listeners(leader)?
        .into_iter()
        .filter(|l| l.port != port && l.port != 0)
        .collect();
    entries.sort_by_key(|l| l.port);
    Ok(entries
        .iter()
        .find_map(|l| reachable(l).map(|url| (l.port, url))))
}

pub fn select_port(preferred: Option<u16>, reserved: &[u16]) -> Result<u16, String> {
    if let Some(port) = preferred {
        if reserved.contains(&port) {
            return Err(format!("Port {port} is assigned to another DevHub service"));
        }
        if let Some(other) = listeners(port).map_err(|e| e.to_string())?.first() {
            return Err(format!("Port {port} is occupied by {}", other.describe()));
        }
    }
    for _ in 0..32 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, preferred.unwrap_or(0)))
            .map_err(|e| format!("Could not allocate port {preferred:?}: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        if !reserved.contains(&port) {
            return Ok(port);
        }
    }
    Err("Could not allocate a free development port".into())
}
