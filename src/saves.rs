//! A game's saves. The player's process can only read them: what a game saves it sends, and it is written here, in the
//! window's process, under a name and up to a size that this side decides.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::common::{data_folder, log, read_file, write_file};
use crate::wire::FromPlayer;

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

/// A file to write, or to remove
#[derive(Clone)]
struct Job {
    file: PathBuf,
    data: Option<Arc<Vec<u8>>>,
    number: u64,
    /// It went wrong, now or before: it is tried again after the next that goes well, and at the end
    failed: bool,
    tried: bool,
}

/// At most one for each file, in the order they came in. One stays until it is done
#[derive(Default)]
struct Jobs {
    all: Vec<Job>,
    last: u64,
    over: bool,
}

impl Jobs {
    fn left(&self) -> usize {
        self.all.iter().filter(|j| !j.failed).count()
    }
}

/// How many are still to be tried, and how many have been; and whether a save went wrong
static LEFT: AtomicUsize = AtomicUsize::new(0);
static TRIED: AtomicUsize = AtomicUsize::new(0);
static WRONG: AtomicBool = AtomicBool::new(false);

/// For who ends the program by force: whether all saves are written. A slow disk gets ten seconds for each, and half a minute in all
pub fn wait_while_written() -> bool {
    let (mut before, mut since) = (TRIED.load(SeqCst), 0);
    for _ in 0..300 {
        if LEFT.load(SeqCst) == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        let tried = TRIED.load(SeqCst);
        since = if tried == before { since + 1 } else { 0 };
        before = tried;
        if since == 100 {
            break;
        }
    }
    LEFT.load(SeqCst) == 0 && !WRONG.load(SeqCst)
}

/// What a thread of its own does, as a disk can take long
struct Writer {
    jobs: Mutex<Jobs>,
    changed: Condvar,
    folder: PathBuf,
}

impl Writer {
    fn jobs(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tell(&self, jobs: &Jobs) {
        LEFT.store(jobs.left(), SeqCst);
        WRONG.store(jobs.all.iter().any(|j| j.failed && j.file.starts_with(&self.folder)), SeqCst);
        self.changed.notify_all();
    }

    fn add(&self, file: PathBuf, data: Option<Arc<Vec<u8>>>) {
        let mut jobs = self.jobs();
        jobs.last += 1;
        let number = jobs.last;
        jobs.all.retain(|j| j.file != file);
        jobs.all.push(Job { file, data, number, failed: false, tried: false });
        self.tell(&jobs);
    }

    fn work(&self) {
        let mut jobs = self.jobs();
        loop {
            let Some(job) = jobs.all.iter().find(|j| !j.failed).cloned() else {
                if jobs.over {
                    return;
                }
                jobs = self.changed.wait(jobs).unwrap_or_else(|e| e.into_inner());
                continue;
            };
            drop(jobs);
            let done = self.carry_out(&job);
            jobs = self.jobs();
            // (meanwhile there can be another for the same file)
            let at = jobs.all.iter().position(|j| j.number == job.number);
            if done {
                at.map(|at| jobs.all.remove(at));
                jobs.all.iter_mut().for_each(|j| j.failed = false);
            } else if let Some(at) = at {
                (jobs.all[at].failed, jobs.all[at].tried) = (true, true);
            }
            TRIED.fetch_add(1, SeqCst);
            self.tell(&jobs);
        }
    }

    fn carry_out(&self, job: &Job) -> bool {
        let Some(data) = &job.data else {
            let _ = fs::remove_file(&job.file);
            return true;
        };
        if read_file(&job.file, MOST).is_ok_and(|old| old == **data) {
            return true;
        }
        let folder = if job.tried { fs::create_dir_all(&self.folder) } else { Ok(()) };
        let written = folder.and_then(|()| write_file(&job.file, data));
        if job.file.starts_with(&self.folder) {
            match &written {
                Ok(()) if job.tried => log("a save that couldn't be written before is written"),
                Err(error) if !job.tried => log(format!("error a save can't be written: {error}")),
                _ => {}
            }
        }
        written.is_ok()
    }

    /// Waits until each has been tried. Whether all saves are written
    fn settled(&self) -> bool {
        let jobs = self.changed.wait_while(self.jobs(), |jobs| jobs.left() > 0).unwrap_or_else(|e| e.into_inner());
        !jobs.all.iter().any(|j| j.file.starts_with(&self.folder))
    }
}

pub struct Saves {
    folder: PathBuf,
    _lock: File,
    /// The save that is coming in: its file, whole size, and what is here
    coming: Option<(PathBuf, usize, Vec<u8>)>,
    writer: Arc<Writer>,
    thread: Option<JoinHandle<()>>,
}

pub enum Opened {
    Saves(Saves),
    InUse,
    CantWrite(std::io::Error),
}

impl Saves {
    pub fn open(id: &str) -> Opened {
        Self::open_in(data_folder().join(relative(id)))
    }

    fn open_in(folder: PathBuf) -> Opened {
        let open = || {
            fs::create_dir_all(&folder)?;
            let lock = File::options().write(true).create(true).truncate(false).open(folder.join(".lock"))?;
            if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } < 0 {
                return Ok(None);
            }
            // One that a crash left half written. (Before the lock is held it could be one that another copy is writing)
            for entry in fs::read_dir(&folder)?.flatten() {
                if entry.path().extension().is_some_and(|e| e == "new") {
                    let _ = fs::remove_file(entry.path());
                }
            }
            let writer = Arc::new(Writer { jobs: Mutex::default(), changed: Condvar::new(), folder: folder.clone() });
            let work = writer.clone();
            let thread = std::thread::Builder::new().name("saves".into()).spawn(move || work.work())?;
            Ok(Some((lock, writer, thread)))
        };
        match open() {
            Err(error) => Opened::CantWrite(error),
            Ok(None) => Opened::InUse,
            Ok(Some((lock, writer, thread))) => Opened::Saves(Saves { folder, _lock: lock, coming: None, writer, thread: Some(thread) }),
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
        // Those that wait to be written count as they will be, and not as they are
        let jobs = self.writer.jobs();
        let waiting = jobs.all.iter().filter(|j| j.file != file && j.file.starts_with(&self.folder)).filter_map(|j| j.data.as_ref());
        let (mut together, mut files) = waiting.fold((0, 0), |(size, count), data| (size + data.len() as u64, count + 1));
        let known: HashSet<&Path> = jobs.all.iter().map(|j| &*j.file).collect();
        for entry in fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let draft = path.extension().is_some_and(|e| e == "new");
            if path != file && !draft && !known.contains(&*path) {
                files += 1;
                together += entry.metadata().map_or(0, |m| m.len());
            }
        }
        drop(known);
        drop(jobs);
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
            self.writer.add(file, Some(Arc::new(data)));
        }
    }

    /// What the player says of its saves
    pub fn take(&mut self, message: FromPlayer) {
        match message {
            FromPlayer::Save { name, size } => self.begin(&name, size),
            FromPlayer::SaveMore(bytes) => self.more(&bytes),
            FromPlayer::SaveGone(name) => self.remove(&name),
            _ => {}
        }
    }

    /// Writes a file of the program's own, of which nothing is said if it can't be
    pub fn keep(&self, file: PathBuf, data: Vec<u8>) {
        self.writer.add(file, Some(Arc::new(data)));
    }

    /// At the end: whether all is written. What can't be is tried for up to a second
    pub fn close(&mut self) -> bool {
        for wait in [0, 100, 200, 300, 400] {
            if self.writer.settled() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(wait));
            let mut jobs = self.writer.jobs();
            jobs.all.iter_mut().for_each(|j| j.failed = false);
            self.writer.tell(&jobs);
        }
        self.writer.settled()
    }

    pub fn remove(&mut self, name: &str) {
        if let Some(file) = file_name(name).map(|f| self.folder.join(f)) {
            // (what isn't there would only make the list longer, which has an end also when the disk stands still)
            let jobs = self.writer.jobs();
            let known = jobs.all.iter().any(|j| j.file == file);
            let room = jobs.all.len() < MOST_FILES * 2;
            drop(jobs);
            if known || room && file.exists() {
                self.writer.add(file, None);
            }
        }
    }
}

impl Drop for Saves {
    fn drop(&mut self) {
        self.writer.jobs().over = true;
        self.writer.changed.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("saves-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    fn opened(folder: &Path) -> Saves {
        match Saves::open_in(folder.to_owned()) {
            Opened::Saves(saves) => saves,
            _ => panic!("not opened"),
        }
    }

    fn save(saves: &mut Saves, name: &str, data: &[u8]) {
        saves.begin(name, data.len() as u32);
        saves.more(data);
    }

    #[test]
    fn a_second_copy_leaves_a_half_written_save_alone() {
        let folder = folder("second");
        let first = opened(&folder);
        let half = folder.join("x.sol.new");
        fs::write(&half, "half").unwrap();
        assert!(matches!(Saves::open_in(folder.clone()), Opened::InUse));
        assert!(half.exists());
        drop(first);
        let _next = opened(&folder);
        assert!(!half.exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_save_that_cannot_be_written_is_tried_again() {
        let folder = folder("again");
        let mut saves = opened(&folder);
        // (something in the way that also root can't write over)
        let block = |name: &str| fs::create_dir_all(folder.join(name).join("in-the-way")).unwrap();
        let free = |name: &str| fs::remove_dir_all(folder.join(name)).unwrap();
        let read = |name: &str| fs::read(folder.join(name)).ok();

        block("a.sol.new");
        save(&mut saves, "a", b"old");
        assert!(!saves.writer.settled());
        save(&mut saves, "a", b"new");
        // another that is written doesn't make it forgotten
        save(&mut saves, "b", b"b");
        assert!(!saves.writer.settled());
        assert_eq!((read("a.sol"), read("b.sol")), (None, Some(b"b".to_vec())));
        assert!(!saves.close());
        free("a.sol.new");
        assert!(saves.close());
        assert_eq!(read("a.sol"), Some(b"new".to_vec()));

        // with the next that is written, unless the game has removed it
        for name in ["c.sol.new", "d.sol.new"] {
            block(name);
        }
        save(&mut saves, "c", b"c");
        save(&mut saves, "d", b"d");
        assert!(!saves.writer.settled());
        saves.remove("d");
        for name in ["c.sol.new", "d.sol.new"] {
            free(name);
        }
        save(&mut saves, "b", b"b2");
        assert!(saves.writer.settled());
        assert_eq!((read("c.sol"), read("d.sol")), (Some(b"c".to_vec()), None));
        assert!(saves.close());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_last_of_a_save_is_what_stays() {
        let folder = folder("last");
        let mut saves = opened(&folder);
        for i in 0..200u32 {
            save(&mut saves, "a", &i.to_le_bytes());
            save(&mut saves, "b", &i.to_le_bytes());
            if i % 7 == 0 {
                saves.remove("b");
            }
        }
        // more than there may be together isn't taken, whether or not the others are on the disk yet
        for name in ["c", "d", "e", "f"] {
            save(&mut saves, name, &vec![1; MOST as usize]);
        }
        saves.remove("b");
        saves.remove("never");
        // and all is there when it is over, also without a word
        saves.keep(folder.join("own"), b"1".to_vec());
        drop(saves);
        let read = |name: &str| fs::read(folder.join(name)).ok();
        assert_eq!(read("a.sol"), Some(199u32.to_le_bytes().to_vec()));
        assert_eq!((read("b.sol"), read("never.sol"), read("own")), (None, None, Some(b"1".to_vec())));
        assert_eq!(["c", "d", "e", "f"].map(|n| folder.join(format!("{n}.sol")).exists()), [true, true, true, false]);
        fs::remove_dir_all(&folder).unwrap();
    }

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
