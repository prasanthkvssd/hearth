use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

const LINE_BYTES: usize = 8192;
const TAIL_LINES: usize = 2000;
const RUNS: usize = 5;

pub struct RunLogs {
    file: File,
    tail: VecDeque<String>,
}
pub type Logs = Arc<Mutex<RunLogs>>;

fn directory(root: &Path, id: &str) -> PathBuf {
    if !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return root.join(id);
    }
    // Encode legacy IDs containing path separators or other special characters.
    let encoded: String = id.bytes().map(|b| format!("{b:02x}")).collect();
    root.join(format!("~{encoded}"))
}

fn files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "log") {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

pub fn create(root: &Path, id: &str) -> io::Result<Logs> {
    let dir = directory(root, id);
    fs::create_dir_all(&dir)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(dir.join(format!("{stamp:032}.log")))?;
    let paths = files(&dir)?;
    for old in paths.iter().take(paths.len().saturating_sub(RUNS)) {
        fs::remove_file(old)?;
    }
    Ok(Arc::new(Mutex::new(RunLogs {
        file,
        tail: VecDeque::new(),
    })))
}

pub fn append(logs: &Logs, line: String) {
    let mut log = logs.lock().unwrap();
    if let Err(error) = writeln!(log.file, "{line}") {
        eprintln!("Could not write Hearth log: {error}");
    }
    if log.tail.len() == TAIL_LINES {
        log.tail.pop_front();
    }
    log.tail.push_back(line);
}

pub fn capture(stream: impl Read + Send + 'static, logs: Logs, prefix: &'static str) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut line = Vec::new();
        loop {
            line.clear();
            match (&mut reader)
                .take(LINE_BYTES as u64)
                .read_until(b'\n', &mut line)
            {
                Ok(0) | Err(_) => break,
                Ok(_) => append(
                    &logs,
                    format!(
                        "{prefix}{}",
                        String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n'])
                    ),
                ),
            }
        }
    });
}

pub fn tail(logs: &Logs, limit: usize) -> Vec<String> {
    let log = logs.lock().unwrap();
    log.tail
        .iter()
        .skip(log.tail.len().saturating_sub(limit))
        .cloned()
        .collect()
}

pub fn latest(root: &Path, id: &str, limit: usize) -> io::Result<Vec<String>> {
    let dir = directory(root, id);
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let Some(path) = files(&dir)?.pop() else {
        return Ok(Vec::new());
    };
    let mut file = File::open(path)?;
    let offset = file
        .metadata()?
        .len()
        .saturating_sub((limit * (3 * LINE_BYTES + 16)) as u64);
    file.seek(SeekFrom::Start(offset))?;
    let mut reader = BufReader::new(file);
    if offset > 0 {
        reader.skip_until(b'\n')?;
    }
    let mut lines = VecDeque::new();
    for line in reader.lines() {
        if lines.len() == limit {
            lines.pop_front();
        }
        lines.push_back(line?);
    }
    Ok(lines.into())
}
