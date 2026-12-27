//! The player's process as the window's process has it: started with nothing but what it needs, listened to with care, and
//! ended by force if it doesn't end when told to.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicI32, Ordering::*};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::common::log;
use crate::player;
use crate::wire::{FromPlayer, Got, PACKET, Shared, ToPlayer, plain, receive, send, socket_pair};

/// Of the player that runs now, or 0: for a signal's handler
pub static PLAYER: AtomicI32 = AtomicI32::new(0);

pub struct Child {
    process: std::process::Child,
    socket: OwnedFd,
    bell: OwnedFd,
    pub shared: Shared,
    messages: Messages,
    waiting: VecDeque<ToPlayer>,
    log: Option<std::thread::JoinHandle<()>>,
}

/// Who holds it hears the player: the main thread, or who ends the program in its place
type Messages = Arc<Mutex<Receiver<FromPlayer>>>;

/// What is needed to end the player and hear its last words without the main thread
pub struct Other {
    socket: OwnedFd,
    messages: Messages,
}

impl Other {
    /// Tells the player to end and gives `take` what it says until then, for so long at most. The main thread hears nothing from here on
    pub fn end(self, patience: Duration, mut take: impl FnMut(FromPlayer)) {
        let messages = std::mem::ManuallyDrop::new(self.messages.lock().unwrap_or_else(|e| e.into_inner()));
        let until = Instant::now() + patience;
        let mut told = false;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            told = told || send(self.socket.as_raw_fd(), &ToPlayer::End.pack(), false);
            match messages.recv_timeout(left.min(Duration::from_millis(50))) {
                Ok(FromPlayer::Ended | FromPlayer::Trouble(..)) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(message) => take(message),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

pub enum Next {
    Message(FromPlayer),
    Nothing,
    /// It has gone
    Gone,
}

/// This program again, with an environment that has the graphics driver's settings in it but no way to the desktop
fn command(what: &str) -> Command {
    let mut command = Command::new("/proc/self/exe");
    command.arg0("ruffle-pogue").arg(what).env_clear().stdin(Stdio::null());
    const KEPT: [&str; 26] = [
        "HOME", "PATH", "LANG", "LC_ALL", "LC_CTYPE", "TZ", "LD_LIBRARY_PATH", "VK_", "EGL_", "__EGL_", "GBM_", "__GL", "__NV_", "__VK_", "DRI_PRIME",
        "MESA_", "LIBGL_", "GALLIUM_", "LP_", "INTEL_", "ANV_", "RADV_", "AMD_", "NVK_", "NOUVEAU_", "DISABLE_LAYER_",
    ];
    for (name, value) in std::env::vars_os() {
        let bytes = name.as_encoded_bytes();
        if KEPT.iter().any(|k| if k.ends_with('_') || *k == "__GL" { bytes.starts_with(k.as_bytes()) } else { bytes == k.as_bytes() }) {
            command.env(name, value);
        }
    }
    // It can't write a cache anywhere, and layers are other programs' code
    command.env("MESA_SHADER_CACHE_DISABLE", "true").env("__GL_SHADER_DISK_CACHE", "0").env("VK_LOADER_LAYERS_DISABLE", "~implicit~");
    command
}

impl Child {
    /// `wake` is called on another thread when there is something to read
    pub fn start(start: &player::Start, wake: impl Fn() + Send + 'static) -> std::io::Result<Child> {
        let (socket, theirs) = socket_pair()?;
        let (shared, pictures) = Shared::create()?;
        let (bell, listens) = socket_pair()?;
        let mut command = command("player");
        command.stdout(Stdio::null()).stderr(Stdio::piped());
        let fds = [(theirs.as_raw_fd(), player::SOCKET), (pictures.as_raw_fd(), player::PICTURES), (listens.as_raw_fd(), player::BELL)];
        unsafe {
            command.pre_exec(move || {
                // First out of the way of the numbers they get
                let mut high = [0; 3];
                for (at, (from, _)) in high.iter_mut().zip(fds) {
                    *at = libc::fcntl(from, libc::F_DUPFD_CLOEXEC, 10);
                }
                for (at, (_, to)) in high.into_iter().zip(fds) {
                    if at < 0 || libc::dup2(at, to) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                libc::signal(libc::SIGPIPE, libc::SIG_DFL);
                Ok(())
            });
        }
        let mut process = command.spawn()?;
        PLAYER.store(process.id() as i32, SeqCst);
        let log = process.stderr.take().map(|pipe| std::thread::spawn(move || keep_log(pipe)));
        send(socket.as_raw_fd(), &ToPlayer::Start(start.pack()).pack(), true);
        let (tell, messages) = sync_channel(64);
        let listen = socket.try_clone()?;
        std::thread::spawn(move || {
            let mut packet = vec![0; PACKET];
            let mut odd = 0u64;
            // With the channel full this waits, and so does the player: it can't fill the memory with messages
            while let Got::Packet(size) = receive(listen.as_raw_fd(), &mut packet, true) {
                match FromPlayer::unpack(&packet[..size]) {
                    Some(message) => match tell.send(message) {
                        Ok(()) => wake(),
                        Err(_) => break,
                    },
                    None => {
                        odd += 1;
                        if odd == 1 {
                            crate::common::log("warning the player sent something that isn't a message");
                        }
                    }
                }
            }
            drop(tell);
            wake();
        });
        Ok(Child { process, socket, bell, shared, messages: Arc::new(Mutex::new(messages)), waiting: VecDeque::new(), log })
    }

    pub fn id(&self) -> u32 {
        self.process.id()
    }

    pub fn other(&self) -> std::io::Result<Other> {
        Ok(Other { socket: self.socket.try_clone()?, messages: self.messages.clone() })
    }

    pub fn bell(&self) -> RawFd {
        self.bell.as_raw_fd()
    }

    pub fn tell(&mut self, message: ToPlayer) {
        // Only the last of the places the pointer has been to while the player was busy
        if matches!((&message, self.waiting.back()), (ToPlayer::Pointer(..), Some(ToPlayer::Pointer(..))) | (ToPlayer::Size(..), Some(ToPlayer::Size(..)))) {
            self.waiting.pop_back();
        }
        if self.waiting.len() < 4096 {
            self.waiting.push_back(message);
        }
        self.flush();
    }

    /// Never waits. Says whether all is sent
    pub fn flush(&mut self) -> bool {
        while let Some(message) = self.waiting.front() {
            if !send(self.socket.as_raw_fd(), &message.pack(), false) {
                return false;
            }
            self.waiting.pop_front();
        }
        true
    }

    pub fn next(&mut self) -> Next {
        match self.messages.lock().unwrap_or_else(|e| e.into_inner()).try_recv() {
            Ok(message) => Next::Message(message),
            Err(TryRecvError::Empty) => Next::Nothing,
            Err(TryRecvError::Disconnected) => Next::Gone,
        }
    }

    pub fn wait_next(&mut self, time: Duration) -> Option<FromPlayer> {
        self.messages.lock().unwrap_or_else(|e| e.into_inner()).recv_timeout(time).ok()
    }

    /// Its memory, in bytes
    pub fn memory(&self) -> u64 {
        let statm = std::fs::read_to_string(format!("/proc/{}/statm", self.process.id())).unwrap_or_default();
        statm.split(' ').nth(1).and_then(|pages| pages.parse::<u64>().ok()).unwrap_or(0) * unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64
    }

    /// Waits for it to end by itself for so long, then ends it. None: by force
    pub fn finish(mut self, patience: Duration) -> Option<ExitStatus> {
        let until = Instant::now() + patience;
        let mut status = None;
        while status.is_none() && Instant::now() < until {
            status = self.process.try_wait().ok().flatten();
            if status.is_none() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if status.is_none() {
            log("warning the player doesn't answer, and is ended by force");
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
        PLAYER.store(0, SeqCst);
        if let Some(thread) = self.log.take() {
            let _ = thread.join();
        }
        status
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        PLAYER.store(0, SeqCst);
    }
}

pub fn describe(status: ExitStatus) -> String {
    match status.signal() {
        Some(signal) => format!("signal {signal}"),
        None => format!("exit status {}", status.code().unwrap_or(-1)),
    }
}

/// What the player writes for the log, as lines without control characters, and no more than so much of it
fn keep_log(pipe: impl Read) {
    const MOST: u64 = 8 << 20;
    let mut lines = BufReader::new(pipe);
    let (mut total, mut line) = (0, Vec::new());
    loop {
        line.clear();
        match lines.by_ref().take(2000).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(size) => total += size as u64,
        }
        if total < MOST {
            log(format!("player: {}", plain(String::from_utf8_lossy(&line).trim_end(), 2000)));
        }
    }
}

/// Begins `info`, looked at by a process that is shut in, from the file with this number on
pub fn look(path: &Path, skip: usize) -> std::io::Result<std::process::Child> {
    command("look").arg(path).arg(skip.to_string()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
}

/// What it says of each file. One that ends it is damaged, and it goes on with the next
pub fn looked(path: &Path, first: std::process::Child) -> std::io::Result<Vec<serde_json::Value>> {
    let (mut all, mut first) = (Vec::new(), Some(first));
    for _ in 0..100 {
        let mut process = match first.take() {
            Some(first) => first,
            None => look(path, all.len())?,
        };
        let pipe = process.stdout.take().ok_or_else(|| std::io::Error::other("no pipe"))?;
        let mut within = false;
        for line in BufReader::new(pipe.take(64 << 20)).split(b'\n') {
            let line = line?;
            within = line == b"next";
            if !within && let Ok(value) = serde_json::from_slice::<serde_json::Value>(&line) {
                all.push(value);
            }
        }
        let status = process.wait()?;
        if !within {
            if all.is_empty() && !status.success() {
                return Err(std::io::Error::other(describe(status)));
            }
            break;
        }
        all.push(serde_json::json!({"wrong": "damaged"}));
    }
    Ok(all)
}
