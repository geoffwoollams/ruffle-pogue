//! Shockwave games: DirPlayer's virtual machine, which was made for a browser and has stand-ins for one here (stand-ins/).
//! There is no network: what a game loads is found in its own folder, whatever address it names.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::{Release, SeqCst}};
use std::task::Waker;
use std::time::{Duration, Instant};

use vm_rust::host::{self, Pointer};

use crate::fonts::Fonts;
use crate::keys::SHIFT;
use crate::place::{Place, short};
use crate::player::{Game, Setting, Wake, send_save, sound_thread, tell, wait};
use crate::wire::{Cursor, FromPlayer, Key, MOST_HEIGHT, MOST_WIDTH, Shared, ToPlayer};

/// How the virtual machine names what a game keeps
const KEPT: &str = "dirplayer_pref_";
/// How long after a key its letter may come
const LETTER: Duration = Duration::from_millis(4);

pub struct Shockwave {
    size: (u32, u32),
    /// The size of what is shown, which the pointer's place is in
    shown: (u32, u32),
    pictures: Arc<std::sync::Mutex<Shared>>,
    playing: Arc<AtomicBool>,
    saves: HashMap<String, Vec<u8>>,
    pointer: (f64, f64),
    pointer_is: Pointer,
    cursor: Cursor,
    typing: bool,
    /// A key that is down whose letter hasn't come yet, and since when
    waiting: Option<(Key, Instant)>,
    /// What each key that is down typed
    down: HashMap<u16, String>,
    wake: Arc<Wake>,
    waker: Waker,
}

/// Lets the movie do all it can do now, but not without end: there are events too
fn go_on(wake: &Wake, waker: &Waker) {
    const MOST: Duration = Duration::from_millis(3);
    let began = Instant::now();
    loop {
        wake.rung.store(false, SeqCst);
        host::turn(waker);
        if !wake.rung.load(SeqCst) || began.elapsed() > MOST {
            return;
        }
    }
}

impl Shockwave {
    pub fn new(movie: &[u8], setting: Setting) -> Result<Self, String> {
        let start = setting.start;
        let file = start.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let place = Place::new(&start.address, &file, setting.folder, setting.wide)?;
        let fonts = Fonts::ahead();
        web_sys::set_font_finder(Box::new(move |name, bold, italic| {
            fonts.find_like(name, bold, italic).map(|f| web_sys::Face { data: f.data, index: f.index })
        }));
        if !crate::gles::offer(setting.graphics.vendor) {
            tracing::warn!("no OpenGL ES 3: the game is drawn without the graphics card, and has nothing in three dimensions");
        }
        *web_sys::kept().items.borrow_mut() =
            setting.saves.iter().map(|(name, data)| (format!("{KEPT}{name}"), String::from_utf8_lossy(data).into_owned())).collect();
        let wake = Arc::new(Wake::new().map_err(|e| e.to_string())?);
        let waker = Waker::from(wake.clone());
        web_sys::set_waker(waker.clone());
        let playing = Arc::new(AtomicBool::new(true));
        let mixer = web_sys::mixer();
        sound_thread(setting.sound, playing.clone(), move |buffer| mixer.lock().unwrap_or_else(|e| e.into_inner()).mix(buffer));

        let parameters = url::form_urlencoded::parse(start.variables.as_bytes()).into_owned().collect();
        let (address, base, movie) = (place.movie.clone(), place.base.clone(), movie.to_vec());
        let files = move |url: &url::Url| {
            if url.path() == place.movie.path() && url.origin() == place.movie.origin() {
                return Some(movie.clone());
            }
            let found = place.find(url).and_then(|path| crate::common::read_file(&path, crate::movie::MOST).ok());
            tracing::info!("the game loads {}: {}", short(url.as_str()), if found.is_some() { "from its folder" } else { "not there" });
            found
        };
        let load = || {
            let read = |width: u32, height: u32| {
                tracing::info!("movie: Shockwave, {width}x{height}");
                tell(FromPlayer::Ready { width: width.max(1), height: height.max(1) });
            };
            host::start(&address, &base, parameters, Box::new(files), Box::new(read));
            while host::movie().is_none() {
                go_on(&wake, &waker);
                assert!(!host::has_failed(), "the movie can't be read");
                if host::movie().is_none() {
                    wait(None, Some(&wake), Duration::from_millis(100));
                }
            }
        };
        // Its reader gives up on a damaged file with a panic, in many places
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(load)).map_err(|_| "the file is damaged, or of a kind that isn't known")?;
        host::movie().unwrap_or(Ok(()))?;
        let size = host::stage();
        Ok(Self {
            size,
            shown: (start.width.max(1), start.height.max(1)),
            pictures: setting.pictures,
            playing,
            saves: setting.saves,
            pointer: (-1.0, -1.0),
            pointer_is: Pointer::Named(String::new()),
            cursor: Cursor::Arrow,
            typing: false,
            waiting: None,
            down: HashMap::new(),
            wake,
            waker,
        })
    }

    fn point(&mut self, x: f32, y: f32) -> (f64, f64) {
        let at = |x: f32, shown: u32, size: u32| (x as f64 * size as f64 / shown as f64).floor().clamp(-1.0, size as f64);
        self.pointer = (at(x, self.shown.0, self.size.0), at(y, self.shown.1, self.size.1));
        self.pointer
    }

    /// A page tells of a key and of what it types at once, and a window one after the other
    fn press(&mut self, letter: Option<char>) {
        let Some((key, _)) = self.waiting.take() else { return };
        let (code, name) = describe(&key, letter);
        self.down.insert(key.place, name.clone());
        vm_rust::key_down(name, code);
    }
}

impl Game for Shockwave {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn event(&mut self, event: &ToPlayer) {
        if !matches!(event, ToPlayer::Text(_)) {
            self.press(None);
        }
        match *event {
            ToPlayer::Size(width, height) => self.shown = (width.max(1), height.max(1)),
            ToPlayer::Key(key) if key.down => self.waiting = Some((key, Instant::now())),
            ToPlayer::Key(key) => {
                let (code, name) = describe(&key, None);
                vm_rust::key_up(self.down.remove(&key.place).unwrap_or(name), code);
            }
            ToPlayer::Text(letter) if self.waiting.is_some() => self.press(Some(letter)),
            ToPlayer::Text(letter) => {
                vm_rust::key_down(letter.to_string(), 0);
                vm_rust::key_up(letter.to_string(), 0);
            }
            ToPlayer::Pointer(x, y) => {
                let (x, y) = self.point(x, y);
                vm_rust::mouse_move(x, y);
            }
            ToPlayer::PointerLeft => self.pointer = (-1.0, -1.0),
            ToPlayer::Button { button, down, x, y, .. } => {
                let (x, y) = self.point(x, y);
                match (button, down) {
                    (1, true) => vm_rust::mouse_down(x, y),
                    (1, false) => vm_rust::mouse_up(x, y),
                    (3, true) => vm_rust::right_mouse_down(x, y),
                    (3, false) => vm_rust::right_mouse_up(x, y),
                    _ => {}
                }
            }
            ToPlayer::Pause(on) => self.playing.store(!on, Release),
            ToPlayer::Focus(false) => {
                for (place, name) in std::mem::take(&mut self.down) {
                    vm_rust::key_up(name, describe(&Key { down: false, place, code: 0, modifiers: 0 }, None).0);
                }
            }
            ToPlayer::Item(crate::flash::ASK) => tell(FromPlayer::Items(vec![])),
            _ => {}
        }
    }

    fn tick(&mut self, _: Duration) {
        if self.waiting.is_some_and(|(_, since)| since.elapsed() >= LETTER) {
            self.press(None);
        }
        // Its own clock is the computer's
        go_on(&self.wake, &self.waker);
        assert!(!host::has_failed(), "the player of Shockwave movies can't go on");
        let typing = host::typing();
        if typing != self.typing {
            self.typing = typing;
            tell(FromPlayer::Typing(typing));
        }
    }

    fn rest(&self, _: Duration) -> Duration {
        let letter = self.waiting.map_or(Duration::MAX, |(_, since)| LETTER.saturating_sub(since.elapsed()));
        host::rest().min(letter)
    }

    fn wake(&self) -> Option<&Wake> {
        Some(&self.wake)
    }

    fn draw(&mut self, all: bool) -> bool {
        let Some(mut frame) = host::draw(all) else { return false };
        let (width, height) = (frame.width, frame.height);
        if width > MOST_WIDTH || height > MOST_HEIGHT {
            return false;
        }
        self.size = (width, height);
        let cursor = match &frame.pointer {
            Pointer::Named(name) => match name.as_str() {
                "none" => Cursor::Hidden,
                "pointer" => Cursor::Hand,
                "text" => Cursor::Text,
                "grab" | "grabbing" => Cursor::Grab,
                _ => Cursor::Arrow,
            },
            Pointer::Picture { width: w, pixels, x, y } => {
                let (left, top) = (self.pointer.0 as i32 - x, self.pointer.1 as i32 - y);
                for (at, from) in pixels.chunks_exact(4).enumerate().filter(|(_, p)| p[3] > 127 && self.pointer.0 >= 0.0) {
                    let (x, y) = (left + (at as u32 % w) as i32, top + (at as u32 / w) as i32);
                    if (0..width as i32).contains(&x) && (0..height as i32).contains(&y) {
                        let to = (y as usize * width as usize + x as usize) * 4;
                        frame.pixels[to..to + 4].copy_from_slice(from);
                    }
                }
                Cursor::Hidden
            }
        };
        self.pointer_is = frame.pointer;
        if cursor != self.cursor {
            self.cursor = cursor;
            tell(FromPlayer::Cursor(cursor));
        }
        for pixel in frame.pixels.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
        let mut pictures = self.pictures.lock().unwrap();
        // The stage is drawn many times a second, also while nothing on it moves
        if !pictures.same(width, height, |old| old == frame.pixels) {
            pictures.put(width, height, |out| out.copy_from_slice(&frame.pixels));
        }
        true
    }

    fn save(&mut self) {
        let kept = web_sys::kept();
        if !kept.changed.replace(false) {
            return;
        }
        for (name, value) in kept.items.borrow().iter() {
            let Some(name) = name.strip_prefix(KEPT) else { continue };
            if self.saves.get(name).is_some_and(|old| old == value.as_bytes()) || value.len() as u64 > crate::saves::MOST {
                continue;
            }
            if crate::saves::file_name(name).is_some() {
                send_save(name, value.as_bytes());
                self.saves.insert(name.to_owned(), value.clone().into_bytes());
            }
        }
    }

    fn over(&self) -> bool {
        host::has_quit()
    }
}

/// A key's number and name as a page is told of them
fn describe(key: &Key, letter: Option<char>) -> (u16, String) {
    const FROM_45: [u16; 12] = [189, 187, 219, 221, 220, 220, 186, 222, 192, 188, 190, 191];
    const PAD: [u16; 16] = [111, 106, 109, 107, 13, 97, 98, 99, 100, 101, 102, 103, 104, 105, 96, 110];
    let digits = key.modifiers & crate::keys::NUM_LOCK != 0;
    let (code, name) = match key.place {
        n @ 4..=29 => (n - 4 + 65, ""),
        39 => (48, ""),
        n @ 30..=38 => (n - 30 + 49, ""),
        40 | 88 => (13, "Enter"),
        41 => (27, "Escape"),
        42 => (8, "Backspace"),
        43 => (9, "Tab"),
        44 => (32, " "),
        n @ 45..=56 => (FROM_45[n as usize - 45], ""),
        57 => (20, "CapsLock"),
        n @ 58..=69 => (n - 58 + 112, ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"][n as usize - 58]),
        73 => (45, "Insert"),
        74 => (36, "Home"),
        75 => (33, "PageUp"),
        76 => (46, "Delete"),
        77 => (35, "End"),
        78 => (34, "PageDown"),
        79 => (39, "ArrowRight"),
        80 => (37, "ArrowLeft"),
        81 => (40, "ArrowDown"),
        82 => (38, "ArrowUp"),
        83 => (144, "NumLock"),
        // the number pad without Num Lock
        89 if !digits => (35, "End"),
        90 if !digits => (40, "ArrowDown"),
        91 if !digits => (34, "PageDown"),
        92 if !digits => (37, "ArrowLeft"),
        94 if !digits => (39, "ArrowRight"),
        95 if !digits => (36, "Home"),
        96 if !digits => (38, "ArrowUp"),
        97 if !digits => (33, "PageUp"),
        98 if !digits => (45, "Insert"),
        99 if !digits => (46, "Delete"),
        n @ 84..=99 => (PAD[n as usize - 84], ["/", "*", "-", "+", "Enter", "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "."][n as usize - 84]),
        224 | 228 => (17, "Control"),
        225 | 229 => (16, "Shift"),
        226 | 230 => (18, "Alt"),
        227 | 231 => (91, "Meta"),
        _ => (0, "Unidentified"),
    };
    if !name.is_empty() {
        return (code, name.to_owned());
    }
    let own = char::from_u32(key.code).filter(|c| key.code < 1 << 29 && !c.is_control());
    let own = own.map(|c| if key.modifiers & SHIFT != 0 { c.to_uppercase().next().unwrap_or(c) } else { c });
    (code, letter.or(own).map_or("Unidentified".into(), String::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_as_a_page_is_told() {
        let key = |place, code, modifiers| describe(&Key { down: true, place, code, modifiers }, None);
        assert_eq!(key(4, 'a' as u32, 0), (65, "a".into()));
        assert_eq!(key(4, 'a' as u32, 1), (65, "A".into()));
        assert_eq!(key(39, '0' as u32, 0), (48, "0".into()));
        assert_eq!(key(82, 1 << 30 | 82, 0), (38, "ArrowUp".into()));
        assert_eq!(key(92, 0, 0), (37, "ArrowLeft".into()));
        assert_eq!(key(92, 0, crate::keys::NUM_LOCK), (100, "4".into()));
        for place in 0..=300 {
            key(place, u32::MAX, 0);
            key(place, 0, crate::keys::NUM_LOCK);
        }
    }
}
