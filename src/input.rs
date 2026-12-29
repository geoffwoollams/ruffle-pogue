//! Controllers: which is which, whose they are, and what their buttons are in a game made for a keyboard and a mouse.

use sdl3_sys::everything::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{CStr, CString, c_char};
use std::path::{Path, PathBuf};

use crate::common::{Problem, log, problem};
use crate::overlay::{Helper, pogue_overlay_sdl3_give};
use crate::settings::{self, BUTTONS, Press};

pub fn text(at: *const c_char) -> String {
    if at.is_null() { String::new() } else { unsafe { CStr::from_ptr(at) }.to_string_lossy().into_owned() }
}

pub fn sdl_error() -> String {
    text(SDL_GetError())
}

/// Every controller seen since the start, also one that is unplugged now: its id waits for it
#[derive(Clone, Default, Debug)]
struct Known {
    id: String,
    model: String,
    /// empty: it has none
    serial: String,
    /// where it is plugged in; empty: the system doesn't say
    place: String,
    /// 0: unplugged
    joystick: u32,
    /// unplugged, and SDL will only say so later
    gone: bool,
}

/// The line that starts with `name`, without it
fn line(path: &Path, name: &str) -> String {
    let file = std::fs::read(path).unwrap_or_default();
    String::from_utf8_lossy(&file).lines().find_map(|l| l.strip_prefix(name).map(str::to_owned)).unwrap_or_default()
}

/// What the system says of a controller without opening it. Its number there changes each time it is plugged in, and the
/// order SDL finds them in can too, but not these
fn look(joystick: u32) -> Known {
    let id = SDL_JoystickID(joystick);
    let guid = unsafe { SDL_GetJoystickGUIDForID(id) };
    let mut known = Known { joystick, gone: guid.data.iter().all(|b| *b == 0), ..Default::default() };
    if known.gone {
        return known;
    }
    known.model = guid.data.iter().map(|b| format!("{b:02x}")).collect();
    let node = Path::new(&text(unsafe { SDL_GetJoystickPathForID(id) })).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let device = if node.starts_with("event") {
        let device = Path::new("/sys/class/input").join(&node).join("device");
        known.serial = line(&device.join("uniq"), "");
        known.place = line(&device.join("phys"), "");
        device
    } else if node.starts_with("hidraw") {
        let device = Path::new("/sys/class/hidraw").join(&node).join("device");
        known.serial = line(&device.join("uevent"), "HID_UNIQ=");
        known.place = line(&device.join("uevent"), "HID_PHYS=");
        device
    } else {
        PathBuf::new()
    };
    // it has none, and says 000000
    if known.serial.chars().all(|c| "0:-. ".contains(c)) {
        known.serial.clear();
    }
    if device.as_os_str().is_empty() {
        return known;
    }
    // Else it would take a number here and not in another copy
    known.gone = device.ancestors().nth(2).is_some_and(Path::exists) && !device.exists();
    // Several on one receiver have the same place, and an interface each: 1-2:1.0
    for part in device.canonicalize().unwrap_or_default().iter().map(|p| p.to_string_lossy()) {
        if part.starts_with(|c: char| c.is_ascii_digit()) && part.contains('-') && part.contains(':') {
            known.place += &format!(" {part}");
        }
    }
    known
}

fn order(k: &Known) -> (String, String, String) {
    (k.model.clone(), k.serial.clone(), k.place.clone())
}

/// All that are plugged in, in an order that is the same in every program that looks now
fn look_at_all() -> Vec<Known> {
    let mut count = 0;
    let ids = unsafe { SDL_GetGamepads(&mut count) };
    if ids.is_null() {
        return vec![];
    }
    let ids_now: Vec<u32> = (0..count as usize).map(|i| unsafe { (*ids.add(i)).0 }).collect();
    unsafe { SDL_free(ids.cast()) };
    let mut all: Vec<Known> = ids_now.into_iter().map(look).filter(|k| !k.gone).collect();
    all.sort_by_key(order);
    all
}

/// The names that controllers go by
#[derive(Default)]
struct Names {
    known: Vec<Known>,
    /// plugged in, and it can't be told yet which of several that are away each is
    unsure: Vec<Known>,
    only: bool,
}

impl Names {
    /// Which of the controllers that were unplugged this one is
    fn returned(&self, now: &Known) -> Option<usize> {
        let only = |fits: &dyn Fn(&Known) -> bool| {
            let mut found = self.known.iter().enumerate().filter(|(_, k)| k.joystick == 0 && k.model == now.model && fits(k)).map(|(i, _)| i);
            found.next().filter(|_| found.next().is_none())
        };
        if let Some(same) = only(&|k| k.serial == now.serial && k.place == now.place && !(k.serial.is_empty() && k.place.is_empty())) {
            return Some(same);
        }
        if now.serial.is_empty() {
            // In another socket. With two of them away there is no telling which it is
            if let Some(moved) = only(&|_| true).filter(|i| self.known[*i].serial.is_empty()) {
                return Some(moved);
            }
        } else if let Some(moved) = only(&|k| k.serial == now.serial) {
            return Some(moved);
        }
        if self.only {
            return None;
        }
        self.known.iter().position(|k| k.joystick == 0 && k.model == now.model)
    }

    /// The controller's model, and which of several alike it is
    fn name(&mut self, now: &Known) -> String {
        if let Some(before) = self.returned(now) {
            let id = self.known[before].id.clone();
            self.known[before] = Known { id: id.clone(), ..now.clone() };
            return id;
        }
        let mut id = now.model.clone();
        let mut count = 2;
        while self.known.iter().any(|k| k.id == id) {
            id = format!("{}#{count}", now.model);
            count += 1;
        }
        self.known.push(Known { id: id.clone(), ..now.clone() });
        id
    }

    /// The ones that are away and could be this one, as far as can be told
    fn away(&self, now: &Known) -> Vec<usize> {
        (0..self.known.len()).filter(|i| alike(&self.known[*i], now) && self.known[*i].joystick == 0).collect()
    }

    /// One more is plugged in. Gives those that have a name now
    fn add(&mut self, now: Known) -> Vec<(Known, String)> {
        let same = |k: &Known| k.joystick == now.joystick;
        if now.gone || self.known.iter().any(same) || self.unsure.iter().any(same) {
            return vec![];
        }
        let mut named = Vec::new();
        if self.only && self.returned(&now).is_none() && !self.away(&now).is_empty() {
            log(format!("controller: {}, which of those that are away isn't known yet", now.model));
            self.unsure.push(now.clone());
        } else {
            let id = self.name(&now);
            named.push((now.clone(), id));
        }
        // Once as many are back as were away they are what they were, in the same order
        let mut away = self.away(&now);
        let mut back: Vec<Known> = self.unsure.iter().filter(|k| alike(k, &now)).cloned().collect();
        if back.is_empty() || back.len() < away.len() {
            return named;
        }
        self.unsure.retain(|k| !alike(k, &now));
        away.sort_by_key(|i| order(&self.known[*i]));
        back.sort_by_key(order);
        let ids: Vec<String> = away.iter().map(|i| self.known[*i].id.clone()).collect();
        for ((at, id), now) in away.iter().zip(&ids).zip(&back) {
            self.known[*at] = Known { id: id.clone(), ..now.clone() };
        }
        for (i, now) in back.into_iter().enumerate() {
            let id = ids.get(i).cloned().unwrap_or_else(|| self.name(&now));
            named.push((now, id));
        }
        named
    }

    fn remove(&mut self, joystick: u32) {
        for known in self.known.iter_mut().filter(|k| k.joystick == joystick) {
            known.joystick = 0;
        }
        self.unsure.retain(|k| k.joystick != joystick);
    }
}

fn alike(a: &Known, b: &Known) -> bool {
    a.model == b.model && a.serial == b.serial
}

struct Device {
    gamepad: *mut SDL_Gamepad,
    port: usize,
    buttons: u32,
    axes: [i32; 6],
    /// what the sticks point to now, so that one held near the edge doesn't flicker
    sticks: [Press; 4],
}

#[derive(Default)]
pub struct Input {
    /// a device's id, and its player from 0
    players: HashMap<String, usize>,
    names: Names,
    devices: BTreeMap<u32, Device>,
    /// for each player, by the bits of `Device::buttons`
    buttons: [Vec<Press>; 2],
    sticks: [[String; 2]; 2],
    speed: f32,
}

pub const PLAYERS: usize = 8;
const LEFT_TRIGGER: usize = 14;
const RIGHT_TRIGGER: usize = 15;

/// The place in BUTTONS of one of SDL's
fn place(button: u8) -> Option<usize> {
    let all = [
        SDL_GAMEPAD_BUTTON_SOUTH, SDL_GAMEPAD_BUTTON_EAST, SDL_GAMEPAD_BUTTON_WEST, SDL_GAMEPAD_BUTTON_NORTH, SDL_GAMEPAD_BUTTON_BACK,
        SDL_GAMEPAD_BUTTON_START, SDL_GAMEPAD_BUTTON_LEFT_STICK, SDL_GAMEPAD_BUTTON_RIGHT_STICK, SDL_GAMEPAD_BUTTON_LEFT_SHOULDER,
        SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER, SDL_GAMEPAD_BUTTON_DPAD_UP, SDL_GAMEPAD_BUTTON_DPAD_DOWN, SDL_GAMEPAD_BUTTON_DPAD_LEFT,
        SDL_GAMEPAD_BUTTON_DPAD_RIGHT,
    ];
    all.iter().position(|b| b.0 == button as i32)
}

impl Input {
    /// `--player DEVICE=N`
    pub fn add_player(&mut self, value: &str) -> Result<(), Problem> {
        let found = value.rsplit_once('=').and_then(|(id, n)| Some((id, n.parse::<usize>().ok()?))).filter(|(id, n)| !id.is_empty() && (1..=PLAYERS).contains(n));
        let (id, player) = found.ok_or_else(|| problem("bad-player", format!("--player takes DEVICE=N, with N from 1 to {PLAYERS}, not {value}")))?;
        self.players.insert(id.into(), player - 1);
        Ok(())
    }

    pub fn only_players(&mut self) {
        self.names.only = true;
    }

    pub fn has_keyboard(&self) -> bool {
        !self.names.only || self.players.contains_key("keyboard")
    }

    pub fn prepare(&self) {
        // The window of another copy may be the one in front
        if self.names.only {
            unsafe { SDL_SetHintWithPriority(SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS, c"1".as_ptr(), SDL_HINT_OVERRIDE) };
        }
    }

    /// After that, and before SDL looks for controllers. The helper has SDL keep to those that are this copy's now
    pub fn share(&self, helper: *mut Helper) {
        if self.names.only {
            let ids: Vec<CString> = self.players.keys().map(|id| c(id)).collect();
            let at: Vec<*const c_char> = ids.iter().map(|id| id.as_ptr()).collect();
            unsafe { pogue_overlay_sdl3_give(helper, at.as_ptr(), at.len() as i32) };
        }
    }

    pub fn open(&mut self) {
        for (player, start) in ["", "p2_"].into_iter().enumerate() {
            self.buttons[player] = BUTTONS.iter().map(|(name, ..)| settings::press(&settings::get(&format!("{start}{name}"))).unwrap_or(Press::Nothing)).collect();
            self.sticks[player] = [settings::get(&format!("{start}left_stick")), settings::get(&format!("{start}right_stick"))];
        }
        self.speed = match settings::get("pointer_speed").as_str() {
            "slow" => 0.45,
            "fast" => 1.5,
            _ => 0.85,
        };
        for each in look_at_all() {
            self.add(each);
        }
    }

    fn add(&mut self, now: Known) {
        for (now, id) in self.names.add(now) {
            let joystick = SDL_JoystickID(now.joystick);
            let name = text(unsafe { SDL_GetGamepadNameForID(joystick) });
            // Of a Bluetooth one, which has a serial number, it is this computer's address: not for a log
            let at = if now.serial.is_empty() && !now.place.is_empty() { format!("; at {}", now.place) } else { String::new() };
            if self.names.only && !self.players.contains_key(&id) {
                // Not opened, so nothing comes from it
                log(format!("controller: {id}, {name}, not for this copy{at}"));
                continue;
            }
            let gamepad = unsafe { SDL_OpenGamepad(joystick) };
            if gamepad.is_null() {
                log(format!("warning controller: {id} can't be opened: {}", sdl_error()));
                continue;
            }
            let port = self.players.get(&id).copied().unwrap_or(0);
            log(format!("controller: {id}, {name}, player {}{at}", port + 1));
            self.devices.insert(now.joystick, Device { gamepad, port, buttons: 0, axes: [0; 6], sticks: [Press::Nothing; 4] });
        }
    }

    pub fn close(&mut self) {
        for device in std::mem::take(&mut self.devices).into_values() {
            unsafe { SDL_CloseGamepad(device.gamepad) };
        }
    }

    /// Whether an event is from a device that this copy uses
    pub fn ours(&self, event: &SDL_Event) -> bool {
        if !self.names.only {
            return true;
        }
        let kind = unsafe { event.r#type };
        let within = |from: SDL_EventType, to: SDL_EventType| kind >= u32::from(from) && kind <= u32::from(to);
        if (kind >= u32::from(SDL_EVENT_KEY_DOWN) && kind < u32::from(SDL_EVENT_JOYSTICK_AXIS_MOTION))
            || within(SDL_EVENT_FINGER_DOWN, SDL_EVENT_FINGER_CANCELED)
            || within(SDL_EVENT_PEN_PROXIMITY_IN, SDL_EVENT_PEN_AXIS)
        {
            return self.has_keyboard();
        }
        if kind >= u32::from(SDL_EVENT_JOYSTICK_AXIS_MOTION) && kind < u32::from(SDL_EVENT_FINGER_DOWN) {
            // `which` is at the same place in all of them
            return kind == u32::from(SDL_EVENT_GAMEPAD_REMOVED) || self.devices.contains_key(&unsafe { event.gdevice.which.0 });
        }
        true
    }

    pub fn event(&mut self, event: &SDL_Event) {
        unsafe {
            match SDL_EventType(event.r#type as _) {
                SDL_EVENT_GAMEPAD_ADDED => {
                    if SDL_IsGamepad(event.gdevice.which) {
                        self.add(look(event.gdevice.which.0));
                    }
                }
                SDL_EVENT_GAMEPAD_REMOVED => {
                    let which = event.gdevice.which.0;
                    self.names.remove(which);
                    if let Some(device) = self.devices.remove(&which) {
                        SDL_CloseGamepad(device.gamepad);
                    }
                }
                SDL_EVENT_GAMEPAD_BUTTON_DOWN | SDL_EVENT_GAMEPAD_BUTTON_UP => {
                    if let (Some(device), Some(bit)) = (self.devices.get_mut(&event.gbutton.which.0), place(event.gbutton.button)) {
                        if event.gbutton.down { device.buttons |= 1 << bit } else { device.buttons &= !(1 << bit) }
                    }
                }
                SDL_EVENT_GAMEPAD_AXIS_MOTION => {
                    if let Some(axis) = self.devices.get_mut(&event.gaxis.which.0).and_then(|d| d.axes.get_mut(event.gaxis.axis as usize)) {
                        *axis = event.gaxis.value as i32;
                    }
                }
                _ => {}
            }
        }
    }

    pub fn let_go(&mut self) {
        for device in self.devices.values_mut() {
            device.buttons = 0;
            device.axes = [0; 6];
        }
    }

    pub fn take_up(&mut self) {
        for device in self.devices.values_mut() {
            for (i, axis) in device.axes.iter_mut().enumerate() {
                *axis = unsafe { SDL_GetGamepadAxis(device.gamepad, SDL_GamepadAxis(i as i32)) } as i32;
            }
        }
    }

    /// What is held now with all of them, as keys and mouse buttons
    pub fn held(&mut self) -> BTreeSet<Press> {
        let mut all = BTreeSet::new();
        for device in self.devices.values_mut() {
            let Some(buttons) = self.buttons.get(device.port) else { continue };
            let mut bits = device.buttons;
            for (bit, axis) in [(LEFT_TRIGGER, 4), (RIGHT_TRIGGER, 5)] {
                if device.axes[axis] > 10000 {
                    bits |= 1 << bit;
                }
            }
            all.extend(buttons.iter().enumerate().filter(|(i, _)| bits >> i & 1 != 0).map(|(_, press)| *press));
            for axis in 0..4 {
                let keys = match self.sticks[device.port][axis / 2].as_str() {
                    "arrows" => [["left", "right"], ["up", "down"]],
                    "wasd" => [["a", "d"], ["w", "s"]],
                    _ => continue,
                };
                let value = device.axes[axis];
                let key = settings::press(keys[axis % 2][(value > 0) as usize]).unwrap_or(Press::Nothing);
                let needs = if device.sticks[axis] == key { 11000 } else { 16000 };
                device.sticks[axis] = if value.abs() > needs { key } else { Press::Nothing };
                all.insert(device.sticks[axis]);
            }
        }
        all.remove(&Press::Nothing);
        all
    }

    /// Where the sticks push the pointer, in heights of the picture a second
    pub fn pointer(&self) -> (f32, f32) {
        let mut most = (0.0, 0.0);
        for device in self.devices.values() {
            let Some(sticks) = self.sticks.get(device.port) else { continue };
            for (stick, _) in sticks.iter().enumerate().filter(|(_, s)| *s == "pointer") {
                let (x, y) = (device.axes[stick * 2] as f32 / 32767.0, device.axes[stick * 2 + 1] as f32 / 32767.0);
                let far = (x * x + y * y).sqrt();
                if far > 0.18 {
                    // Slow near the middle, to aim with
                    let speed = ((far.min(1.0) - 0.18) / 0.82).powi(2) * self.speed / far;
                    most = (most.0 + x * speed, most.1 + y * speed);
                }
            }
        }
        most
    }
}

/// `controllers`
pub fn print() -> Result<(), Problem> {
    unsafe { SDL_SetHint(SDL_HINT_NO_SIGNAL_HANDLERS, c"1".as_ptr()) };
    if unsafe { !SDL_Init(SDL_INIT_GAMEPAD) } {
        return Err(problem("controllers-failed", format!("the controllers can't be read: {}", sdl_error())));
    }
    let mut names = Names::default();
    let all: Vec<_> = look_at_all().into_iter().map(|k| serde_json::json!({"id": names.name(&k), "name": text(unsafe { SDL_GetGamepadNameForID(SDL_JoystickID(k.joystick)) })})).collect();
    crate::common::print(&all.into());
    unsafe { SDL_Quit() };
    Ok(())
}

pub fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(joystick: u32, serial: &str, place: &str) -> Known {
        Known { joystick, model: "m".into(), serial: serial.into(), place: place.into(), ..Default::default() }
    }

    fn ids(named: Vec<(Known, String)>) -> Vec<String> {
        named.into_iter().map(|(_, id)| id).collect()
    }

    #[test]
    fn a_controller_keeps_its_name() {
        let mut names = Names { only: true, ..Default::default() };
        assert_eq!(ids(names.add(pad(1, "", "a"))), ["m"]);
        assert_eq!(ids(names.add(pad(2, "", "b"))), ["m#2"]);
        assert!(names.add(pad(2, "", "b")).is_empty());
        names.remove(2);
        // in another socket, the only one away
        assert_eq!(ids(names.add(pad(3, "", "c"))), ["m#2"]);
        names.remove(1);
        names.remove(3);
        // both away and in other sockets: only with both back is it known
        assert!(names.add(pad(4, "", "y")).is_empty());
        assert_eq!(names.add(pad(5, "", "x")).into_iter().map(|(k, id)| (k.joystick, id)).collect::<Vec<_>>(), [(5, "m".into()), (4, "m#2".into())]);
    }

    #[test]
    fn players() {
        let mut input = Input::default();
        for bad in ["", "x", "x=0", "x=9", "=1", "x=y"] {
            assert_eq!(input.add_player(bad).unwrap_err().code, "bad-player");
        }
        input.add_player("a=b#2=2").unwrap();
        assert_eq!(input.players["a=b#2"], 1);
    }
}
