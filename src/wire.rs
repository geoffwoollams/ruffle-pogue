//! What the window's process and the player's say to each other. The player runs the game's file, so the window's process
//! takes nothing it says on trust: every size, number and text is checked here.
//!
//! Three things are shared: a socket with small messages, each one packet; memory with the pictures and the sound; and
//! another socket that wakes the player's sound thread.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicU32, Ordering::*};

pub const MOST_WIDTH: u32 = 7680;
pub const MOST_HEIGHT: u32 = 4320;
const SLOT: usize = MOST_WIDTH as usize * MOST_HEIGHT as usize * 4;
const SLOTS: usize = 3;
const PICTURES: usize = 1 << 20;
const SIZE: usize = PICTURES + SLOT * SLOTS;

pub const SOUND_RATE: u32 = 44100;
const RING: u32 = 16384; // frames of two samples, a power of two
const RING_AT: usize = 4096;

const FRESH: u32 = 4;

/// The most a packet has in it
pub const PACKET: usize = 48 * 1024;

fn check(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 { Err(io::Error::last_os_error()) } else { Ok(result) }
}

/// Memory for three pictures: one being drawn, one being shown, and the latest between them. Its size is sealed, so that the
/// player can't take away what the window's process is reading. Only what is used takes up memory.
pub struct Shared {
    base: *mut u8,
    /// which picture is this side's
    mine: usize,
    /// The player: the picture it handed over last, which stays as it is until the next
    latest: Option<usize>,
    /// The player: there is a picture that the window hasn't been told of
    pub untold: bool,
}

unsafe impl Send for Shared {}

impl Shared {
    pub fn create() -> io::Result<(Shared, OwnedFd)> {
        unsafe {
            let fd = check(libc::memfd_create(c"pictures".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING))?;
            let fd = OwnedFd::from_raw_fd(fd);
            check(libc::ftruncate(fd.as_raw_fd(), SIZE as libc::off_t))?;
            check(libc::fcntl(fd.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL))?;
            let mut shared = Self::map(fd.as_raw_fd())?;
            shared.mine = 0;
            shared.at(0).store(1, Relaxed);
            Ok((shared, fd))
        }
    }

    /// The player's side
    pub fn open(fd: RawFd) -> io::Result<Shared> {
        let mut shared = Self::map(fd)?;
        shared.mine = 2;
        Ok(shared)
    }

    fn map(fd: RawFd) -> io::Result<Shared> {
        let base = unsafe {
            libc::mmap(std::ptr::null_mut(), SIZE, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED | libc::MAP_NORESERVE, fd, 0)
        };
        if base == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Shared { base: base.cast(), mine: 0, latest: None, untold: false })
    }

    fn at(&self, word: usize) -> &AtomicU32 {
        assert!(word < 1024);
        unsafe { &*self.base.cast::<AtomicU32>().add(word) }
    }

    fn picture(&self, slot: usize) -> *mut u8 {
        assert!(slot < SLOTS);
        unsafe { self.base.add(PICTURES + slot * SLOT) }
    }

    /// The player: draws the next picture, given room for it, and hands it over.
    pub fn put(&mut self, width: u32, height: u32, fill: impl FnOnce(&mut [u8])) {
        assert!(width <= MOST_WIDTH && height <= MOST_HEIGHT);
        // The other side doesn't look at this one until it is swapped
        fill(unsafe { std::slice::from_raw_parts_mut(self.picture(self.mine), width as usize * height as usize * 4) });
        self.at(8 + self.mine * 2).store(width, Relaxed);
        self.at(9 + self.mine * 2).store(height, Relaxed);
        (self.latest, self.untold) = (Some(self.mine), true);
        self.mine = (self.at(0).swap(self.mine as u32 | FRESH, AcqRel) & 3) as usize % SLOTS;
    }

    /// The player: whether a new picture is the one it handed over last, so that there is nothing to hand over. It counts as
    /// one that was drawn.
    pub fn same(&self, width: u32, height: u32, is: impl FnOnce(&[u8]) -> bool) -> bool {
        let Some(latest) = self.latest else { return false };
        if (self.at(8 + latest * 2).load(Relaxed), self.at(9 + latest * 2).load(Relaxed)) != (width, height) {
            return false;
        }
        assert!(width <= MOST_WIDTH && height <= MOST_HEIGHT);
        // The other side only reads it
        let same = is(unsafe { std::slice::from_raw_parts(self.picture(latest), width as usize * height as usize * 4) });
        if same {
            self.at(2).fetch_add(1, Relaxed);
        }
        same
    }

    /// How many were the same
    pub fn repeated(&self) -> u32 {
        self.at(2).load(Relaxed)
    }

    /// The window: the latest picture, if there is one it hasn't seen. The pixels are the player's to change even now, so
    /// they are only ever a pointer to copy from.
    pub fn take(&mut self) -> Option<(u32, u32, *const u8)> {
        if self.at(0).load(Relaxed) & FRESH == 0 {
            return None;
        }
        self.mine = (self.at(0).swap(self.mine as u32, AcqRel) & 3) as usize % SLOTS;
        self.last()
    }

    /// The window: the picture it took last
    pub fn last(&self) -> Option<(u32, u32, *const u8)> {
        let width = self.at(8 + self.mine * 2).load(Relaxed);
        let height = self.at(9 + self.mine * 2).load(Relaxed);
        ((1..=MOST_WIDTH).contains(&width) && (1..=MOST_HEIGHT).contains(&height)).then(|| (width, height, self.picture(self.mine).cast_const()))
    }

    /// The player says that it is still there
    pub fn beat(&self) {
        self.at(1).fetch_add(1, Relaxed);
    }

    pub fn beats(&self) -> u32 {
        self.at(1).load(Relaxed)
    }

    /// The same memory for a sound thread
    pub fn sound(&self) -> Sound {
        Sound { base: self.base, place: 0 }
    }
}

/// The sound: a ring that the player writes and the window's sound thread reads.
pub struct Sound {
    base: *mut u8,
    place: u32,
}

unsafe impl Send for Sound {}

impl Sound {
    fn written(&self) -> &AtomicU32 {
        unsafe { &*self.base.cast::<AtomicU32>().add(32) }
    }

    fn read(&self) -> &AtomicU32 {
        unsafe { &*self.base.cast::<AtomicU32>().add(48) }
    }

    fn sample(&self, index: u32) -> &AtomicU32 {
        unsafe { &*self.base.add(RING_AT).cast::<AtomicU32>().add((index & (RING * 2 - 1)) as usize) }
    }

    /// The player: how many frames wait to be played
    pub fn waiting(&self) -> u32 {
        self.place.wrapping_sub(self.read().load(Acquire)).min(RING)
    }

    pub fn write(&mut self, samples: &[f32]) {
        for (i, sample) in samples.iter().enumerate() {
            self.sample(self.place.wrapping_mul(2).wrapping_add(i as u32)).store(sample.to_bits(), Relaxed);
        }
        self.place = self.place.wrapping_add(samples.len() as u32 / 2);
        self.written().store(self.place, Release);
    }

    /// The window: fills `out` with as much as there is, and says how many frames. Any bits may be in there: what isn't a
    /// sound is silence.
    pub fn play(&mut self, out: &mut [f32]) -> usize {
        let mut waiting = self.written().load(Acquire).wrapping_sub(self.place);
        if waiting > RING {
            self.place = self.written().load(Acquire);
            waiting = 0;
        }
        let frames = (waiting as usize).min(out.len() / 2);
        for (i, sample) in out[..frames * 2].iter_mut().enumerate() {
            let value = f32::from_bits(self.sample(self.place.wrapping_mul(2).wrapping_add(i as u32)).load(Relaxed));
            *sample = if value.is_finite() { value.clamp(-1.0, 1.0) } else { 0.0 };
        }
        self.place = self.place.wrapping_add(frames as u32);
        self.read().store(self.place, Release);
        frames
    }
}

/// One end of a pair: ringing one wakes who waits at the other, now or as soon as it waits. Each has an end of its own, as what
/// one process sets for a descriptor holds for all who share it: ringing never waits, whatever the other side does.
#[derive(Clone, Copy)]
pub struct Bell(pub RawFd);

impl Bell {
    /// Also from a signal's handler
    pub fn ring(self) {
        // (with no room there are enough already)
        unsafe { libc::send(self.0, [1u8].as_ptr().cast(), 1, libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL) };
    }

    /// Waits until it is rung. False if the other side is gone
    pub fn wait(self) -> bool {
        let mut byte = [0];
        let mut got = receive(self.0, &mut byte, true);
        while let Got::Packet(_) = got {
            got = receive(self.0, &mut byte, false);
        }
        matches!(got, Got::Nothing)
    }
}

pub fn socket_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    unsafe {
        check(libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0, fds.as_mut_ptr()))?;
        Ok((OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])))
    }
}

/// Sends a packet whole. `wait` false: if there is no room, it is lost and this is false.
pub fn send(fd: RawFd, packet: &[u8], wait: bool) -> bool {
    loop {
        let flags = libc::MSG_NOSIGNAL | if wait { 0 } else { libc::MSG_DONTWAIT };
        let sent = unsafe { libc::send(fd, packet.as_ptr().cast(), packet.len(), flags) };
        if sent >= 0 {
            return true;
        }
        if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return false;
        }
    }
}

pub enum Got {
    Packet(usize),
    Nothing,
    Gone,
}

pub fn receive(fd: RawFd, buffer: &mut [u8], wait: bool) -> Got {
    loop {
        let flags = if wait { 0 } else { libc::MSG_DONTWAIT };
        // Without room for them, file descriptors that are sent along are thrown away
        let got = unsafe { libc::recv(fd, buffer.as_mut_ptr().cast(), buffer.len(), flags) };
        return match got {
            1.. => Got::Packet(got as usize),
            0 => Got::Gone,
            _ => match io::Error::last_os_error().kind() {
                io::ErrorKind::Interrupted => continue,
                io::ErrorKind::WouldBlock => Got::Nothing,
                _ => Got::Gone,
            },
        };
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (first, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*first)
    }
    fn u8(&mut self) -> Option<u8> {
        self.bytes::<1>().map(|b| b[0])
    }
    fn flag(&mut self) -> Option<bool> {
        self.u8().map(|b| b != 0)
    }
    fn u16(&mut self) -> Option<u16> {
        self.bytes().map(u16::from_le_bytes)
    }
    fn u32(&mut self) -> Option<u32> {
        self.bytes().map(u32::from_le_bytes)
    }
    fn f32(&mut self) -> Option<f32> {
        self.bytes().map(f32::from_le_bytes).filter(|f| f.is_finite())
    }
    /// The rest, as a text with nothing in it that isn't for reading
    fn text(&mut self, most: usize) -> String {
        let rest = std::mem::take(&mut self.0);
        plain(&String::from_utf8_lossy(&rest[..rest.len().min(most * 4)]), most)
    }
}

/// A text of the game's that is shown or logged: no control characters, nor those that turn the direction of what follows
pub fn plain(text: &str, most: usize) -> String {
    let odd = |c: char| c.is_control() || matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}');
    text.chars().map(|c| if odd(c) { ' ' } else { c }).take(most).collect()
}

/// A key as SDL tells of it
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub down: bool,
    pub place: u16,
    pub code: u32,
    pub modifiers: u16,
}

/// From the window to the player
#[derive(Clone, Debug, PartialEq)]
pub enum ToPlayer {
    Start(String),
    Size(u32, u32),
    Key(Key),
    Text(char),
    Pointer(f32, f32),
    PointerLeft,
    /// 1 left, 2 middle, 3 right; how many clicks, soon after each other, this is
    Button { button: u8, down: bool, x: f32, y: f32, clicks: u8 },
    Wheel(f32),
    Pause(bool),
    Focus(bool),
    /// one of `FromPlayer::Items`
    Item(u8),
    Quality(u8),
    End,
}

impl ToPlayer {
    pub fn pack(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(16);
        match self {
            Self::Start(text) => {
                out.push(0);
                out.extend(text.as_bytes());
            }
            Self::Size(width, height) => {
                out.push(1);
                out.extend(width.to_le_bytes());
                out.extend(height.to_le_bytes());
            }
            Self::Key(key) => {
                out.extend([2, key.down as u8]);
                out.extend(key.place.to_le_bytes());
                out.extend(key.code.to_le_bytes());
                out.extend(key.modifiers.to_le_bytes());
            }
            Self::Text(c) => {
                out.push(3);
                out.extend((*c as u32).to_le_bytes());
            }
            Self::Pointer(x, y) => {
                out.push(4);
                out.extend(x.to_le_bytes());
                out.extend(y.to_le_bytes());
            }
            Self::PointerLeft => out.push(5),
            Self::Button { button, down, x, y, clicks } => {
                out.extend([6, *button, *down as u8, *clicks]);
                out.extend(x.to_le_bytes());
                out.extend(y.to_le_bytes());
            }
            Self::Wheel(lines) => {
                out.push(7);
                out.extend(lines.to_le_bytes());
            }
            Self::Pause(on) => out.extend([8, *on as u8]),
            Self::Focus(on) => out.extend([9, *on as u8]),
            Self::Item(index) => out.extend([10, *index]),
            Self::Quality(index) => out.extend([11, *index]),
            Self::End => out.push(12),
        }
        out
    }

    pub fn unpack(packet: &[u8]) -> Option<Self> {
        let mut r = Reader(packet);
        Some(match r.u8()? {
            0 => Self::Start(String::from_utf8(r.0.to_vec()).ok()?),
            1 => Self::Size(r.u32()?.clamp(1, MOST_WIDTH), r.u32()?.clamp(1, MOST_HEIGHT)),
            2 => Self::Key(Key { down: r.flag()?, place: r.u16()?, code: r.u32()?, modifiers: r.u16()? }),
            3 => Self::Text(char::from_u32(r.u32()?)?),
            4 => Self::Pointer(r.f32()?, r.f32()?),
            5 => Self::PointerLeft,
            6 => {
                let (button, down, clicks) = (r.u8()?, r.flag()?, r.u8()?);
                Self::Button { button, down, x: r.f32()?, y: r.f32()?, clicks }
            }
            7 => Self::Wheel(r.f32()?),
            8 => Self::Pause(r.flag()?),
            9 => Self::Focus(r.flag()?),
            10 => Self::Item(r.u8()?),
            11 => Self::Quality(r.u8()?),
            12 => Self::End,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cursor {
    Hidden,
    Arrow,
    Hand,
    Text,
    Grab,
}

/// Why a game doesn't run, as the player can tell. The rest of what goes wrong the window's process sees itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    NotConfined,
    NoGraphics,
    NotAMovie,
    Damaged,
    Unreadable,
    Memory,
    Failed,
}

const TROUBLES: [Trouble; 7] =
    [Trouble::NotConfined, Trouble::NoGraphics, Trouble::NotAMovie, Trouble::Damaged, Trouble::Unreadable, Trouble::Memory, Trouble::Failed];
const CURSORS: [Cursor; 5] = [Cursor::Hidden, Cursor::Arrow, Cursor::Hand, Cursor::Text, Cursor::Grab];

pub const MOST_ITEMS: usize = 12;

/// From the player to the window
#[derive(Clone, Debug, PartialEq)]
pub enum FromPlayer {
    /// It is confined and has read the movie, which is this large. Nothing of the game has run yet.
    Ready { width: u32, height: u32 },
    /// There is a new picture
    Picture,
    Cursor(Cursor),
    /// A text field of the game's wants typing
    Typing(bool),
    /// What the game adds to the menu that a right click opens
    Items(Vec<String>),
    /// A save: its name and whole size, then its bytes in pieces
    Save { name: String, size: u32 },
    SaveMore(Vec<u8>),
    SaveGone(String),
    Trouble(Trouble, String),
    /// The game has ended itself, or has ended as it was told to, with everything saved
    Ended,
}

impl FromPlayer {
    pub fn pack(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(16);
        match self {
            Self::Ready { width, height } => {
                out.push(0);
                out.extend(width.to_le_bytes());
                out.extend(height.to_le_bytes());
            }
            Self::Picture => out.push(1),
            Self::Cursor(cursor) => out.extend([2, *cursor as u8]),
            Self::Typing(on) => out.extend([3, *on as u8]),
            Self::Items(items) => {
                out.push(4);
                out.extend(items.iter().take(MOST_ITEMS).map(|i| plain(i, 60)).collect::<Vec<_>>().join("\n").as_bytes());
            }
            Self::Save { name, size } => {
                out.push(5);
                out.extend(size.to_le_bytes());
                out.extend(name.as_bytes());
            }
            Self::SaveMore(bytes) => {
                out.push(6);
                out.extend(bytes);
            }
            Self::SaveGone(name) => {
                out.push(7);
                out.extend(name.as_bytes());
            }
            Self::Trouble(trouble, text) => {
                out.extend([8, *trouble as u8]);
                out.extend(plain(text, 400).as_bytes());
            }
            Self::Ended => out.push(9),
        }
        out
    }

    pub fn unpack(packet: &[u8]) -> Option<Self> {
        let mut r = Reader(packet);
        Some(match r.u8()? {
            0 => Self::Ready { width: r.u32()?.clamp(1, 16384), height: r.u32()?.clamp(1, 16384) },
            1 => Self::Picture,
            2 => Self::Cursor(*CURSORS.get(r.u8()? as usize)?),
            3 => Self::Typing(r.flag()?),
            4 => {
                let text = String::from_utf8_lossy(r.0);
                Self::Items(text.split('\n').map(|t| plain(t.trim(), 60)).filter(|t| !t.is_empty()).take(MOST_ITEMS).collect())
            }
            5 => {
                let size = r.u32()?;
                Self::Save { name: std::str::from_utf8(r.0).ok()?.to_owned(), size }
            }
            6 => Self::SaveMore(r.0.to_vec()),
            7 => Self::SaveGone(std::str::from_utf8(r.0).ok()?.to_owned()),
            8 => Self::Trouble(*TROUBLES.get(r.u8()? as usize)?, r.text(400)),
            9 => Self::Ended,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_come_back_as_they_were() {
        for message in [
            ToPlayer::Start("{\"a\": 1}".into()),
            ToPlayer::Size(640, 480),
            ToPlayer::Key(Key { down: true, place: 44, code: 32, modifiers: 3 }),
            ToPlayer::Text('ā'),
            ToPlayer::Pointer(1.5, -2.0),
            ToPlayer::PointerLeft,
            ToPlayer::Button { button: 3, down: true, x: 4.0, y: 5.0, clicks: 2 },
            ToPlayer::Wheel(-1.0),
            ToPlayer::Pause(true),
            ToPlayer::Focus(false),
            ToPlayer::Item(3),
            ToPlayer::Quality(2),
            ToPlayer::End,
        ] {
            assert_eq!(ToPlayer::unpack(&message.pack()), Some(message));
        }
        for message in [
            FromPlayer::Ready { width: 550, height: 400 },
            FromPlayer::Picture,
            FromPlayer::Cursor(Cursor::Grab),
            FromPlayer::Typing(true),
            FromPlayer::Items(vec!["One".into(), "Two".into()]),
            FromPlayer::Save { name: "a/b".into(), size: 9 },
            FromPlayer::SaveMore(vec![1, 2, 3]),
            FromPlayer::SaveGone("a/b".into()),
            FromPlayer::Trouble(Trouble::Damaged, "it is".into()),
            FromPlayer::Ended,
        ] {
            assert_eq!(FromPlayer::unpack(&message.pack()), Some(message));
        }
    }

    #[test]
    fn a_hostile_player_is_checked() {
        for size in 0..40 {
            for first in 0..=255u8 {
                let mut packet = vec![0xFF; size];
                if let Some(byte) = packet.first_mut() {
                    *byte = first;
                }
                if let Some(FromPlayer::Ready { width, height }) = FromPlayer::unpack(&packet) {
                    assert!(width <= 16384 && height <= 16384);
                }
            }
        }
        let many = format!("\x04{}", "x\u{202E}\u{7}\n".repeat(500));
        let Some(FromPlayer::Items(items)) = FromPlayer::unpack(many.as_bytes()) else { panic!() };
        assert_eq!(items.len(), MOST_ITEMS);
        assert_eq!(items[0], "x  ");
    }

    #[test]
    fn pictures_and_sound() {
        let (mut window, fd) = Shared::create().unwrap();
        let mut player = Shared::open(fd.as_raw_fd()).unwrap();
        assert!(window.take().is_none());
        for value in 1..20u8 {
            player.put(3, 2, |p| p.fill(value));
            if value % 3 == 0 {
                let (width, height, pixels) = window.take().unwrap();
                assert_eq!((width, height, unsafe { *pixels }), (3, 2, value));
                assert!(window.take().is_none());
            }
        }
        // one that is the same as the last isn't handed over
        assert!(player.untold);
        assert!(player.same(3, 2, |old| old == [19; 24]));
        assert!(!player.same(3, 2, |old| old == [18; 24]) && !player.same(2, 3, |_| true));
        assert_eq!(window.repeated(), 1);
        // whatever the player writes there, what is read stays inside
        for word in 0..64 {
            player.at(word).store(u32::MAX, Relaxed);
        }
        assert!(window.take().is_none());
        // and its size stays as it is
        assert!(unsafe { libc::ftruncate(fd.as_raw_fd(), 0) } < 0);

        let (window, fd) = Shared::create().unwrap();
        let player = Shared::open(fd.as_raw_fd()).unwrap();
        let (mut out, mut into) = (window.sound(), player.sound());
        into.write(&[0.5, f32::NAN, 9.0, -0.25]);
        assert_eq!(into.waiting(), 2);
        let mut heard = [7.0; 8];
        assert_eq!(out.play(&mut heard), 2);
        assert_eq!(heard, [0.5, 0.0, 1.0, -0.25, 7.0, 7.0, 7.0, 7.0]);
        into.written().store(u32::MAX / 2, Relaxed);
        assert_eq!(out.play(&mut heard), 0);
    }

    #[test]
    fn a_bell_never_holds_who_rings_it() {
        let (ours, theirs) = socket_pair().unwrap();
        let (ring, wait) = (Bell(ours.as_raw_fd()), Bell(theirs.as_raw_fd()));
        // nobody listens, and the other side has set its end to wait
        unsafe { libc::fcntl(theirs.as_raw_fd(), libc::F_SETFL, 0) };
        (0..10000).for_each(|_| ring.ring());
        assert!(wait.wait());
        assert!(matches!(receive(theirs.as_raw_fd(), &mut [0], false), Got::Nothing));
        ring.ring();
        assert!(wait.wait());
        drop(ours);
        assert!(!wait.wait());
    }
}
