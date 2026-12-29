//! pogue-overlay's C interface: the menu and the title bar. Its Rust part is linked in with it.

use sdl3_sys::everything::{SDL_Event, SDL_Window};
use std::ffi::{c_char, c_void};

// (what follows is only declared here: this keeps the crate that has it)
pub use pogue_overlay as _;

pub enum Overlay {}
pub enum Helper {}

#[repr(C)]
pub struct Settings {
    pub size: u32,
    pub color: u32,
    pub language: *const c_char,
    pub title: *const c_char,
    pub icon: *const c_char,
    pub logo: *const c_char,
    pub gamertag: *const c_char,
    pub gamerpic: *const c_char,
    pub font: *const c_char,
    pub log: Option<extern "C" fn(*mut c_void, *const c_char)>,
    pub user: *mut c_void,
    pub disconnect: i32,
    pub theme: i32,
    pub menu: bool,
    pub bar: bool,
    pub pause: bool,
    pub pause_item: bool,
    pub motion: bool,
}

#[repr(C)]
#[derive(Default)]
pub struct Action {
    pub kind: i32,
    pub a: i32,
    pub b: i32,
    pub x: f32,
    pub y: f32,
}

pub const MENU_OPENED: i32 = 1;
pub const MENU_CLOSED: i32 = 2;
pub const SET_PAUSED: i32 = 3;
pub const SET_VOLUME: i32 = 7;
pub const SCREENSHOT: i32 = 8;
pub const HOST_ITEM: i32 = 9;
pub const QUIT: i32 = 10;

#[repr(C)]
pub struct Layer {
    pub id: i32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub pixel_width: i32,
    pub pixel_height: i32,
    pub pixels: *const u32,
    pub generation: u32,
    pub opacity: f32,
    pub changed_x: i32,
    pub changed_y: i32,
    pub changed_width: i32,
    pub changed_height: i32,
}

#[repr(C)]
pub struct Item {
    pub id: u32,
    pub text: *const c_char,
    pub detail: *const c_char,
    pub choices: *const *const c_char,
    pub choice_count: i32,
    pub chosen: i32,
    pub disabled: bool,
}

unsafe extern "C" {
    pub fn pogue_overlay_settings_init(settings: *mut Settings);
    pub fn pogue_overlay_new(settings: *const Settings) -> *mut Overlay;
    pub fn pogue_overlay_free(overlay: *mut Overlay);
    pub fn pogue_overlay_layers(overlay: *mut Overlay, layers: *mut Layer) -> i32;
    pub fn pogue_overlay_next_change(overlay: *mut Overlay) -> i32;
    pub fn pogue_overlay_picture_rect(overlay: *mut Overlay, x: *mut i32, y: *mut i32, width: *mut i32, height: *mut i32);
    pub fn pogue_overlay_bar_height(overlay: *mut Overlay) -> i32;
    pub fn pogue_overlay_spot(overlay: *mut Overlay, x: f32, y: f32) -> i32;
    pub fn pogue_overlay_has_input(overlay: *mut Overlay) -> bool;
    pub fn pogue_overlay_open(overlay: *mut Overlay);
    pub fn pogue_overlay_close(overlay: *mut Overlay);
    pub fn pogue_overlay_set_volume(overlay: *mut Overlay, volume: i32);
    pub fn pogue_overlay_set_screenshot(overlay: *mut Overlay, can: bool);
    pub fn pogue_overlay_screenshot_result(overlay: *mut Overlay, worked: bool);
    pub fn pogue_overlay_set_item(overlay: *mut Overlay, item: *const Item);
    pub fn pogue_overlay_remove_item(overlay: *mut Overlay, id: u32);

    pub fn pogue_overlay_sdl3_window_flags(overlay: *mut Overlay) -> u64;
    pub fn pogue_overlay_sdl3_attach(overlay: *mut Overlay, window: *mut SDL_Window) -> *mut Helper;
    pub fn pogue_overlay_sdl3_give(helper: *mut Helper, ids: *const *const c_char, count: i32);
    pub fn pogue_overlay_sdl3_detach(helper: *mut Helper);
    pub fn pogue_overlay_sdl3_event(helper: *mut Helper, event: *const SDL_Event) -> bool;
    pub fn pogue_overlay_sdl3_update(helper: *mut Helper);
    pub fn pogue_overlay_sdl3_next_action(helper: *mut Helper, action: *mut Action) -> bool;
}
