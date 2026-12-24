//! A game's saves. The player's process can only read them: what a game saves it sends, and it is written here, in the
//! window's process, under a name and up to a size that this side decides.

use std::collections::HashMap;
use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use crate::common::{data_folder, log, read_file, write_file};

/// Of one save, of all of a game's together, and how many
pub const MOST: u64 = 16 << 20;
const MOST_TOGETHER: u64 = 64 << 20;
const MOST_FILES: usize = 1000;
const ENDING: &str = ".sol";

/// Where a game's are, within the data folder
pub fn relative(id: &str) -> PathBuf {
    Path::new("saves").join(id)
}

/// A file's name for any name a game gives. Letters and numbers stay, all else is written as %XX, so that nothing leads
/// to another folder and two names never become one.
pub fn file_name(name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    let mut out = String::new();
    for byte in name.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' => out.push(byte as char),
            b'.' if !out.is_empty() => out.push('.'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    (out.len() <= 200).then(|| out + ENDING)
}

fn name_of(file: &str) -> Option<String> {
    let mut rest = file.strip_suffix(ENDING)?.bytes();
    let mut out = Vec::new();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let digits = [rest.next()?, rest.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?);
        } else {
            out.push(byte);
        }
    }
    String::from_utf8(out).ok()
}

/// All of a game's, by the names it gave them. For the player's process, which looks once as it starts.
pub fn read_all(folder: &Path) -> HashMap<String, Vec<u8>> {
    let mut all = HashMap::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten().take(MOST_FILES * 2) {
        if let Some(name) = entry.file_name().to_str().and_then(name_of) {
            match read_file(&entry.path(), MOST) {
                Ok(data) => drop(all.insert(name, data)),
                Err(error) => log(format!("error a save can't be read: {error}")),
            }
        }
    }
    all
}

pub struct Saves {
    folder: PathBuf,
    _lock: File,
    /// The save that is coming in: its file, whole size, and what is here
    coming: Option<(PathBuf, usize, Vec<u8>)>,
    pub failed: bool,
}

pub enum Opened {
    Saves(Saves),
    InUse,
    CantWrite(std::io::Error),
}

impl Saves {
    pub fn open(id: &str) -> Opened {
        let open = || {
            let folder = data_folder().join(relative(id));
            fs::create_dir_all(&folder)?;
            // One that a crash left half written
            for entry in fs::read_dir(&folder)?.flatten() {
                if entry.path().extension().is_some_and(|e| e == "new") {
                    let _ = fs::remove_file(entry.path());
                }
            }
            let lock = File::options().write(true).create(true).truncate(false).open(folder.join(".lock"))?;
            Ok((folder, lock))
        };
        match open() {
            Err(error) => Opened::CantWrite(error),
            Ok((_, lock)) if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } < 0 => Opened::InUse,
            Ok((folder, lock)) => Opened::Saves(Saves { folder, _lock: lock, coming: None, failed: false }),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn begin(&mut self, name: &str, size: u32) {
        self.coming = None;
        let Some(file) = file_name(name).map(|f| self.folder.join(f)) else {
            return log("warning a save without a usable name is left out");
        };
        let (mut together, mut files) = (0, 0);
        for entry in fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            if entry.path() != file {
                files += 1;
                together += entry.metadata().map_or(0, |m| m.len());
            }
        }
        if size as u64 > MOST || together + size as u64 > MOST_TOGETHER || files >= MOST_FILES {
            return log(format!("warning a save of {size} bytes is more than there is room for: this game has {files} with {together}"));
        }
        self.coming = Some((file, size as usize, Vec::new()));
        self.finish();
    }

    pub fn more(&mut self, bytes: &[u8]) {
        let Some((_, size, data)) = &mut self.coming else { return };
        if data.len() + bytes.len() > *size {
            self.coming = None;
            return log("warning a save with more bytes than it said is left out");
        }
        data.extend(bytes);
        self.finish();
    }

    fn finish(&mut self) {
        if let Some((file, _, data)) = self.coming.take_if(|(_, size, data)| data.len() == *size) {
            if read_file(&file, MOST).is_ok_and(|old| old == data) {
                return;
            }
            match write_file(&file, &data) {
                Ok(()) => self.failed = false,
                Err(error) => {
                    self.failed = true;
                    log(format!("error a save can't be written: {error}"));
                }
            }
        }
    }

    pub fn remove(&mut self, name: &str) {
        if let Some(file) = file_name(name) {
            let _ = fs::remove_file(self.folder.join(file));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_in_the_folder() {
        for name in ["../../x", "/etc/passwd", "..", ".", "a/../b", "a\0b", ".lock", "ā é", "a%2Fb", "x.new"] {
            let file = file_name(name).unwrap();
            assert!(!file.contains('/') && !file.starts_with('.') && file.ends_with(ENDING), "{file}");
            assert_eq!(name_of(&file).unwrap(), name);
        }
        assert_eq!(file_name(""), None);
        assert_eq!(file_name(&"x".repeat(300)), None);
        assert_eq!(name_of("%4.sol"), None);
        assert_eq!(name_of("%zz.sol"), None);
        assert_eq!(name_of("%é.sol"), None);
    }
}
