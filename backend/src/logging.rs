//! JSON-lines logging to stdout and, when the folder is writable, a rotating file.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde_json::{Map, Value};

const MAX_BYTES: u64 = 5_000_000;
const BACKUPS: u32 = 5;

struct LogFile {
    path: PathBuf,
    file: File,
    size: u64,
}

impl LogFile {
    fn open(path: PathBuf) -> std::io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata()?.len();
        Ok(Self { path, file, size })
    }

    fn write(&mut self, line: &str) {
        if self.size + line.len() as u64 + 1 > MAX_BYTES {
            self.rotate();
        }
        if writeln!(self.file, "{line}").is_ok() {
            self.size += line.len() as u64 + 1;
        }
    }

    fn rotate(&mut self) {
        let numbered = |n: u32| PathBuf::from(format!("{}.{n}", self.path.display()));
        for n in (1..BACKUPS).rev() {
            let _ = fs::rename(numbered(n), numbered(n + 1));
        }
        let _ = fs::rename(&self.path, numbered(1));
        if let Ok(fresh) = Self::open(self.path.clone()) {
            *self = fresh;
        }
    }
}

static FILE: OnceLock<Mutex<LogFile>> = OnceLock::new();

pub fn init(log_dir: &str) {
    let dir = PathBuf::from(log_dir);
    match fs::create_dir_all(&dir).and_then(|()| LogFile::open(dir.join("college-planner.log"))) {
        Ok(file) => {
            let _ = FILE.set(Mutex::new(file));
        }
        Err(_) => log(
            "WARNING",
            "root",
            "file logging unavailable",
            &[("path", log_dir.into())],
        ),
    }
}

pub fn log(level: &str, logger: &str, message: &str, extra: &[(&str, Value)]) {
    let mut payload = Map::new();
    payload.insert("level".into(), level.into());
    payload.insert("logger".into(), logger.into());
    payload.insert("message".into(), message.into());
    for (key, value) in extra {
        payload.insert((*key).into(), value.clone());
    }
    let line = Value::Object(payload).to_string();
    let _ = writeln!(std::io::stdout(), "{line}");
    if let Some(Ok(mut file)) = FILE.get().map(Mutex::lock) {
        file.write(&line);
    }
}
