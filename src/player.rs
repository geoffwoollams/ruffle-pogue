//! The player's process: shuts itself in, reads the game, and runs it, drawing into memory that the window's process
//! shows. Started by this same program (window.rs), with what it needs already open and nothing else.

use serde_json::{Value, json};
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::confine::{self, Rules};
use crate::graphics::Graphics;
use crate::memory;
use crate::movie::{self, Kind};
use crate::wire::{Bell, FromPlayer, Got, PACKET, Shared, ToPlayer, Trouble, receive, send};

pub const SOCKET: RawFd = 3;
pub const PICTURES: RawFd = 4;
pub const BELL: RawFd = 5;

/// What the window's process tells it to play
pub struct Start {
    pub path: PathBuf,
    pub saves: PathBuf,
    pub width: u32,
    pub height: u32,
    pub quality: String,
    pub scale: String,
    pub address: String,
    pub variables: String,
    pub language: String,
    pub card: String,
    pub memory: u64,
    pub test: String,
}

impl Start {
    pub fn pack(&self) -> String {
        json!({
            "path": hex(self.path.as_os_str().as_encoded_bytes()), "saves": hex(self.saves.as_os_str().as_encoded_bytes()),
            "width": self.width, "height": self.height, "quality": self.quality, "scale": self.scale, "address": self.address,
            "variables": self.variables, "language": self.language, "card": self.card, "memory": self.memory, "test": self.test,
        })
        .to_string()
    }

    fn unpack(text: &str) -> Option<Self> {
        let all: Value = serde_json::from_str(text).ok()?;
        let text = |name: &str| Some(all[name].as_str()?.to_owned());
        let number = |name: &str| all[name].as_u64();
        Some(Self {
            path: unhex(&text("path")?)?,
            saves: unhex(&text("saves")?)?,
            width: number("width")? as u32,
            height: number("height")? as u32,
            quality: text("quality")?,
            scale: text("scale")?,
            address: text("address")?,
            variables: text("variables")?,
            language: text("language")?,
            card: text("card")?,
            memory: number("memory")?,
            test: text("test")?,
        })
    }
}

// A path can be any bytes
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<PathBuf> {
    let bytes: Option<Vec<u8>> = text.as_bytes().chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect();
    Some(std::os::unix::ffi::OsStringExt::from_vec(bytes?)).map(|s: std::ffi::OsString| s.into())
}

pub fn tell(message: FromPlayer) {
    send(SOCKET, &message.pack(), true);
}

pub fn trouble(trouble: Trouble, text: impl Into<String>) -> ! {
    tell(FromPlayer::Trouble(trouble, text.into()));
    std::process::exit(1)
}

/// A game that is running, of either kind
pub trait Game {
    /// Its own size
    fn size(&self) -> (u32, u32);
    fn event(&mut self, event: &ToPlayer);
    /// Goes on by this much time
    fn tick(&mut self, time: Duration);
    /// How long nothing will happen by itself
    fn rest(&self) -> Duration;
    /// Draws, if anything may have changed since the last time or `all` is true. Says whether it did
    fn draw(&mut self, all: bool) -> bool;
    /// Sends what it has to save
    fn save(&mut self);
    /// It has ended itself
    fn over(&self) -> bool;
}

/// Writes what the log's lines are: at most so much a second, as a game can trace as fast as it likes
struct Lines {
    since: Instant,
    room: usize,
}

static LINES: Mutex<Option<Lines>> = Mutex::new(None);

pub struct LogWriter;

impl std::io::Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        const ROOM: usize = 16 * 1024;
        let mut lines = LINES.lock().unwrap_or_else(|e| e.into_inner());
        let lines = lines.get_or_insert_with(|| Lines { since: Instant::now(), room: ROOM * 4 });
        if lines.since.elapsed() > Duration::from_secs(1) {
            *lines = Lines { since: Instant::now(), room: ROOM };
        }
        if lines.room >= bytes.len() {
            lines.room -= bytes.len();
            let _ = std::io::stderr().write_all(bytes);
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn run() -> ! {
    // Nothing it was started with stays open but what it needs
    unsafe {
        libc::close_range(BELL as u32 + 1, u32::MAX, 0);
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
    }
    let mut packet = vec![0; 4 * PACKET];
    let start = match receive(SOCKET, &mut packet, true) {
        Got::Packet(size) => match ToPlayer::unpack(&packet[..size]) {
            Some(ToPlayer::Start(text)) => Start::unpack(&text),
            _ => None,
        },
        _ => None,
    };
    let Some(start) = start else { std::process::exit(2) };

    let folder = start.path.parent().unwrap_or(Path::new("/")).to_owned();
    let wide = confine::too_wide(&folder);
    let game_files = if wide { start.path.clone() } else { folder.clone() };
    let rules = Rules { read: vec![game_files, start.saves.clone()], graphics: true, memory: (start.memory + 2) << 30, seconds: 0 };
    let confined = match confine::confine(&rules) {
        Ok(how) => how,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => trouble(Trouble::Unreadable, format!("the game can't be read: {error}")),
        Err(error) => trouble(Trouble::NotConfined, format!("this kernel can't confine it (Landlock and seccomp are needed): {error}")),
    };

    std::panic::set_hook(Box::new(|info| {
        eprintln!("panic: {info}\n{}", std::backtrace::Backtrace::force_capture());
    }));
    tracing_subscriber::fmt()
        .with_env_filter("warn,avm_trace=info,avm_warning=off,wgpu_hal=error,wgpu_core=error,vm_rust=error,ruffle_pogue=info")
        .with_ansi(false)
        .without_time()
        .with_writer(|| LogWriter)
        .init();
    tracing::info!("confined: {confined}");
    if wide {
        tracing::info!("the game's folder is one with much else in it: only its own file can be read");
    }
    #[cfg(feature = "escape")]
    if start.test == "escape" {
        crate::escape::run();
    }
    #[cfg(feature = "escape")]
    if start.test == "flood" {
        crate::escape::flood();
    }

    let graphics = match Graphics::open(&start.card) {
        Ok(graphics) => graphics,
        Err(error) => trouble(Trouble::NoGraphics, error),
    };
    memory::limit(start.memory << 30);
    let status = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| play(&start, &folder, wide, graphics)));
    match status {
        Ok(()) => {
            tell(FromPlayer::Ended);
            // The driver's own clearing up can hang, and there is nothing left to lose
            unsafe { libc::_exit(0) }
        }
        Err(_) => trouble(Trouble::Failed, "the player stopped by mistake: log.txt says where"),
    }
}

fn play(start: &Start, folder: &Path, wide: bool, graphics: Graphics) {
    let file = match crate::common::read_file(&start.path, movie::MOST) {
        Ok(file) => file,
        Err(error) => trouble(Trouble::Unreadable, format!("the game can't be read: {error}")),
    };
    let (kind, range) = match movie::find(&file) {
        Ok(found) => found,
        Err(movie::Wrong::NotAMovie) => trouble(Trouble::NotAMovie, "it isn't a Flash or Shockwave game"),
        Err(movie::Wrong::Damaged) => trouble(Trouble::Damaged, "the file is damaged or incomplete"),
    };
    let pictures = match Shared::open(PICTURES) {
        Ok(shared) => shared,
        Err(error) => trouble(Trouble::Failed, format!("no memory for pictures: {error}")),
    };
    let sound = pictures.sound();
    let pictures = Arc::new(Mutex::new(pictures));
    let saves = crate::saves::read_all(&start.saves);
    let setting = Setting { start, folder, wide, graphics, pictures: pictures.clone(), sound, saves };
    let game: Result<Box<dyn Game>, String> = match kind {
        Kind::Flash => crate::flash::Flash::new(&file[range], setting).map(|g| Box::new(g) as Box<dyn Game>),
        Kind::Shockwave => crate::shockwave::Shockwave::new(&file[range], setting).map(|g| Box::new(g) as Box<dyn Game>),
    };
    drop(file);
    let mut game = game.unwrap_or_else(|error| trouble(Trouble::Damaged, error));
    if kind == Kind::Flash {
        let (width, height) = game.size();
        tell(FromPlayer::Ready { width, height });
    }
    turns(&mut *game, &pictures);
}

/// What a game of either kind is made with
pub struct Setting<'a> {
    pub start: &'a Start,
    pub folder: &'a Path,
    /// The folder has much else in it: only the game's own file is there for it
    pub wide: bool,
    pub graphics: Graphics,
    pub pictures: Arc<Mutex<Shared>>,
    pub sound: crate::wire::Sound,
    pub saves: std::collections::HashMap<String, Vec<u8>>,
}

fn turns(game: &mut dyn Game, pictures: &Mutex<Shared>) {
    const SAVE_EVERY: Duration = Duration::from_secs(5);
    let mut packet = vec![0; PACKET];
    let (mut last, mut saved) = (Instant::now(), Instant::now());
    let (mut paused, mut all) = (false, true);
    loop {
        loop {
            match receive(SOCKET, &mut packet, false) {
                Got::Nothing => break,
                Got::Gone => return,
                Got::Packet(size) => match ToPlayer::unpack(&packet[..size]) {
                    Some(ToPlayer::End) => {
                        game.save();
                        return;
                    }
                    Some(event) => {
                        match event {
                            ToPlayer::Pause(on) => {
                                paused = on;
                                last = Instant::now();
                                game.save();
                            }
                            ToPlayer::Size(..) | ToPlayer::Quality(_) => all = true,
                            _ => {}
                        }
                        game.event(&event);
                    }
                    None => {}
                },
            }
        }
        if !paused {
            let now = Instant::now();
            // After a long wait (a sleeping computer) it goes on from here
            game.tick((now - last).min(Duration::from_millis(500)));
            last = now;
        }
        if game.draw(all) {
            all = false;
        }
        {
            let mut pictures = pictures.lock().unwrap();
            // Without room for the message it is sent with a later turn
            if pictures.untold && send(SOCKET, &FromPlayer::Picture.pack(), false) {
                pictures.untold = false;
            }
            pictures.beat();
        }
        if game.over() {
            game.save();
            return;
        }
        if !paused && saved.elapsed() > SAVE_EVERY {
            game.save();
            saved = Instant::now();
        }
        let rest = if paused { Duration::from_secs(1) } else { game.rest().saturating_sub(last.elapsed()).min(Duration::from_millis(250)) };
        let mut poll = libc::pollfd { fd: SOCKET, events: libc::POLLIN, revents: 0 };
        let time = libc::timespec { tv_sec: rest.as_secs() as i64, tv_nsec: rest.subsec_nanos() as i64 };
        unsafe { libc::ppoll(&mut poll, 1, &time, std::ptr::null()) };
    }
}

/// Lets the sound thread go on, or stand still
pub fn set_playing(playing: &AtomicBool, on: bool) {
    playing.store(on, Release);
    if on {
        Bell(BELL).ring();
    }
}

/// Keeps the ring of sound filled, a little ahead of what is played. `mix` fills a buffer of two channels.
pub fn sound_thread(mut sound: crate::wire::Sound, playing: Arc<AtomicBool>, mut mix: impl FnMut(&mut [f32]) + Send + 'static) {
    const AHEAD: u32 = 1764; // 40 ms
    let work = move || {
        let mut buffer = [0f32; 512];
        loop {
            if playing.load(Acquire) && sound.waiting() < AHEAD {
                buffer.fill(0.0);
                mix(&mut buffer);
                sound.write(&buffer);
            } else {
                // It rings when some of it was played, and when it is to go on
                Bell(BELL).wait(-1);
            }
        }
    };
    if let Err(error) = std::thread::Builder::new().name("sound".into()).spawn(work) {
        tracing::warn!("no sound: {error}");
    }
}

/// Sends a save, in pieces
pub fn send_save(name: &str, data: &[u8]) {
    tell(FromPlayer::Save { name: name.into(), size: data.len() as u32 });
    for piece in data.chunks(PACKET - 16) {
        tell(FromPlayer::SaveMore(piece.to_vec()));
    }
}

/// `info`: what the files are, one line of JSON each, on stdout. Reads them in a process as shut in as a game's, without
/// the graphics card.
pub fn look(path: &Path, skip: usize) -> ! {
    unsafe { libc::close_range(3, u32::MAX, 0) };
    let rules = Rules { read: vec![path.to_owned()], graphics: false, memory: 3 << 30, seconds: 120 };
    let line = |json: Value| println!("{json}");
    if let Err(error) = confine::confine(&rules) {
        line(json!({"confine": error.to_string()}));
        std::process::exit(1);
    }
    std::panic::set_hook(Box::new(|_| {}));
    memory::limit(2 << 30);
    for path in movie::files(path).into_iter().skip(skip) {
        println!("next");
        let found = std::panic::catch_unwind(|| match crate::common::read_file(&path, movie::MOST) {
            Ok(file) => match movie::describe(&path, &file) {
                Ok(about) => about,
                Err(wrong) => json!({"wrong": if wrong == movie::Wrong::Damaged { "damaged" } else { "not-a-movie" }}),
            },
            Err(error) => json!({"wrong": "missing", "message": error.to_string()}),
        });
        line(found.unwrap_or_else(|_| json!({"wrong": "damaged"})));
    }
    std::process::exit(0)
}
