//! Flash games: Ruffle's player with everything around it that a game could reach. There is no network: a game's requests
//! find only files in its own folder, whatever address they name.

use ruffle_core::backend::audio::{
    AudioBackend, AudioMixer, DecodeError, RegisterError, SoundHandle, SoundInstanceHandle, SoundStreamInfo, SoundTransform, swf,
};
use ruffle_core::backend::navigator::{
    ErrorResponse, NavigationMethod, NavigatorBackend, NullExecutor, NullSpawner, OwnedFuture, Request, SuccessResponse,
};
use ruffle_core::backend::storage::StorageBackend;
use ruffle_core::backend::ui::{
    DialogResultFuture, FileDialogResult, FileFilter, FontDefinition, FullscreenError, LanguageIdentifier, MouseCursor, MultiDialogResultFuture,
    MultiFileDialogResult, UiBackend,
};
use ruffle_core::config::Letterbox;
use ruffle_core::events::{KeyDescriptor, KeyLocation, LogicalKey, MouseButton, MouseWheelDelta, NamedKey, PhysicalKey, TextControlCode};
use ruffle_core::external::FsCommandProvider;
use ruffle_core::font::{DefaultFont, FontFileData, FontQuery};
use ruffle_core::loader::Error;
use ruffle_core::socket::{ConnectionState, SocketAction, SocketHandle};
use ruffle_core::tag_utils::SwfMovieData;
use ruffle_core::{Player, PlayerBuilder, PlayerEvent, StageScaleMode, ViewportDimensions, impl_audio_mixer_backend};
use ruffle_common::duration::FloatDuration;
use ruffle_render::quality::StageQuality;
use ruffle_render_wgpu::backend::WgpuRenderBackend;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Release};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use url::Url;

use crate::fonts::{self, Fonts};
use crate::graphics::Target;
use crate::keys::{CONTROL, SHIFT};
use crate::place::{Place, short};
use crate::player::{Game, Setting, send_save, sound_thread, tell};
use crate::wire::{Cursor, FromPlayer, Key, SOUND_RATE, ToPlayer};

pub const QUALITIES: [&str; 5] = ["low", "medium", "high", "best", "game"];

pub struct Flash {
    player: Arc<Mutex<Player>>,
    executor: NullExecutor,
    answers: Answers,
    size: (u32, u32),
    quality: Option<StageQuality>,
    desk: Rc<Desk>,
    cursor: Cursor,
    menu: Vec<usize>,
}

/// What the game has asked of the window, for the next look
struct Desk {
    cursor: Cell<MouseCursor>,
    shown: Cell<bool>,
    typing: Cell<Option<bool>>,
    quit: Cell<bool>,
    clipboard: RefCell<String>,
    fonts: Fonts,
    language: LanguageIdentifier,
}

fn quality(name: &str) -> Option<StageQuality> {
    name.parse().ok()
}

impl Flash {
    pub fn new(movie: &[u8], setting: Setting) -> Result<Self, String> {
        let start = setting.start;
        let file = start.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let place = Place::new(&start.address, &file, setting.folder, setting.wide)?;
        let mut data = SwfMovieData::from_data(movie, place.movie.to_string(), None, None).map_err(|e| format!("the movie is damaged: {e}"))?;
        let variables: Vec<(String, String)> = url::form_urlencoded::parse(start.variables.as_bytes()).into_owned().collect();
        data.append_parameters(variables);
        let header = data.header();
        let (width, height) = (header.stage_size().width().to_pixels(), header.stage_size().height().to_pixels());
        let size = ((width as u32).clamp(1, 8192), (height as u32).clamp(1, 8192));
        tracing::info!(
            "movie: version {}, {}x{}, {} frames a second, {} frames, ActionScript {}",
            header.version(), size.0, size.1, header.frame_rate().to_f32(), header.num_frames(), if header.is_action_script_3() { 3 } else { 2 }
        );

        let desk = Rc::new(Desk {
            cursor: Cell::new(MouseCursor::Arrow),
            shown: Cell::new(true),
            typing: Cell::new(None),
            quit: Cell::new(false),
            clipboard: RefCell::default(),
            fonts: Fonts::ahead(),
            language: start.language.parse().unwrap_or(ruffle_core::backend::ui::US_ENGLISH.clone()),
        });
        let executor = NullExecutor::new();
        let answers = Answers::default();
        let descriptors = setting.graphics.descriptors.clone().ok_or("there is nothing to draw with")?;
        let device = &descriptors.device;
        let target = Target::new(device, start.width, start.height, setting.pictures.clone());
        let renderer = WgpuRenderBackend::new(descriptors.clone(), target).map_err(|e| e.to_string())?;

        let mixer = AudioMixer::new(2, SOUND_RATE);
        let playing = Arc::new(AtomicBool::new(true));
        let proxy = mixer.proxy();
        sound_thread(setting.sound, playing.clone(), move |buffer| proxy.mix::<f32>(buffer));

        let fixed = quality(&start.quality);
        let stage_scale = if start.scale == "stretch" { StageScaleMode::ExactFit } else { StageScaleMode::ShowAll };
        let player = PlayerBuilder::new()
            .with_movie(data)
            .with_renderer(renderer)
            .with_audio(SoundBackend { mixer, playing })
            .with_navigator(Navigator { answers: answers.clone(), place: place.clone(), spawner: executor.spawner() })
            .with_storage(Box::new(Storage { saves: setting.saves, own: place.own() }))
            .with_ui(Ui(desk.clone()))
            .with_video(ruffle_video_software::backend::SoftwareVideoBackend::new())
            .with_fs_commands(Box::new(Commands(desk.clone())))
            .with_viewport_dimensions(start.width, start.height, 1.0)
            .with_letterbox(Letterbox::On)
            .with_scale_mode(stage_scale, true)
            .with_quality(fixed.unwrap_or(StageQuality::High))
            .with_fullscreen(false)
            .with_autoplay(true)
            .with_max_execution_duration(Duration::from_secs(20))
            .with_page_url(Some(place.base.to_string()))
            .build();
        {
            let mut player = player.lock().unwrap();
            for (font, names) in FONTS {
                player.set_default_font(*font, names.iter().map(|n| n.to_string()).collect());
            }
            player.handle_event(PlayerEvent::FocusGained);
        }
        let mut game = Self { player, executor, answers, size, quality: fixed, desk, cursor: Cursor::Arrow, menu: vec![] };
        game.resize(start.width, start.height);
        Ok(game)
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.player.lock().unwrap().set_viewport_dimensions(ViewportDimensions { width, height, scale_factor: 1.0 });
    }

    fn tell_items(&mut self) {
        let mut player = self.player.lock().unwrap();
        let items = player.prepare_context_menu();
        self.menu = (0..items.len()).filter(|i| items[*i].enabled && !items[*i].caption.trim().is_empty() && player.is_custom_menu_item(*i)).collect();
        self.menu.truncate(crate::wire::MOST_ITEMS);
        tell(FromPlayer::Items(self.menu.iter().map(|i| items[*i].caption.replace(['\n', '\r'], " ")).collect()));
    }
}

impl Game for Flash {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn event(&mut self, event: &ToPlayer) {
        let button = |button: u8| match button {
            1 => MouseButton::Left,
            2 => MouseButton::Middle,
            3 => MouseButton::Right,
            _ => MouseButton::Unknown,
        };
        let mut events = Vec::new();
        match *event {
            ToPlayer::Size(width, height) => self.resize(width, height),
            ToPlayer::Key(key) => {
                let described = describe(&key);
                if key.down {
                    events.push(PlayerEvent::KeyDown { key: described });
                    events.extend(text_control(&key, described.logical_key).map(|code| PlayerEvent::TextControl { code }));
                } else {
                    events.push(PlayerEvent::KeyUp { key: described });
                }
            }
            ToPlayer::Text(codepoint) => events.push(PlayerEvent::TextInput { codepoint }),
            ToPlayer::Pointer(x, y) => {
                self.player.lock().unwrap().set_mouse_in_stage(true);
                events.push(PlayerEvent::MouseMove { x: x.into(), y: y.into() });
            }
            ToPlayer::PointerLeft => {
                self.player.lock().unwrap().set_mouse_in_stage(false);
                events.push(PlayerEvent::MouseLeave);
            }
            ToPlayer::Button { button: b, down: true, x, y, clicks } => {
                events.push(PlayerEvent::MouseDown { x: x.into(), y: y.into(), button: button(b), index: Some(clicks.saturating_sub(1).into()) });
            }
            ToPlayer::Button { button: b, down: false, x, y, .. } => events.push(PlayerEvent::MouseUp { x: x.into(), y: y.into(), button: button(b) }),
            ToPlayer::Wheel(lines) => events.push(PlayerEvent::MouseWheel { delta: MouseWheelDelta::Lines(lines.into()) }),
            ToPlayer::Pause(on) => self.player.lock().unwrap().set_is_playing(!on),
            ToPlayer::Focus(on) => events.push(if on { PlayerEvent::FocusGained } else { PlayerEvent::FocusLost }),
            ToPlayer::Item(ASK) => self.tell_items(),
            ToPlayer::Item(index) => {
                if let Some(index) = self.menu.get(index as usize) {
                    self.player.lock().unwrap().run_context_menu_callback(*index);
                }
            }
            ToPlayer::Quality(index) => {
                self.quality = QUALITIES.get(index as usize).and_then(|name| quality(name));
                self.player.lock().unwrap().set_quality(self.quality.unwrap_or(StageQuality::High));
            }
            ToPlayer::Start(_) | ToPlayer::End => {}
        }
        for event in events {
            self.player.lock().unwrap().handle_event(event);
        }
    }

    fn tick(&mut self, time: Duration) {
        self.answers.give();
        self.executor.run();
        let mut player = self.player.lock().unwrap();
        player.tick(FloatDuration::from_secs(time.as_secs_f64()));
        if let Some(fixed) = self.quality
            && player.quality() != fixed
        {
            player.set_quality(fixed);
        }
        let cursor = match (self.desk.shown.get(), player.mouse_cursor()) {
            (false, _) => Cursor::Hidden,
            (_, MouseCursor::Arrow) => Cursor::Arrow,
            (_, MouseCursor::Hand) => Cursor::Hand,
            (_, MouseCursor::IBeam) => Cursor::Text,
            (_, MouseCursor::Grab) => Cursor::Grab,
        };
        if cursor != self.cursor {
            self.cursor = cursor;
            tell(FromPlayer::Cursor(cursor));
        }
        if let Some(typing) = self.desk.typing.take() {
            tell(FromPlayer::Typing(typing));
        }
    }

    fn rest(&self, since: Duration) -> Duration {
        self.player.lock().unwrap().time_til_next_frame().saturating_sub(since)
    }

    fn draw(&mut self, all: bool) -> bool {
        let mut player = self.player.lock().unwrap();
        let draws = all || player.needs_render();
        if draws {
            player.render();
        }
        draws
    }

    fn save(&mut self) {
        self.player.lock().unwrap().flush_shared_objects();
    }

    fn over(&self) -> bool {
        self.desk.quit.get()
    }
}

/// ToPlayer::Item's number when the menu opens: which items there are is asked
pub const ASK: u8 = 255;

const FONTS: &[(DefaultFont, &[&str])] = &[
    (DefaultFont::Sans, fonts::SANS),
    (DefaultFont::Serif, fonts::SERIF),
    (DefaultFont::Typewriter, fonts::TYPEWRITER),
    (DefaultFont::JapaneseGothic, &["MS UI Gothic", "Noto Sans CJK JP", "Arial Unicode MS"]),
    (DefaultFont::JapaneseGothicMono, &["MS Gothic", "Noto Sans Mono CJK JP", "Noto Sans CJK JP", "Arial Unicode MS"]),
    (DefaultFont::JapaneseMincho, &["MS Mincho", "Noto Serif CJK JP", "Noto Sans CJK JP", "Arial Unicode MS"]),
];

// ---- sound

struct SoundBackend {
    mixer: AudioMixer,
    playing: Arc<AtomicBool>,
}

impl AudioBackend for SoundBackend {
    impl_audio_mixer_backend!(mixer);

    fn play(&mut self) {
        self.playing.store(true, Release);
    }
    fn pause(&mut self) {
        self.playing.store(false, Release);
    }
}

// ---- files, in place of the network

/// What a game loads comes with a later turn, as it does from a network: some ask again at once when there is none, and would
/// do so for ever within one turn.
#[derive(Clone, Default)]
struct Answers(Rc<RefCell<Vec<(Instant, oneshot::Sender<()>)>>>);

impl Answers {
    const NO_SERVER: Duration = Duration::from_millis(200);

    fn after(&self, time: Duration) -> oneshot::Receiver<()> {
        let (tell, told) = oneshot::channel();
        self.0.borrow_mut().push((Instant::now() + time, tell));
        told
    }

    fn give(&self) {
        let now = Instant::now();
        let (due, later) = self.0.take().into_iter().partition(|(at, _)| *at <= now);
        *self.0.borrow_mut() = later;
        for (_, tell) in due {
            let _ = tell.send(());
        }
    }
}

struct Navigator {
    answers: Answers,
    place: Place,
    spawner: NullSpawner,
}

struct Local {
    url: String,
    data: Vec<u8>,
    at: usize,
}

impl SuccessResponse for Local {
    fn url(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.url)
    }
    fn set_url(&mut self, url: String) {
        self.url = url;
    }
    fn body(self: Box<Self>) -> OwnedFuture<Vec<u8>, Error> {
        Box::pin(async move { Ok(self.data) })
    }
    fn text_encoding(&self) -> Option<&'static encoding_rs::Encoding> {
        None
    }
    fn status(&self) -> u16 {
        200
    }
    fn redirected(&self) -> bool {
        false
    }
    fn next_chunk(&mut self) -> OwnedFuture<Option<Vec<u8>>, Error> {
        let end = (self.at + 65536).min(self.data.len());
        let piece = (self.at < end).then(|| self.data[self.at..end].to_vec());
        self.at = end;
        Box::pin(async move { Ok(piece) })
    }
    fn expected_length(&self) -> Result<Option<u64>, Error> {
        Ok(Some(self.data.len() as u64))
    }
}

impl NavigatorBackend for Navigator {
    fn navigate_to_url(&self, url: &str, _: &str, _: Option<(NavigationMethod, indexmap::IndexMap<String, String>)>) {
        tracing::info!("the game would open {}: not done", short(url));
    }

    fn fetch(&self, request: Request) -> OwnedFuture<Box<dyn SuccessResponse>, ErrorResponse> {
        let asked = request.url().to_owned();
        let found = self.resolve_url(&asked).ok().and_then(|url| Some((self.place.find(&url)?, url)));
        let result = match found {
            Some((path, url)) => match crate::common::read_file(&path, crate::movie::MOST) {
                Ok(data) => Ok(Box::new(Local { url: url.to_string(), data, at: 0 }) as Box<dyn SuccessResponse>),
                Err(error) => Err(error.to_string()),
            },
            None => Err("not there".to_owned()),
        };
        tracing::info!("the game loads {}: {}", short(&asked), result.as_ref().map_or_else(|e| e.as_str(), |_| "from its folder"));
        let result = result.map_err(|error| ErrorResponse { url: asked, error: Error::FetchError(error) });
        let turn = self.answers.after(if result.is_ok() { Duration::ZERO } else { Answers::NO_SERVER });
        Box::pin(async move {
            let _ = turn.await;
            result
        })
    }

    fn resolve_url(&self, url: &str) -> Result<Url, url::ParseError> {
        self.place.base.join(url)
    }

    fn spawn_future(&mut self, future: OwnedFuture<(), Error>) {
        self.spawner.spawn_local(future);
    }

    fn pre_process_url(&self, url: Url) -> Url {
        url
    }

    fn connect_socket(&mut self, _: String, _: u16, _: Duration, handle: SocketHandle, _: async_channel::Receiver<Vec<u8>>, sender: async_channel::Sender<SocketAction>) {
        tracing::info!("the game would connect to a server: not done");
        let _ = sender.try_send(SocketAction::Connect(handle, ConnectionState::Failed));
    }
}

// ---- saves

struct Storage {
    saves: HashMap<String, Vec<u8>>,
    own: String,
}

impl Storage {
    /// A renamed game keeps its saves
    fn key(&self, name: &str) -> String {
        name.split('/').map(|part| if part == self.own { "movie.swf" } else { part }).collect::<Vec<_>>().join("/")
    }
}

impl StorageBackend for Storage {
    fn get(&self, name: &str) -> Option<Vec<u8>> {
        self.saves.get(&self.key(name)).cloned()
    }

    fn put(&mut self, name: &str, value: &[u8]) -> bool {
        let key = self.key(name);
        if value.len() as u64 > crate::saves::MOST || crate::saves::file_name(&key).is_none() {
            return false;
        }
        if self.saves.get(&key).is_none_or(|old| old != value) {
            send_save(&key, value);
            self.saves.insert(key, value.to_vec());
        }
        true
    }

    fn remove_key(&mut self, name: &str) {
        let key = self.key(name);
        if self.saves.remove(&key).is_some() {
            tell(FromPlayer::SaveGone(key));
        }
    }
}

// ---- the window

struct Commands(Rc<Desk>);

impl FsCommandProvider for Commands {
    fn on_fs_command(&self, command: &str, _: &str) -> bool {
        if command.eq_ignore_ascii_case("quit") {
            self.0.quit.set(true);
        }
        true
    }
}

struct Ui(Rc<Desk>);

impl UiBackend for Ui {
    fn mouse_visible(&self) -> bool {
        self.0.shown.get()
    }
    fn set_mouse_visible(&mut self, visible: bool) {
        self.0.shown.set(visible);
    }
    fn set_mouse_cursor(&mut self, cursor: MouseCursor) {
        self.0.cursor.set(cursor);
    }
    // Its own only: what is copied in a game can be pasted in it, and the desktop's isn't there
    fn clipboard_content(&mut self) -> String {
        self.0.clipboard.borrow().clone()
    }
    fn set_clipboard_content(&mut self, content: String) {
        *self.0.clipboard.borrow_mut() = content;
    }
    // Full screen is the player's to choose
    fn set_fullscreen(&mut self, _: bool) -> Result<(), FullscreenError> {
        Ok(())
    }
    fn display_root_movie_download_failed_message(&self, _: bool, _: String) {}
    fn message(&self, message: &str) {
        tracing::info!("message: {}", crate::wire::plain(message, 400));
    }
    fn open_virtual_keyboard(&self) {
        self.0.typing.set(Some(true));
    }
    fn close_virtual_keyboard(&self) {
        self.0.typing.set(Some(false));
    }
    fn language(&self) -> LanguageIdentifier {
        self.0.language.clone()
    }
    fn display_unsupported_video(&self, _: Url) {}

    fn load_device_font(&self, query: &FontQuery, register: &mut dyn FnMut(FontDefinition)) {
        let Some(found) = self.0.fonts.find(&query.lowercase_name, query.is_bold, query.is_italic) else { return };
        register(FontDefinition::FontFile {
            name: query.name.to_string(),
            is_bold: found.bold,
            is_italic: found.italic,
            data: FontFileData::new(found.data),
            index: found.index,
        });
    }
    fn sort_device_fonts(&self, _: &FontQuery, _: &mut dyn FnMut(FontDefinition)) -> Vec<FontQuery> {
        Vec::new()
    }
    // No files but its own: every such question is answered as if the player had said no
    fn display_file_open_dialog(&mut self, _: Vec<FileFilter>) -> Option<DialogResultFuture> {
        Some(Box::pin(async { Ok(FileDialogResult::Canceled) }))
    }
    fn display_file_open_dialog_multiple(&mut self, _: Vec<FileFilter>) -> Option<MultiDialogResultFuture> {
        Some(Box::pin(async { Ok(MultiFileDialogResult::Canceled) }))
    }
    fn display_file_save_dialog(&mut self, _: String, _: String) -> Option<DialogResultFuture> {
        Some(Box::pin(async { Ok(FileDialogResult::Canceled) }))
    }
    fn close_file_dialog(&mut self) {}
}

// ---- keys

fn describe(key: &Key) -> KeyDescriptor {
    use NamedKey as N;
    use PhysicalKey as P;
    const LETTERS: [P; 26] = [
        P::KeyA, P::KeyB, P::KeyC, P::KeyD, P::KeyE, P::KeyF, P::KeyG, P::KeyH, P::KeyI, P::KeyJ, P::KeyK, P::KeyL, P::KeyM, P::KeyN, P::KeyO, P::KeyP,
        P::KeyQ, P::KeyR, P::KeyS, P::KeyT, P::KeyU, P::KeyV, P::KeyW, P::KeyX, P::KeyY, P::KeyZ,
    ];
    const DIGITS: [P; 10] = [P::Digit1, P::Digit2, P::Digit3, P::Digit4, P::Digit5, P::Digit6, P::Digit7, P::Digit8, P::Digit9, P::Digit0];
    const FUNCTIONS: [(P, N); 12] = [
        (P::F1, N::F1), (P::F2, N::F2), (P::F3, N::F3), (P::F4, N::F4), (P::F5, N::F5), (P::F6, N::F6), (P::F7, N::F7), (P::F8, N::F8), (P::F9, N::F9),
        (P::F10, N::F10), (P::F11, N::F11), (P::F12, N::F12),
    ];
    // The number pad, as digits and as what they are without Num Lock
    const PAD: [(P, char, Option<N>); 11] = [
        (P::Numpad1, '1', Some(N::End)), (P::Numpad2, '2', Some(N::ArrowDown)), (P::Numpad3, '3', Some(N::PageDown)), (P::Numpad4, '4', Some(N::ArrowLeft)),
        (P::Numpad5, '5', Some(N::Clear)), (P::Numpad6, '6', Some(N::ArrowRight)), (P::Numpad7, '7', Some(N::Home)), (P::Numpad8, '8', Some(N::ArrowUp)),
        (P::Numpad9, '9', Some(N::PageUp)), (P::Numpad0, '0', Some(N::Insert)), (P::NumpadDecimal, '.', Some(N::Delete)),
    ];
    let named = |place, name| (place, Some(LogicalKey::Named(name)), KeyLocation::Standard);
    let side = |place, name, location| (place, Some(LogicalKey::Named(name)), location);
    let typed = |place| (place, None, KeyLocation::Standard);
    let pad = |place, c| (place, Some(LogicalKey::Character(c)), KeyLocation::Numpad);
    let (physical_key, logical, key_location) = match key.place {
        n @ 4..=29 => typed(LETTERS[n as usize - 4]),
        n @ 30..=39 => typed(DIGITS[n as usize - 30]),
        40 => named(P::Enter, N::Enter),
        41 => named(P::Escape, N::Escape),
        42 => named(P::Backspace, N::Backspace),
        43 => named(P::Tab, N::Tab),
        44 => (P::Space, Some(LogicalKey::Character(' ')), KeyLocation::Standard),
        45 => typed(P::Minus),
        46 => typed(P::Equal),
        47 => typed(P::BracketLeft),
        48 => typed(P::BracketRight),
        49 | 50 => typed(P::Backslash),
        51 => typed(P::Semicolon),
        52 => typed(P::Quote),
        53 => typed(P::Backquote),
        54 => typed(P::Comma),
        55 => typed(P::Period),
        56 => typed(P::Slash),
        57 => named(P::CapsLock, N::CapsLock),
        n @ 58..=69 => named(FUNCTIONS[n as usize - 58].0, FUNCTIONS[n as usize - 58].1),
        70 => named(P::PrintScreen, N::PrintScreen),
        71 => named(P::ScrollLock, N::ScrollLock),
        72 => named(P::Pause, N::Pause),
        73 => named(P::Insert, N::Insert),
        74 => named(P::Home, N::Home),
        75 => named(P::PageUp, N::PageUp),
        76 => named(P::Delete, N::Delete),
        77 => named(P::End, N::End),
        78 => named(P::PageDown, N::PageDown),
        79 => named(P::ArrowRight, N::ArrowRight),
        80 => named(P::ArrowLeft, N::ArrowLeft),
        81 => named(P::ArrowDown, N::ArrowDown),
        82 => named(P::ArrowUp, N::ArrowUp),
        83 => side(P::NumLock, N::NumLock, KeyLocation::Numpad),
        84 => pad(P::NumpadDivide, '/'),
        85 => pad(P::NumpadMultiply, '*'),
        86 => pad(P::NumpadSubtract, '-'),
        87 => pad(P::NumpadAdd, '+'),
        88 => side(P::NumpadEnter, N::Enter, KeyLocation::Numpad),
        n @ 89..=99 => {
            let (place, digit, other) = PAD[n as usize - 89];
            let logical = match other {
                Some(name) if key.modifiers & crate::keys::NUM_LOCK == 0 => LogicalKey::Named(name),
                _ => LogicalKey::Character(digit),
            };
            (place, Some(logical), KeyLocation::Numpad)
        }
        100 => typed(P::IntlBackslash),
        101 => named(P::ContextMenu, N::ContextMenu),
        135 => typed(P::IntlRo),
        137 => typed(P::IntlYen),
        224 => side(P::ControlLeft, N::Control, KeyLocation::Left),
        225 => side(P::ShiftLeft, N::Shift, KeyLocation::Left),
        226 => side(P::AltLeft, N::Alt, KeyLocation::Left),
        227 => side(P::SuperLeft, N::Super, KeyLocation::Left),
        228 => side(P::ControlRight, N::Control, KeyLocation::Right),
        229 => side(P::ShiftRight, N::Shift, KeyLocation::Right),
        230 => side(P::AltRight, N::Alt, KeyLocation::Right),
        231 => side(P::SuperRight, N::Super, KeyLocation::Right),
        _ => typed(P::Unknown),
    };
    // What is typed there on this keyboard, whichever that is
    let logical_key = logical.unwrap_or_else(|| match char::from_u32(key.code) {
        Some(c) if key.code < 1 << 29 && !c.is_control() => LogicalKey::Character(c),
        _ => LogicalKey::Unknown,
    });
    KeyDescriptor { physical_key, logical_key, key_location }
}

fn text_control(key: &Key, logical: LogicalKey) -> Option<TextControlCode> {
    use TextControlCode as T;
    let (shift, control) = (key.modifiers & SHIFT != 0, key.modifiers & CONTROL != 0);
    let pick = |plain, word, selected, selected_word| match (control, shift) {
        (false, false) => plain,
        (true, false) => word,
        (false, true) => selected,
        (true, true) => selected_word,
    };
    Some(match logical {
        LogicalKey::Named(NamedKey::Enter) => T::Enter,
        LogicalKey::Character('a') if control => T::SelectAll,
        LogicalKey::Character('c') if control => T::Copy,
        LogicalKey::Character('v') if control => T::Paste,
        LogicalKey::Character('x') if control => T::Cut,
        LogicalKey::Named(NamedKey::Backspace) => if control { T::BackspaceWord } else { T::Backspace },
        LogicalKey::Named(NamedKey::Delete) => if control { T::DeleteWord } else { T::Delete },
        LogicalKey::Named(NamedKey::ArrowLeft) => pick(T::MoveLeft, T::MoveLeftWord, T::SelectLeft, T::SelectLeftWord),
        LogicalKey::Named(NamedKey::ArrowRight) => pick(T::MoveRight, T::MoveRightWord, T::SelectRight, T::SelectRightWord),
        LogicalKey::Named(NamedKey::Home) => pick(T::MoveLeftLine, T::MoveLeftDocument, T::SelectLeftLine, T::SelectLeftDocument),
        LogicalKey::Named(NamedKey::End) => pick(T::MoveRightLine, T::MoveRightDocument, T::SelectRightLine, T::SelectRightDocument),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_the_ones_pressed() {
        let key = |place, code, modifiers| describe(&Key { down: true, place, code, modifiers });
        assert_eq!(key(4, 'q' as u32, 0).logical_key, LogicalKey::Character('q'));
        assert_eq!(key(4, 'q' as u32, 0).physical_key, PhysicalKey::KeyA);
        assert_eq!(key(82, 1 << 30 | 82, 0).logical_key, LogicalKey::Named(NamedKey::ArrowUp));
        assert_eq!(key(92, 0, 0).logical_key, LogicalKey::Named(NamedKey::ArrowLeft));
        assert_eq!(key(92, 0, crate::keys::NUM_LOCK).logical_key, LogicalKey::Character('4'));
        for place in 0..=300 {
            key(place, u32::MAX, 0);
        }
    }
}
