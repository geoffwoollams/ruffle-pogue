//! The window's process: the window with the menu and the title bar, the sound, the controllers and the saves. It shows what
//! the player's process draws, tells it what the player does, and never reads the game's file itself.

use sdl3_sys::everything::*;
use std::collections::BTreeSet;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};
use std::time::{Duration, Instant};

use crate::child::{self, Child, Next};
use crate::common::{self, Problem, data_folder, log, problem};
use crate::input::{Input, c, sdl_error, text};
use crate::keys;
use crate::overlay::{self, *};
use crate::player::Start;
use crate::saves::{Opened, Saves};
use crate::script::Script;
use crate::settings::{self, Press};
use crate::watch::{self, Desk};
use crate::wire::{Bell, Cursor, FromPlayer, Key, SOUND_RATE, Sound, ToPlayer, Trouble, plain};
use crate::{flash, inside, movie};

pub struct Launch {
    pub path: PathBuf,
    pub title: String,
    pub windowed: bool,
    pub input: Input,
}

const POINTER_IDLE: Duration = Duration::from_secs(3);
const FIRST_ITEM: u32 = 100;

static WAKE: AtomicU32 = AtomicU32::new(0);
static WOKEN: AtomicBool = AtomicBool::new(false);

type LibdecorDispatch = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;

unsafe extern "C" {
    /// SDL's own pointer to the function in libdecor, which draws the window's frame where the desktop doesn't. None without libdecor
    static mut WAYLAND_libdecor_dispatch: Option<LibdecorDispatch>;
}
static LIBDECOR_DISPATCH: OnceLock<LibdecorDispatch> = OnceLock::new();

/// SDL waits here for the window's first event without a time limit. When SDL's thread for the pointer has read that event
/// already, libdecor handles it and then waits for another, which doesn't come. SDL looks again each time this returns.
unsafe extern "C" fn dispatch_libdecor(context: *mut c_void, timeout: c_int) -> c_int {
    let Some(dispatch) = LIBDECOR_DISPATCH.get() else { return -1 };
    unsafe { dispatch(context, if timeout < 0 { 50 } else { timeout }) }
}

/// Once, after SDL has begun and before there is a window.
unsafe fn limit_libdecor() {
    unsafe {
        if let Some(dispatch) = WAYLAND_libdecor_dispatch
            && LIBDECOR_DISPATCH.set(dispatch).is_ok()
        {
            WAYLAND_libdecor_dispatch = Some(dispatch_libdecor);
        }
    }
}

/// From another thread: there is something to read, or it is told to end
fn wake() {
    // (nothing waits before SDL has begun)
    if WAKE.load(SeqCst) == 0 {
        return;
    }
    if !WOKEN.swap(true, SeqCst) {
        unsafe {
            let mut event = SDL_Event { r#type: WAKE.load(SeqCst) };
            SDL_PushEvent(&mut event);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

struct Speaker {
    stream: *mut SDL_AudioStream,
    // in a box, as the callback has its address
    _source: Box<(Sound, i32)>,
}

unsafe extern "C" fn fill(source: *mut c_void, stream: *mut SDL_AudioStream, needed: c_int, _: c_int) {
    let (sound, bell) = unsafe { &mut *source.cast::<(Sound, i32)>() };
    let mut left = (needed.max(0) as usize).div_ceil(8);
    let mut buffer = [0f32; 1024];
    while left > 0 {
        let frames = left.min(buffer.len() / 2);
        buffer.fill(0.0);
        sound.play(&mut buffer[..frames * 2]);
        unsafe { SDL_PutAudioStreamData(stream, buffer.as_ptr().cast(), frames as c_int * 8) };
        left -= frames;
    }
    Bell(*bell).ring();
}

impl Speaker {
    fn open(child: &Child) -> Option<Speaker> {
        let mut source = Box::new((child.shared.sound(), child.bell()));
        let spec = SDL_AudioSpec { format: SDL_AUDIO_F32, channels: 2, freq: SOUND_RATE as c_int };
        let mut open = || unsafe {
            if !SDL_InitSubSystem(SDL_INIT_AUDIO) {
                return null_mut();
            }
            let stream = SDL_OpenAudioDeviceStream(SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK, &spec, Some(fill), (&raw mut *source).cast());
            if stream.is_null() {
                let error = SDL_GetError();
                let error = CStr::from_ptr(error).to_owned();
                SDL_QuitSubSystem(SDL_INIT_AUDIO);
                SDL_SetError(c"%s".as_ptr(), error.as_ptr());
            }
            stream
        };
        let mut stream = open();
        if stream.is_null() {
            log(format!("warning no sound: {}", sdl_error()));
            // One that nobody hears takes the time that a real one would: a game can wait for the end of a sound
            unsafe { SDL_SetHintWithPriority(SDL_HINT_AUDIO_DRIVER, c"dummy".as_ptr(), SDL_HINT_OVERRIDE) };
            stream = open();
        }
        (!stream.is_null()).then_some(Speaker { stream, _source: source })
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        unsafe { SDL_DestroyAudioStream(self.stream) };
    }
}

fn stored_volume() -> i32 {
    let chosen = settings::get("volume");
    if chosen != "last" {
        return chosen.parse().unwrap_or(100);
    }
    let kept = common::read_file(&data_folder().join("volume"), 8).unwrap_or_default();
    String::from_utf8_lossy(&kept).trim().parse().unwrap_or(100).clamp(0, 100)
}

struct Window {
    name: String,
    window: *mut SDL_Window,
    renderer: *mut SDL_Renderer,
    picture: *mut SDL_Texture,
    picture_size: (u32, u32),
    layers: [(*mut SDL_Texture, u32); 3],
    layers_seen: Vec<(i32, i32, i32, i32, i32, u32, u32)>,
    pointer_picture: *mut SDL_Texture,
    cursors: [*mut SDL_Cursor; 5],
    overlay: *mut Overlay,
    helper: *mut Helper,
    desk: Desk,
    child: Child,
    saves: Arc<Mutex<Saves>>,
    speaker: Option<Speaker>,
    input: Input,
    script: Option<Script>,
    /// For tests: the driver doesn't come back from the next picture
    hang: bool,

    /// the game's own size, and what the player was told to draw
    size: (u32, u32),
    asked: (u32, u32),
    ready: Option<Instant>,
    running: bool,
    outcome: Result<(), Problem>,
    paused: bool,
    dirty: bool,
    /// Nobody can see the window: there is nothing to draw. And a picture that came meanwhile
    unseen: bool,
    late: bool,
    /// It has to be drawn once all the same: it has another size, which a desktop may show small
    exposed: bool,

    /// keys and mouse buttons of the keyboard and mouse themselves, and of the controllers
    typed: BTreeSet<Press>,
    padded: BTreeSet<Press>,
    /// a controller's key that is held repeats, as one of the keyboard's does
    repeat: Option<(u16, Instant)>,
    cursor: Cursor,
    /// where the pointer is in the picture, 0 to 1 each way, and whether a stick moved it there
    pointer: (f32, f32),
    pointer_drawn: bool,
    pointer_at: Instant,
    pointer_hidden: bool,
    pointer_left: bool,
    clicked: Option<(Instant, u8)>,
    last_turn: Instant,

    /// since when, how many pictures came, and how many a second there were before
    fps: (Instant, u32, u32),
    /// how many pictures were the same as the one before, up to that time
    repeated: u32,
    /// how many were not, in all
    shown: u64,
    memory_at: Instant,
    items: usize,
    /// Chosen, and not yet kept for the next time
    new_volume: Option<i32>,
}

fn pictures_size(area: Rect, size: (u32, u32)) -> Rect {
    let aspect = size.0 as f32 / size.1 as f32;
    let scale = settings::get("scale");
    let (w, h) = if scale == "stretch" {
        (area.w, area.h)
    } else if scale == "exact" && size.0 as f32 <= area.w && size.1 as f32 <= area.h {
        // As it was made, or twice that, and so on, where the display is far finer
        let times = (area.w / size.0 as f32).min(area.h / size.1 as f32).floor();
        let times = if times >= 3.0 { (times / 1.5).floor() } else { 1.0 };
        (size.0 as f32 * times, size.1 as f32 * times)
    } else if area.w / area.h > aspect {
        ((area.h * aspect).round(), area.h)
    } else {
        (area.w, (area.w / aspect).round())
    };
    let (w, h) = (w.max(1.0), h.max(1.0));
    Rect { x: area.x + ((area.w - w) / 2.0).floor(), y: area.y + ((area.h - h) / 2.0).floor(), w, h }
}

const POINTER: [&str; 17] = [
    "#           ", "##          ", "#o#         ", "#oo#        ", "#ooo#       ", "#oooo#      ", "#ooooo#     ", "#oooooo#    ", "#ooooooo#   ",
    "#oooooooo#  ", "#ooooo##### ", "#oo#oo#     ", "#o# #oo#    ", "##  #oo#    ", "#    #oo#   ", "     #oo#   ", "      ##    ",
];

impl Window {
    fn area(&self) -> Rect {
        let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
        unsafe { pogue_overlay_picture_rect(self.overlay, &mut x, &mut y, &mut w, &mut h) };
        Rect { x: x as f32, y: y as f32, w: w.max(1) as f32, h: h.max(1) as f32 }
    }

    fn place(&self) -> Rect {
        pictures_size(self.area(), self.size)
    }

    fn tell_size(&mut self) {
        let place = self.place();
        let size = (place.w as u32, place.h as u32);
        if size != self.asked {
            self.asked = size;
            self.child.tell(ToPlayer::Size(size.0, size.1));
            self.dirty = true;
        }
    }

    fn saves(&self) -> MutexGuard<'_, Saves> {
        self.saves.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn menu_open(&self) -> bool {
        unsafe { pogue_overlay_has_input(self.overlay) }
    }

    fn fail(&mut self, code: &'static str, message: impl Into<String>) {
        if self.outcome.is_ok() {
            self.outcome = Err(problem(code, message));
        }
        self.running = false;
    }

    // ---- from the player

    fn message(&mut self, message: FromPlayer) {
        match message {
            FromPlayer::Ready { width, height } => {
                self.size = (width, height);
                self.ready.get_or_insert_with(Instant::now);
                log(format!("ready: {width}x{height}"));
                self.tell_size();
            }
            FromPlayer::Picture if self.unseen => self.late = true,
            FromPlayer::Picture => self.take_picture(),
            FromPlayer::Cursor(cursor) => {
                self.cursor = cursor;
                self.show_cursor();
                self.dirty |= self.pointer_drawn;
            }
            FromPlayer::Typing(on) => unsafe {
                if on { SDL_StartTextInput(self.window) } else { SDL_StopTextInput(self.window) };
            },
            FromPlayer::Items(items) => self.show_items(&items),
            FromPlayer::Save { .. } | FromPlayer::SaveMore(_) | FromPlayer::SaveGone(_) => self.saves().take(message),
            FromPlayer::Trouble(trouble, text) => {
                let code = match trouble {
                    Trouble::NotConfined => "not-confined",
                    Trouble::NoGraphics => "no-graphics",
                    Trouble::NotAMovie => "not-a-movie",
                    Trouble::Damaged => "damaged",
                    Trouble::Unreadable => "missing",
                    Trouble::Memory => "out-of-memory",
                    Trouble::Failed => "crashed",
                };
                self.fail(code, if text.is_empty() { "the game wants more memory than it may have".into() } else { text });
            }
            FromPlayer::Ended => self.running = false,
        }
    }

    fn take_picture(&mut self) {
        self.late = false;
        if let Some((width, height, pixels)) = self.child.shared.take() {
            self.fps.1 += 1;
            self.shown += 1;
            self.upload(width, height, pixels);
            self.dirty = true;
        }
    }

    /// The desktop says so of a window that is minimised, on another desktop or behind others. (Another program's window that this
    /// one is in says nothing.) Whether it is minimised isn't asked, as Wayland doesn't say when it no longer is.
    fn look_if_seen(&mut self) {
        self.unseen = unsafe { SDL_GetWindowFlags(self.window) } & SDL_WINDOW_OCCLUDED != 0 && inside::parent().is_none();
        if self.late && self.seen() {
            self.take_picture();
        }
    }

    fn seen(&self) -> bool {
        !self.unseen || self.exposed
    }

    fn upload(&mut self, width: u32, height: u32, pixels: *const u8) {
        unsafe {
            if self.picture_size != (width, height) || self.picture.is_null() {
                if !self.picture.is_null() {
                    SDL_DestroyTexture(self.picture);
                }
                self.picture = SDL_CreateTexture(self.renderer, SDL_PIXELFORMAT_RGBA32, SDL_TEXTUREACCESS_STREAMING, width as c_int, height as c_int);
                SDL_SetTextureBlendMode(self.picture, SDL_BLENDMODE_NONE);
                self.picture_size = (width, height);
            }
            let picture = self.picture;
            self.desk.away(|| SDL_UpdateTexture(picture, null(), pixels.cast(), width as c_int * 4));
        }
    }

    fn show_items(&mut self, items: &[String]) {
        for old in items.len()..self.items {
            unsafe { pogue_overlay_remove_item(self.overlay, FIRST_ITEM + old as u32) };
        }
        for (i, name) in items.iter().enumerate() {
            let name = c(name);
            let item = Item { id: FIRST_ITEM + i as u32, text: name.as_ptr(), detail: null(), choices: null(), choice_count: 0, chosen: -1, disabled: false };
            unsafe { pogue_overlay_set_item(self.overlay, &item) };
        }
        self.items = items.len();
    }

    // ---- to the player

    fn change(&mut self, press: Press, down: bool) {
        match press {
            Press::Nothing => {}
            Press::Key(place) => self.child.tell(ToPlayer::Key(keys::press(place, down))),
            Press::Mouse(button) => self.button(button, down),
        }
    }

    fn button(&mut self, button: u8, down: bool) {
        let (x, y) = self.pointer_in_picture();
        let mut clicks = 1;
        if button == 1 && down {
            clicks = match self.clicked {
                Some((at, count)) if at.elapsed() < Duration::from_millis(500) => count.saturating_add(1),
                _ => 1,
            };
            self.clicked = Some((Instant::now(), clicks));
        }
        self.child.tell(ToPlayer::Button { button, down, x, y, clicks });
    }

    fn pointer_in_picture(&self) -> (f32, f32) {
        (self.pointer.0 * self.asked.0 as f32, self.pointer.1 * self.asked.1 as f32)
    }

    fn move_pointer(&mut self, x: f32, y: f32) {
        if (x, y) != self.pointer {
            self.pointer = (x, y);
            self.clicked = None;
        }
        self.pointer_at = Instant::now();
        let outside = !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y);
        if outside && !self.typed.iter().any(|p| matches!(p, Press::Mouse(_))) {
            if !self.pointer_left {
                self.pointer_left = true;
                self.child.tell(ToPlayer::PointerLeft);
            }
        } else {
            self.pointer_left = false;
            let (x, y) = self.pointer_in_picture();
            self.child.tell(ToPlayer::Pointer(x, y));
        }
        self.show_cursor();
    }

    fn let_go(&mut self) {
        let held: BTreeSet<Press> = self.typed.union(&self.padded).copied().collect();
        self.typed.clear();
        self.padded.clear();
        self.repeat = None;
        for press in held {
            self.change(press, false);
        }
    }

    /// What the controllers hold, after any change of theirs
    fn pads(&mut self) {
        let now = if self.menu_open() { BTreeSet::new() } else { self.input.held() };
        if now == self.padded {
            return;
        }
        let before = std::mem::replace(&mut self.padded, now.clone());
        for press in before.difference(&now).filter(|p| !self.typed.contains(p)).copied().collect::<Vec<_>>() {
            if matches!((press, self.repeat), (Press::Key(place), Some((repeated, _))) if place == repeated) {
                self.repeat = None;
            }
            self.change(press, false);
        }
        for press in now.difference(&before).filter(|p| !self.typed.contains(p)).copied().collect::<Vec<_>>() {
            if let Press::Key(place) = press {
                self.repeat = Some((place, Instant::now() + Duration::from_millis(500)));
            }
            self.change(press, true);
        }
    }

    fn sticks_point(&mut self, time: f32) -> bool {
        let (x, y) = if self.menu_open() || self.paused { (0.0, 0.0) } else { self.input.pointer() };
        if (x, y) != (0.0, 0.0) {
            let place = self.place();
            let aspect = place.h / place.w;
            let from = if self.pointer_left { (0.5, 0.5) } else { self.pointer };
            self.pointer_drawn = true;
            self.move_pointer((from.0 + x * aspect * time).clamp(0.0, 0.999), (from.1 + y * time).clamp(0.0, 0.999));
            self.dirty = true;
            return true;
        }
        false
    }

    fn show_cursor(&mut self) {
        let hidden = !self.menu_open() && (self.pointer_drawn || self.pointer_at.elapsed() > POINTER_IDLE || (self.cursor == Cursor::Hidden && !self.pointer_left));
        unsafe {
            if hidden != self.pointer_hidden {
                if hidden { SDL_HideCursor() } else { SDL_ShowCursor() };
                self.pointer_hidden = hidden;
            }
            if !hidden && !self.menu_open() && !self.pointer_left {
                SDL_SetCursor(self.cursors[self.cursor as usize]);
            }
        }
    }

    // ---- events

    fn event(&mut self, event: &SDL_Event) {
        let kind = SDL_EventType(unsafe { event.r#type } as _);
        if kind.0 as u32 == WAKE.load(SeqCst) {
            return;
        }
        // Controllers come and go whether or not the menu is open
        let plugged = matches!(kind, SDL_EVENT_GAMEPAD_ADDED | SDL_EVENT_GAMEPAD_REMOVED);
        if plugged {
            self.input.event(event);
        }
        if !self.input.ours(event) {
            return;
        }
        if kind == SDL_EVENT_MOUSE_MOTION && self.pointer_drawn {
            self.pointer_drawn = false;
            self.dirty = true;
        }
        if kind == SDL_EVENT_KEY_DOWN {
            let key = unsafe { event.key };
            if key.scancode == SDL_SCANCODE_F11 || (key.scancode == SDL_SCANCODE_RETURN && key.r#mod & SDL_KMOD_ALT != 0) {
                if !key.repeat && inside::parent().is_none() {
                    unsafe { SDL_SetWindowFullscreen(self.window, SDL_GetWindowFlags(self.window) & SDL_WINDOW_FULLSCREEN == 0) };
                }
                return;
            }
        }
        let taken = unsafe { pogue_overlay_sdl3_event(self.helper, event) };
        self.exposed |= kind == SDL_EVENT_WINDOW_EXPOSED;
        match kind {
            SDL_EVENT_WINDOW_EXPOSED | SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED | SDL_EVENT_WINDOW_RESIZED | SDL_EVENT_RENDER_TARGETS_RESET => self.dirty = true,
            SDL_EVENT_WINDOW_FOCUS_LOST => {
                self.let_go();
                self.child.tell(ToPlayer::Focus(false));
            }
            SDL_EVENT_WINDOW_FOCUS_GAINED => self.child.tell(ToPlayer::Focus(true)),
            _ => {}
        }
        if taken {
            // The pointer is over the bar
            if kind == SDL_EVENT_MOUSE_MOTION {
                self.pointer_at = Instant::now();
                if !self.pointer_left {
                    self.pointer_left = true;
                    self.child.tell(ToPlayer::PointerLeft);
                }
                self.show_cursor();
            }
            return;
        }
        match kind {
            SDL_EVENT_QUIT | SDL_EVENT_WINDOW_CLOSE_REQUESTED => self.running = false,
            SDL_EVENT_KEY_DOWN | SDL_EVENT_KEY_UP => {
                let key = unsafe { event.key };
                let press = Press::Key(key.scancode.0 as u16);
                if key.down {
                    self.typed.insert(press);
                } else if !self.typed.remove(&press) || self.padded.contains(&press) {
                    return;
                }
                let code = unsafe { SDL_GetKeyFromScancode(key.scancode, key.r#mod, false) };
                self.child.tell(ToPlayer::Key(Key { down: key.down, place: key.scancode.0 as u16, code: code.0 as u32, modifiers: key.r#mod.0 as u16 }));
            }
            SDL_EVENT_TEXT_INPUT => {
                for letter in text(unsafe { event.text.text }).chars() {
                    self.child.tell(ToPlayer::Text(letter));
                }
            }
            SDL_EVENT_MOUSE_MOTION => {
                let motion = unsafe { event.motion };
                self.mouse(motion.x, motion.y);
            }
            SDL_EVENT_WINDOW_MOUSE_LEAVE => {
                self.pointer_left = true;
                self.child.tell(ToPlayer::PointerLeft);
            }
            SDL_EVENT_MOUSE_BUTTON_DOWN | SDL_EVENT_MOUSE_BUTTON_UP => {
                let button = unsafe { event.button };
                let press = Press::Mouse(button.button);
                self.mouse(button.x, button.y);
                if button.down {
                    if self.pointer_left {
                        return;
                    }
                    self.typed.insert(press);
                } else if !self.typed.remove(&press) || self.padded.contains(&press) {
                    return;
                }
                self.button(button.button, button.down);
            }
            SDL_EVENT_MOUSE_WHEEL => self.child.tell(ToPlayer::Wheel(unsafe { event.wheel.y })),
            _ if !plugged => {
                self.input.event(event);
                self.pads();
            }
            _ => self.pads(),
        }
    }

    fn mouse(&mut self, x: f32, y: f32) {
        let density = unsafe { SDL_GetWindowPixelDensity(self.window) };
        let place = self.place();
        self.move_pointer((x * density - place.x) / place.w, (y * density - place.y) / place.h);
    }

    fn actions(&mut self) {
        let mut action = Action::default();
        while unsafe { pogue_overlay_sdl3_next_action(self.helper, &mut action) } {
            match action.kind {
                MENU_OPENED => {
                    self.let_go();
                    self.input.let_go();
                    self.child.tell(ToPlayer::Item(flash::ASK));
                    self.show_cursor();
                }
                MENU_CLOSED => {
                    self.keep_volume();
                    self.input.take_up();
                    self.pointer_at = Instant::now();
                    self.show_cursor();
                }
                SET_PAUSED => {
                    self.paused = action.a != 0;
                    self.child.tell(ToPlayer::Pause(self.paused));
                    if let Some(speaker) = &self.speaker {
                        unsafe { if self.paused { SDL_PauseAudioStreamDevice(speaker.stream) } else { SDL_ResumeAudioStreamDevice(speaker.stream) } };
                    }
                }
                SET_VOLUME => {
                    self.set_volume(action.a);
                    self.new_volume = Some(action.a);
                }
                SCREENSHOT => {
                    let worked = self.screenshot();
                    unsafe { pogue_overlay_screenshot_result(self.overlay, worked) };
                }
                HOST_ITEM if action.a as u32 >= FIRST_ITEM => {
                    self.child.tell(ToPlayer::Item((action.a as u32 - FIRST_ITEM) as u8));
                    unsafe { pogue_overlay_close(self.overlay) };
                }
                overlay::QUIT => self.running = false,
                _ => {}
            }
        }
    }

    /// Once it is chosen, and not for each step on the way there
    fn keep_volume(&mut self) {
        if let Some(volume) = self.new_volume.take()
            && settings::get("volume") == "last"
        {
            self.saves().keep(data_folder().join("volume"), volume.to_string().into_bytes());
        }
    }

    fn set_volume(&self, percent: i32) {
        if let Some(speaker) = &self.speaker {
            let part = percent.clamp(0, 100) as f32 / 100.0;
            unsafe { SDL_SetAudioStreamGain(speaker.stream, part * part) };
        }
    }

    // ---- pictures

    fn save_picture(&self, path: &Path) -> bool {
        let Some((width, height, pixels)) = self.child.shared.last() else { return false };
        unsafe {
            // (SDL only reads it)
            let surface = SDL_CreateSurfaceFrom(width as c_int, height as c_int, SDL_PIXELFORMAT_RGBX32, pixels.cast_mut().cast(), width as c_int * 4);
            save_surface(surface, path)
        }
    }

    fn screenshot(&mut self) -> bool {
        if self.late {
            self.take_picture();
        }
        let folder = [SDL_FOLDER_SCREENSHOTS, SDL_FOLDER_PICTURES].iter().map(|f| text(unsafe { SDL_GetUserFolder(*f) })).find(|f| !f.is_empty());
        let folder = folder.map_or_else(|| data_folder().join("screenshots"), PathBuf::from);
        let _ = std::fs::create_dir_all(&folder);
        let time = unsafe {
            let (now, mut parts) = (libc::time(null_mut()), std::mem::zeroed());
            libc::localtime_r(&now, &mut parts);
            let mut out = [0 as c_char; 40];
            libc::strftime(out.as_mut_ptr(), out.len(), c"%Y-%m-%d %H-%M-%S".as_ptr(), &parts);
            CStr::from_ptr(out.as_ptr()).to_string_lossy().into_owned()
        };
        let mut name: String = plain(&self.name, 60).replace('/', "_");
        if name.is_empty() || name.starts_with('.') {
            name.insert_str(0, "Game");
        }
        let mut path = folder.join(format!("{name} {time}.png"));
        for i in 2..100 {
            if !path.exists() {
                break;
            }
            path = folder.join(format!("{name} {time} {i}.png"));
        }
        let worked = self.save_picture(&path);
        log(if worked { "screenshot saved".to_owned() } else { format!("error screenshot: {}", sdl_error()) });
        worked
    }

    fn update_layers(&mut self) -> Vec<Layer> {
        let mut layers: [Layer; 3] = unsafe { std::mem::zeroed() };
        let count = unsafe { pogue_overlay_layers(self.overlay, layers.as_mut_ptr()) }.clamp(0, 3) as usize;
        let layers: Vec<Layer> = layers.into_iter().take(count).collect();
        for layer in &layers {
            let Some((texture, generation)) = self.layers.get_mut(layer.id as usize) else { continue };
            let mut changed = SDL_Rect { x: layer.changed_x, y: layer.changed_y, w: layer.changed_width, h: layer.changed_height };
            unsafe {
                if texture.is_null() || *generation != layer.generation {
                    if !texture.is_null() {
                        SDL_DestroyTexture(*texture);
                    }
                    *texture = SDL_CreateTexture(self.renderer, SDL_PIXELFORMAT_ARGB8888, SDL_TEXTUREACCESS_STATIC, layer.pixel_width, layer.pixel_height);
                    SDL_SetTextureBlendMode(*texture, SDL_BLENDMODE_BLEND_PREMULTIPLIED);
                    *generation = layer.generation;
                    changed = SDL_Rect { x: 0, y: 0, w: layer.pixel_width, h: layer.pixel_height };
                }
                if changed.w > 0 && changed.h > 0 {
                    let from = layer.pixels.add((changed.y * layer.pixel_width + changed.x) as usize);
                    SDL_UpdateTexture(*texture, &changed, from.cast(), layer.pixel_width * 4);
                    self.dirty = true;
                }
            }
        }
        let seen: Vec<_> = layers.iter().map(|l| (l.id, l.x, l.y, l.width, l.height, l.generation, l.opacity.to_bits())).collect();
        if seen != self.layers_seen {
            self.layers_seen = seen;
            self.dirty = true;
        }
        layers
    }

    fn draw(&mut self, layers: &[Layer], keep: Option<&Path>) {
        unsafe {
            let renderer = self.renderer;
            SDL_SetRenderDrawColor(renderer, 0, 0, 0, 255);
            SDL_RenderClear(renderer);
            let place = self.place();
            let to = |r: Rect| SDL_FRect { x: r.x, y: r.y, w: r.w, h: r.h };
            if !self.picture.is_null() {
                SDL_RenderTexture(renderer, self.picture, null(), &to(place));
            }
            if settings::on("show_fps") {
                self.draw_number(self.fps.2);
            }
            if self.pointer_drawn && self.cursor != Cursor::Hidden && !self.menu_open() {
                let dot = (place.h / 400.0).clamp(1.0, 6.0);
                let at = Rect { x: place.x + self.pointer.0 * place.w, y: place.y + self.pointer.1 * place.h, w: 12.0 * dot, h: 17.0 * dot };
                SDL_RenderTexture(renderer, self.pointer_picture, null(), &to(at));
            }
            for layer in layers {
                let Some((texture, _)) = self.layers.get(layer.id as usize) else { continue };
                SDL_SetTextureColorModFloat(*texture, layer.opacity, layer.opacity, layer.opacity);
                SDL_SetTextureAlphaModFloat(*texture, layer.opacity);
                let at = SDL_FRect { x: layer.x as f32, y: layer.y as f32, w: layer.width as f32, h: layer.height as f32 };
                SDL_RenderTexture(renderer, *texture, null(), &at);
            }
            if let Some(path) = keep {
                save_surface(SDL_RenderReadPixels(renderer, null()), path);
            }
            let hang = std::mem::take(&mut self.hang);
            self.desk.away(|| {
                if hang {
                    log("hang: draw");
                    loop {
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
                SDL_RenderPresent(renderer)
            });
        }
        (self.dirty, self.exposed) = (false, false);
    }

    fn draw_number(&self, number: u32) {
        // Three by five dots each, a bit for each dot from the top left
        const DIGITS: [u16; 10] = [0x7B6F, 0x2C97, 0x73E7, 0x73CF, 0x5BC9, 0x79CF, 0x79EF, 0x7249, 0x7BEF, 0x7BCF];
        let area = self.area();
        let dot = (area.h / 180.0).floor().max(2.0);
        let digits: Vec<usize> = number.min(999).to_string().bytes().map(|b| (b - b'0') as usize).collect();
        let fill = |x: f32, y: f32, w: f32, h: f32, light: u8| unsafe {
            SDL_SetRenderDrawColor(self.renderer, light, light, light, 255);
            SDL_RenderFillRect(self.renderer, &SDL_FRect { x: area.x + x * dot, y: area.y + y * dot, w: w * dot, h: h * dot });
        };
        fill(1.0, 1.0, digits.len() as f32 * 4.0 + 1.0, 7.0, 0);
        for (i, digit) in digits.iter().enumerate() {
            for bit in (0..15).filter(|bit| DIGITS[*digit] >> (14 - bit) & 1 != 0) {
                fill((2 + i * 4 + bit % 3) as f32, (2 + bit / 3) as f32, 1.0, 1.0, 255);
            }
        }
    }

    // ---- for tests

    fn run_script(&mut self) {
        let (Some(ready), Some(script)) = (self.ready, self.script.as_mut()) else { return };
        // On a busy computer the first picture takes its time, and a game that hangs never gives one
        if script.began.is_none() && self.child.shared.last().is_none() && ready.elapsed() < Duration::from_secs(3) {
            return;
        }
        let turn = (script.began.get_or_insert_with(Instant::now).elapsed().as_secs_f64() * 60.0) as u64;
        loop {
            let Some(words) = self.script.as_mut().and_then(|s| s.next(turn)) else { return };
            let value = words.get(1).cloned().unwrap_or_default();
            let number = |at: usize| words.get(at).and_then(|w| w.parse::<f32>().ok()).unwrap_or(0.0);
            let push = |mut event: SDL_Event| unsafe {
                SDL_PushEvent(&mut event);
            };
            let window = unsafe { SDL_GetWindowID(self.window) };
            match words[0].as_str() {
                what @ ("keydown" | "keyup") => unsafe {
                    let mut event: SDL_Event = std::mem::zeroed();
                    let down = what == "keydown";
                    event.r#type = if down { SDL_EVENT_KEY_DOWN } else { SDL_EVENT_KEY_UP }.0 as u32;
                    event.key.windowID = window;
                    event.key.scancode = SDL_GetScancodeFromName(c(&value.replace('_', " ")).as_ptr());
                    event.key.down = down;
                    if words.get(3).is_some_and(|w| w == "shift") {
                        event.key.r#mod = SDL_KMOD_LSHIFT;
                    }
                    push(event);
                },
                "type" => {
                    for letter in value.chars() {
                        self.child.tell(ToPlayer::Text(letter));
                    }
                }
                // in the game's own measure
                what @ ("move" | "mousedown" | "mouseup") => unsafe {
                    let place = self.place();
                    let density = SDL_GetWindowPixelDensity(self.window);
                    let x = (place.x + number(1) / self.size.0 as f32 * place.w) / density;
                    let y = (place.y + number(2) / self.size.1 as f32 * place.h) / density;
                    let mut event: SDL_Event = std::mem::zeroed();
                    event.r#type = SDL_EVENT_MOUSE_MOTION.0 as u32;
                    event.motion.windowID = window;
                    (event.motion.x, event.motion.y) = (x, y);
                    push(event);
                    if what != "move" {
                        let down = what == "mousedown";
                        let mut event: SDL_Event = std::mem::zeroed();
                        event.r#type = if down { SDL_EVENT_MOUSE_BUTTON_DOWN } else { SDL_EVENT_MOUSE_BUTTON_UP }.0 as u32;
                        event.button.windowID = window;
                        event.button.button = if words.get(3).is_some_and(|w| w == "right") { 3 } else { 1 };
                        event.button.down = down;
                        event.button.clicks = 1;
                        (event.button.x, event.button.y) = (x, y);
                        push(event);
                    }
                },
                "shot" => {
                    if !self.save_picture(Path::new(&value)) {
                        log("error script: no picture");
                    }
                }
                "window" => {
                    let layers = self.update_layers();
                    self.draw(&layers, Some(Path::new(&value)));
                }
                "screenshot" => drop(self.screenshot()),
                "menu" => unsafe { pogue_overlay_open(self.overlay) },
                "size" => unsafe {
                    SDL_SetWindowSize(self.window, number(1) as c_int, number(2) as c_int);
                },
                "full" => unsafe {
                    SDL_SetWindowFullscreen(self.window, value == "on");
                },
                "quit" => self.running = false,
                "term" => unsafe {
                    libc::raise(libc::SIGTERM);
                },
                "stop" => unsafe {
                    libc::kill(self.child.id() as i32, libc::SIGSTOP);
                },
                // a driver that is stuck, and what is done to the window meanwhile, after so many seconds
                "hang" => (self.hang, self.dirty) = (true, true),
                "later" => {
                    let (time, button) = (Duration::from_secs_f32(number(1)), words.get(2).is_some_and(|w| w == "button"));
                    let mut width = 0;
                    unsafe { SDL_GetWindowSize(self.window, &mut width, null_mut()) };
                    std::thread::spawn(move || {
                        std::thread::sleep(time);
                        let mut event: SDL_Event = unsafe { std::mem::zeroed() };
                        if button {
                            event.r#type = SDL_EVENT_MOUSE_BUTTON_UP.0 as u32;
                            event.button.button = 1;
                            (event.button.x, event.button.y) = (width as f32 - 10.0, 10.0);
                        } else {
                            event.r#type = SDL_EVENT_WINDOW_CLOSE_REQUESTED.0 as u32;
                        }
                        event.window.windowID = window;
                        push(event);
                    });
                }
                "held" => log(format!("held: {:?} {:?}, {}", self.typed, self.padded, if self.menu_open() { "menu" } else { "game" })),
                "report" => log(format!(
                    "report: {} pictures a second, {} shown, {} MB, beats {}, picture {}x{}, {}",
                    self.fps.2, self.shown, self.child.memory() >> 20, self.child.shared.beats(), self.picture_size.0, self.picture_size.1, if self.paused { "paused" } else { "running" }
                )),
                other => log(format!("error script: {other}?")),
            }
        }
    }

    // ---- the loop

    fn turns(&mut self) {
        // What the player says in one turn has an end, so that the window goes on whatever it does
        const MESSAGES_TIME: Duration = Duration::from_millis(10);
        let mut more = false;
        while self.running && !watch::ending() && !inside::GONE.load(SeqCst) {
            self.run_script();
            unsafe {
                let change = pogue_overlay_next_change(self.overlay);
                let mut wait = if change < 0 { 100 } else { change.clamp(4, 100) };
                if self.script.is_some() || self.input.pointer() != (0.0, 0.0) || self.repeat.is_some() {
                    wait = wait.min(8);
                }
                let mut event: SDL_Event = std::mem::zeroed();
                if self.unseen {
                    wait = wait.max(50);
                }
                if !(self.dirty && self.seen()) && !more && SDL_WaitEventTimeout(&mut event, wait) {
                    self.event(&event);
                }
                while SDL_PollEvent(&mut event) {
                    self.event(&event);
                }
                pogue_overlay_sdl3_update(self.helper);
            }
            self.actions();
            WOKEN.store(false, SeqCst);
            more = true;
            let began = Instant::now();
            while more && began.elapsed() < MESSAGES_TIME {
                match self.child.next() {
                    Next::Message(message) => self.message(message),
                    Next::Nothing => more = false,
                    Next::Gone => {
                        self.gone();
                        more = false;
                    }
                }
            }
            if !self.running {
                break;
            }
            self.look_if_seen();
            self.child.flush();
            self.tell_size();
            let time = self.last_turn.elapsed().as_secs_f32().min(0.05);
            self.last_turn = Instant::now();
            self.sticks_point(time);
            if let Some((place, at)) = self.repeat
                && Instant::now() >= at
            {
                self.child.tell(ToPlayer::Key(keys::press(place, true)));
                self.repeat = Some((place, Instant::now() + Duration::from_millis(33)));
            }
            if !self.pointer_hidden {
                self.show_cursor();
            }
            if self.pointer_drawn && self.pointer_at.elapsed() > POINTER_IDLE * 3 && !self.padded.iter().any(|p| matches!(p, Press::Mouse(_))) {
                self.pointer_drawn = false;
                self.dirty = true;
            }
            if self.fps.0.elapsed() >= Duration::from_secs(1) {
                // (the player's number: any)
                let repeated = self.child.shared.repeated();
                let all = self.fps.1.saturating_add(repeated.wrapping_sub(self.repeated));
                self.repeated = repeated;
                let count = (all as f32 / self.fps.0.elapsed().as_secs_f32()).round() as u32;
                self.dirty |= settings::on("show_fps") && count != self.fps.2;
                self.fps = (Instant::now(), 0, count);
            }
            if self.memory_at.elapsed() >= Duration::from_secs(1) {
                self.memory_at = Instant::now();
                // What it counts itself ends it before this. It is the one that is hostile, though
                let most = (settings::get("memory").parse::<u64>().unwrap_or(4) + 3) << 30;
                if self.child.memory() > most {
                    self.fail("out-of-memory", "the game wants more memory than it may have");
                }
            }
            let layers = self.update_layers();
            if self.dirty && self.seen() {
                self.draw(&layers, None);
            }
        }
    }

    /// The player's process has ended
    fn gone(&mut self) {
        // (after its last word it is meant to be gone)
        if std::mem::replace(&mut self.running, false) && self.outcome.is_ok() {
            self.outcome = Err(problem("crashed", "the player stopped by mistake"));
        }
    }

    /// Tells the player to end, takes what it still has to save, and closes all
    fn close(mut self) -> Result<(), Problem> {
        log(if watch::ending() { "told to end" } else { "ended" });
        watch::closing(&self.outcome);
        if self.outcome.is_ok() {
            // Frozen by a signal, it couldn't answer
            unsafe { libc::kill(self.child.id() as i32, libc::SIGCONT) };
            self.child.tell(ToPlayer::End);
            let until = Instant::now() + Duration::from_secs(2);
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                self.child.flush();
                match self.child.wait_next(left) {
                    Some(FromPlayer::Ended | FromPlayer::Trouble(..)) | None => break,
                    Some(message) => self.saves().take(message),
                }
            }
        }
        // Its sound's callback uses the memory that goes with the child
        self.speaker = None;
        self.input.close();
        unsafe {
            pogue_overlay_sdl3_detach(self.helper);
            pogue_overlay_free(self.overlay);
            SDL_DestroyRenderer(self.renderer);
            // (SDL would wait for ever for word that it is hidden)
            if !inside::GONE.load(SeqCst) {
                SDL_DestroyWindow(self.window);
            }
        }
        self.keep_volume();
        let saves = self.saves.clone();
        let status = self.child.finish(Duration::from_millis(500));
        let saved = saves.lock().unwrap().close();
        if !inside::GONE.load(SeqCst) {
            unsafe { SDL_Quit() };
        }
        if self.outcome.as_ref().is_err_and(|e| e.code == "crashed") {
            log(format!("the player ended with {}", status.map_or("force".into(), child::describe)));
        }
        if self.outcome.is_ok() && !saved {
            return Err(problem("save-failed", format!("a save can't be written in {}", saves.lock().unwrap().folder().display())));
        }
        self.outcome
    }
}

unsafe fn save_surface(surface: *mut SDL_Surface, path: &Path) -> bool {
    unsafe {
        let Ok(name) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else { return false };
        // without its fourth channel, which is nothing
        let plain = if surface.is_null() { surface } else { SDL_ConvertSurface(surface, SDL_PIXELFORMAT_RGB24) };
        let saved = !plain.is_null() && SDL_SavePNG(plain, name.as_ptr());
        SDL_DestroySurface(plain);
        SDL_DestroySurface(surface);
        saved
    }
}

extern "C" fn overlay_log(_: *mut c_void, line: *const c_char) {
    log(format!("menu: {}", text(line)));
}

/// A look at the games at a path, by another process, so that there is time for something else meanwhile
pub struct Look(PathBuf, std::process::Child);

impl Look {
    pub fn begin(path: &Path) -> Result<Self, Problem> {
        let full = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        if !full.exists() {
            return Err(problem("missing", format!("there is nothing at {}", full.display())));
        }
        let process = child::look(&full, 0).map_err(cant_look)?;
        Ok(Self(full, process))
    }

    /// What `info` says of them, or why there is none
    pub fn games(self) -> Result<Vec<serde_json::Value>, Problem> {
        let Self(full, process) = self;
        let all = child::looked(&full, process).map_err(cant_look)?;
        games(&full, all)
    }
}

fn cant_look(error: std::io::Error) -> Problem {
    problem("damaged", format!("the file can't be looked at: {error}"))
}

fn games(full: &Path, all: Vec<serde_json::Value>) -> Result<Vec<serde_json::Value>, Problem> {
    if let Some(why) = all.first().and_then(|a| a["confine"].as_str()) {
        return Err(problem("not-confined", format!("this kernel can't confine games (Landlock and seccomp are needed): {why}")));
    }
    let single = !full.is_dir();
    if single && let Some(wrong) = all.first().and_then(|a| a["wrong"].as_str()) {
        return Err(match wrong {
            "damaged" => problem("damaged", "the file is damaged or incomplete"),
            "missing" => problem("missing", format!("the file can't be read: {}", plain(all[0]["message"].as_str().unwrap_or(""), 200))),
            _ => problem("not-a-movie", "it isn't a Flash or Shockwave game"),
        });
    }
    let games: Vec<_> = all.into_iter().filter(|a| a["id"].is_string()).collect();
    if single && games.is_empty() {
        return Err(problem("damaged", "the file is damaged"));
    }
    Ok(games)
}

/// An id from the process that looked at a hostile file: a folder's name, and nothing else
pub fn checked_id(game: &serde_json::Value) -> Option<String> {
    let id = game["id"].as_str()?;
    let digits = id.strip_prefix("SWF-").or_else(|| id.strip_prefix("DCR-"))?;
    (digits.len() == 16 && digits.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_owned())
}

/// What the desktop knows the window by: POGUE_OVERLAY_APP_ID, the name of the game's own desktop entry, else "pogue-game".
/// Not Pogue's own, as its entry's picture would then stand for every game
fn app_id() -> CString {
    let given = std::env::var("POGUE_OVERLAY_APP_ID").unwrap_or_default();
    let fits = (1..=200).contains(&given.len()) && given.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b));
    c(if fits { &given } else { "pogue-game" })
}

pub fn play(launch: Launch) -> Result<(), Problem> {
    let started = Instant::now();
    let look = Look::begin(&launch.path)?;
    // SDL begins while that goes on. What is wrong with the game is told before what is wrong with the desktop
    let no_window = |what: &str| problem("no-window", format!("no window can be shown: {what}"));
    let began = unsafe {
        SDL_SetHint(SDL_HINT_NO_SIGNAL_HANDLERS, c"1".as_ptr());
        SDL_SetHint(SDL_HINT_RENDER_DRIVER, c"opengl,vulkan,opengles2,software".as_ptr());
        SDL_SetAppMetadata(c(&launch.title).as_ptr(), null(), app_id().as_ptr());
        launch.input.prepare();
        if SDL_Init(SDL_INIT_VIDEO) { Ok(()) } else { Err(no_window(&sdl_error())) }
    };
    let games = look.games()?;
    if games.is_empty() {
        return Err(problem("not-a-movie", format!("there is no Flash or Shockwave game in {}", launch.path.display())));
    }
    let [game] = &games[..] else {
        return Err(problem("several-games", format!("there are several games in {}: info gives the path of each", launch.path.display())));
    };
    let path = PathBuf::from(game["path"].as_str().unwrap_or_default());
    // The name in JSON is made for reading: a path that isn't UTF-8 is only known from the arguments
    let path = if launch.path.is_dir() { path } else { std::path::absolute(&launch.path).unwrap_or(path) };
    let id = checked_id(game).ok_or_else(|| problem("damaged", "the file is damaged"))?;
    let mut script = Script::read()?;
    let cant_write = |e: std::io::Error| problem("data-folder", format!("can't write to {}: {e}", data_folder().display()));
    std::fs::create_dir_all(data_folder()).map_err(cant_write)?;
    let saves = match Saves::open(&id) {
        Opened::Saves(saves) => saves,
        Opened::InUse => return Err(problem("already-running", "the game is running already")),
        Opened::CantWrite(error) => return Err(cant_write(error)),
    };
    common::start_log();
    log(format!("ruffle-pogue {}", env!("RUFFLE_POGUE_VERSION")));
    watch::signals(wake).map_err(|e| problem("crashed", format!("the player can't be started: {e}")))?;

    let number = |name: &str, or: u64| game[name].as_u64().unwrap_or(or).clamp(1, 8192) as u32;
    let size = (number("width", 640), number("height", 480));
    let mut name = if launch.title.is_empty() { movie::name(&path) } else { launch.title.clone() };
    began?;
    unsafe {
        SDL_SetAppMetadata(c(&name).as_ptr(), null(), app_id().as_ptr());
        limit_libdecor();
        WAKE.store(SDL_RegisterEvents(1), SeqCst);

        let mut wanted: overlay::Settings = std::mem::zeroed();
        pogue_overlay_settings_init(&mut wanted);
        let title = c(&name);
        if !launch.title.is_empty() || wanted.title.is_null() {
            wanted.title = title.as_ptr();
        } else {
            name = text(wanted.title);
        }
        wanted.bar &= inside::parent().is_none();
        wanted.log = Some(overlay_log);
        let language = text(wanted.language);
        let icon = (!wanted.icon.is_null()).then(|| CStr::from_ptr(wanted.icon).to_owned());
        let overlay = pogue_overlay_new(&wanted);

        // Two thirds of the display
        let mut display: SDL_Rect = std::mem::zeroed();
        let height = if SDL_GetDisplayUsableBounds(SDL_GetPrimaryDisplay(), &mut display) { (display.h * 2 / 3).clamp(240, 1440) } else { 720 };
        let width = (height as f32 * size.0 as f32 / size.1 as f32).round().clamp(200.0, if display.w > 0 { display.w as f32 * 0.9 } else { 2560.0 }) as c_int;
        let flags = SDL_WINDOW_RESIZABLE
            | SDL_WINDOW_HIGH_PIXEL_DENSITY
            | SDL_WindowFlags(pogue_overlay_sdl3_window_flags(overlay))
            | if inside::parent().is_some() {
                SDL_WINDOW_HIDDEN | SDL_WINDOW_BORDERLESS
            } else if launch.windowed {
                SDL_WindowFlags(0)
            } else {
                SDL_WINDOW_FULLSCREEN
            };
        let window = SDL_CreateWindow(c(&name).as_ptr(), width, height, flags);
        if window.is_null() {
            return Err(no_window(&sdl_error()));
        }
        let renderer = SDL_CreateRenderer(window, null());
        if renderer.is_null() {
            return Err(no_window(&sdl_error()));
        }
        // (after the renderer: SDL can make the window anew for that)
        if let Some(parent) = inside::parent() {
            inside::enter(window, &parent).map_err(|e| no_window(&e))?;
        }
        log(format!("window: {}, {}", text(SDL_GetCurrentVideoDriver()), text(SDL_GetRendererName(renderer))));
        SDL_SetRenderVSync(renderer, 1);
        SDL_SetRenderDrawColor(renderer, 0, 0, 0, 255);
        SDL_RenderClear(renderer);
        SDL_RenderPresent(renderer);
        if let Some(icon) = icon {
            let icon = SDL_LoadPNG(icon.as_ptr());
            if !icon.is_null() {
                SDL_SetWindowIcon(window, icon);
                SDL_DestroySurface(icon);
            }
        }
        let helper = pogue_overlay_sdl3_attach(overlay, window);
        launch.input.share(helper);
        pogue_overlay_sdl3_update(helper);

        let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
        pogue_overlay_picture_rect(overlay, &mut x, &mut y, &mut w, &mut h);
        let first = pictures_size(Rect { x: 0.0, y: 0.0, w: w.max(1) as f32, h: h.max(1) as f32 }, size);
        let start = Start {
            path,
            saves: saves.folder().to_owned(),
            width: first.w as u32,
            height: first.h as u32,
            quality: settings::get("quality"),
            scale: settings::get("scale"),
            address: settings::get("address"),
            variables: settings::get("variables"),
            language: if language.is_empty() { system_language() } else { language },
            card: settings::get("graphics_card"),
            memory: settings::get("memory").parse().unwrap_or(4),
            test: if cfg!(feature = "escape") { std::env::var("RUFFLE_POGUE_TEST").unwrap_or_default() } else { String::new() },
        };
        let child = Child::start(&start, wake).map_err(|e| problem("crashed", format!("the player can't be started: {e}")))?;

        // After the menu, which opens all it finds as it starts, and from here on those it is told of
        if !SDL_InitSubSystem(SDL_INIT_GAMEPAD) {
            log(format!("warning controllers: {}", sdl_error()));
        }
        if let Some(script) = &mut script {
            script.start();
        }
        let mut input = launch.input;
        input.open();
        let speaker = Speaker::open(&child);
        let volume = stored_volume();
        pogue_overlay_set_volume(overlay, volume);
        pogue_overlay_set_screenshot(overlay, true);

        let pixels: Vec<u32> = POINTER.iter().flat_map(|row| row.bytes().map(|b| match b { b'#' => 0xFF00_0000, b'o' => 0xFFFF_FFFF, _ => 0 })).collect();
        let pointer_picture = SDL_CreateTexture(renderer, SDL_PIXELFORMAT_ARGB8888, SDL_TEXTUREACCESS_STATIC, 12, 17);
        SDL_UpdateTexture(pointer_picture, null(), pixels.as_ptr().cast(), 12 * 4);
        SDL_SetTextureBlendMode(pointer_picture, SDL_BLENDMODE_BLEND);
        SDL_SetTextureScaleMode(pointer_picture, SDL_SCALEMODE_LINEAR);
        // in Cursor's order
        let cursors = [SDL_SYSTEM_CURSOR_DEFAULT, SDL_SYSTEM_CURSOR_DEFAULT, SDL_SYSTEM_CURSOR_POINTER, SDL_SYSTEM_CURSOR_TEXT, SDL_SYSTEM_CURSOR_MOVE].map(|c| SDL_CreateSystemCursor(c));

        let now = Instant::now();
        let saves = Arc::new(Mutex::new(saves));
        let other = child.other().map(|other| (other, saves.clone()));
        let desk = other.and_then(|other| Desk::new(window, overlay, input.has_keyboard(), other)).map_err(|e| problem("crashed", format!("the player can't be started: {e}")))?;
        let mut all = Window {
            name, window, renderer, picture: null_mut(), picture_size: (0, 0), layers: [(null_mut(), 0); 3], layers_seen: vec![], pointer_picture, cursors, overlay, helper,
            desk, child, saves, speaker, input, script, hang: false, size, asked: (first.w as u32, first.h as u32), ready: None, running: true, outcome: Ok(()), paused: false,
            dirty: true, unseen: false, late: false, exposed: false, typed: BTreeSet::new(), padded: BTreeSet::new(), repeat: None, cursor: Cursor::Arrow, pointer: (0.5, 0.5), pointer_drawn: false,
            pointer_at: now, pointer_hidden: false, pointer_left: true, clicked: None, last_turn: now, fps: (now, 0, 0), repeated: 0, shown: 0, memory_at: now, items: 0, new_volume: None,
        };
        all.set_volume(volume);
        if let Some(speaker) = &all.speaker {
            SDL_ResumeAudioStreamDevice(speaker.stream);
        }
        log(format!("game: {id}, {}x{}, started in {} ms", size.0, size.1, started.elapsed().as_millis()));
        all.turns();
        all.close()
    }
}

fn system_language() -> String {
    let named = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty()));
    let language = named.unwrap_or_default().split(['.', '@']).next().unwrap_or_default().replace('_', "-");
    if language.is_empty() || language == "C" || language == "POSIX" { "en-US".into() } else { language }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proportions_are_kept() {
        let area = Rect { x: 0.0, y: 32.0, w: 1920.0, h: 1048.0 };
        assert_eq!(pictures_size(area, (640, 480)), Rect { x: 261.0, y: 32.0, w: 1397.0, h: 1048.0 });
        assert_eq!(pictures_size(Rect { w: 100.0, ..area }, (640, 480)).w, 100.0);
        assert!(pictures_size(Rect::default(), (1, 8192)).w >= 1.0);
    }

    #[test]
    fn an_id_is_no_path() {
        for (id, good) in [("SWF-0123456789ABCDEF", true), ("DCR-0123456789ABCDEF", true), ("SWF-../../../../../..", false), ("SWF-0123456789ABCDE/", false), ("", false), ("SWF-", false)] {
            assert_eq!(checked_id(&serde_json::json!({"id": id})).is_some(), good, "{id}");
        }
    }
}
