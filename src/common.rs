//! Errors, the log, and the files that are this program's own.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// What went wrong: a code that never changes, for a launcher, and a text in English.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub code: &'static str,
    pub message: String,
}

pub fn problem(code: &'static str, message: impl Into<String>) -> Problem {
    Problem { code, message: message.into() }
}

static LOG: Mutex<Option<File>> = Mutex::new(None);
static LOGGED: AtomicU64 = AtomicU64::new(0);

/// Whether so much more goes into the log: a game can make some of its lines, and mustn't fill the disk with them
fn room(logged: &AtomicU64, size: usize) -> bool {
    const MOST: u64 = 32 << 20;
    logged.fetch_add(size as u64, Relaxed) + size as u64 <= MOST
}

pub fn log(line: impl AsRef<str>) {
    let line = format!("{}\n", line.as_ref());
    match LOG.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        Some(_) if !room(&LOGGED, line.len()) => {}
        Some(file) => drop(file.write_all(line.as_bytes())),
        None => eprint!("{line}"),
    }
}

/// Lines go to log.txt in the data folder from now on, not to stderr. The last run's is kept as log.old.txt.
pub fn start_log() {
    let path = data_folder().join("log.txt");
    let _ = fs::rename(&path, data_folder().join("log.old.txt"));
    if let Ok(file) = File::options().append(true).create(true).open(&path) {
        *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
    }
}

/// Tells of a problem: in English on stderr, and as JSON on stdout. The exit status is 1.
pub fn fail(problem: &Problem) -> i32 {
    // (once: the thread that ends the program by force can come after the main one, which hangs as it exits)
    static TOLD: AtomicBool = AtomicBool::new(false);
    if TOLD.swap(true, Relaxed) {
        return 1;
    }
    eprintln!("ruffle-pogue: {}", problem.message);
    if LOG.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        log(format!("error {}: {}", problem.code, problem.message));
    }
    print(&serde_json::json!({"error": {"code": problem.code, "message": problem.message}}));
    1
}

pub fn print(json: &serde_json::Value) {
    let _ = writeln!(std::io::stdout(), "{}", serde_json::to_string_pretty(json).unwrap_or_default());
}

/// RUFFLE_POGUE_DATA, or pogue/runnerdata/ruffle-pogue in the desktop's folder for data
pub fn data_folder() -> PathBuf {
    let named = |name| std::env::var_os(name).map(PathBuf::from).filter(|p| !p.as_os_str().is_empty());
    if let Some(folder) = named("RUFFLE_POGUE_DATA") {
        return std::path::absolute(&folder).unwrap_or(folder);
    }
    match named("XDG_DATA_HOME") {
        Some(data) if data.is_absolute() => data.join("pogue/runnerdata/ruffle-pogue"),
        _ => named("HOME").unwrap_or_else(|| "/".into()).join(".local/share/pogue/runnerdata/ruffle-pogue"),
    }
}

/// The whole file or nothing: it is written beside the old one, and takes its place when it is on the disk.
pub fn write_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut draft = path.as_os_str().to_owned();
    draft.push(".new");
    let draft = PathBuf::from(draft);
    let write = || {
        let _ = fs::remove_file(&draft);
        let mut file = File::options().write(true).create_new(true).mode(0o644).open(&draft)?;
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&draft, path)?;
        if let Some(folder) = path.parent().and_then(|p| File::open(p).ok()) {
            let _ = folder.sync_all();
        }
        Ok(())
    };
    let result = write();
    if result.is_err() {
        let _ = fs::remove_file(&draft);
    }
    result
}

/// A plain file's contents, if it has at most this many bytes
pub fn read_file(path: &Path, most: u64) -> std::io::Result<Vec<u8>> {
    // (a pipe would never open)
    let mut file = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(path)?;
    let about = file.metadata()?;
    if !about.is_file() {
        return Err(std::io::Error::other("it isn't a plain file"));
    }
    if about.len() > most {
        return Err(std::io::Error::other("it is too large"));
    }
    let mut all = Vec::with_capacity(about.len() as usize);
    Read::by_ref(&mut file).take(most).read_to_end(&mut all)?;
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_has_an_end() {
        let logged = AtomicU64::new(0);
        assert_eq!((0..100).filter(|_| room(&logged, 1 << 20)).count(), 32);
    }
}
