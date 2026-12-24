//! For tests: RUFFLE_POGUE_SCRIPT names a file with what a player does, and when, in sixtieths of a second since the game
//! began. A line is `600 press a`, or `+60 key Up 30` for that long after the line before.

use sdl3_sys::everything::*;
use std::collections::VecDeque;

use crate::common::{Problem, log, problem};
use crate::input::c;

pub struct Script {
    commands: VecDeque<(u64, Vec<String>)>,
    pads: Vec<*mut SDL_Joystick>,
    count: usize,
    /// when its time began
    pub began: Option<std::time::Instant>,
}

const BUTTONS: [&str; 15] = ["a", "b", "x", "y", "back", "guide", "start", "l3", "r3", "lb", "rb", "up", "down", "left", "right"];
const AXES: [&str; 6] = ["lx", "ly", "rx", "ry", "lt", "rt"];

fn add_pad(number: usize) -> *mut SDL_Joystick {
    unsafe {
        let mut pad: SDL_VirtualJoystickDesc = std::mem::zeroed();
        pad.version = size_of::<SDL_VirtualJoystickDesc>() as u32;
        pad.r#type = SDL_JOYSTICK_TYPE_GAMEPAD.0 as u16;
        (pad.vendor_id, pad.product_id) = (0xFFFF, 0xFFFF);
        pad.naxes = AXES.len() as u16;
        pad.nbuttons = BUTTONS.len() as u16;
        let name = c(&format!("Script {}", number + 1));
        pad.name = name.as_ptr();
        SDL_OpenJoystick(SDL_AttachVirtualJoystick(&pad))
    }
}

impl Script {
    pub fn read() -> Result<Option<Script>, Problem> {
        let Some(path) = std::env::var_os("RUFFLE_POGUE_SCRIPT").filter(|p| !p.is_empty()) else { return Ok(None) };
        let text = std::fs::read_to_string(path).map_err(|_| problem("bad-script", "RUFFLE_POGUE_SCRIPT can't be read"))?;
        let (mut commands, mut turn, mut count) = (Vec::new(), 0u64, 1);
        for line in text.lines() {
            let mut words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
            if words.first().is_none_or(|w| w.starts_with('#')) {
                continue;
            }
            if let Ok(number) = words[0].trim_start_matches('+').parse::<u64>() {
                turn = if words[0].starts_with('+') { turn + number } else { number };
                words.remove(0);
            }
            let Some(first) = words.first().cloned() else { continue };
            let time = |at: usize| words.get(at).and_then(|w| w.parse().ok()).unwrap_or(6u64);
            let mut both = |down: &str, up: &str, length: u64| {
                for (at, what) in [(turn, down), (turn + length, up)] {
                    let mut each = words.clone();
                    each[0] = what.into();
                    commands.push((at, each));
                }
            };
            match first.as_str() {
                "pads" => count = time(1) as usize,
                "press" => both("hold", "release", time(2)),
                "key" => both("keydown", "keyup", time(2)),
                "click" => both("mousedown", "mouseup", 4),
                _ => commands.push((turn, words)),
            }
        }
        commands.sort_by_key(|(at, _)| *at);
        unsafe { SDL_SetHint(SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS, c"1".as_ptr()) };
        Ok(Some(Script { commands: commands.into(), pads: vec![], count: count.min(4), began: None }))
    }

    pub fn start(&mut self) {
        self.pads = (0..self.count).map(add_pad).collect();
        for pad in 0..self.count {
            self.set(&format!("{}:lt", pad + 1), 0.0);
            self.set(&format!("{}:rt", pad + 1), 0.0);
        }
        unsafe { SDL_UpdateJoysticks() };
    }

    /// The next command that is due at this turn, if it isn't one for a controller
    pub fn next(&mut self, turn: u64) -> Option<Vec<String>> {
        while self.commands.front().is_some_and(|(at, _)| *at <= turn) {
            let (_, words) = self.commands.pop_front()?;
            let value = words.get(2).and_then(|v| v.parse().ok());
            match (words[0].as_str(), words.get(1)) {
                ("hold", Some(name)) => self.set(name, 1.0),
                ("axis", Some(name)) => self.set(name, value.unwrap_or(0.0)),
                ("release", Some(name)) => self.set(name, 0.0),
                ("unplug", _) => unsafe {
                    SDL_DetachVirtualJoystick(SDL_GetJoystickID(self.pads[0]));
                },
                ("plug", _) => self.pads[0] = add_pad(0),
                _ => return Some(words),
            }
        }
        None
    }

    /// A button or axis as [PAD:]NAME
    fn set(&mut self, name: &str, value: f32) {
        let (pad, name) = name.split_once(':').map_or((0, name), |(pad, name)| (pad.parse::<usize>().unwrap_or(1).saturating_sub(1), name));
        let Some(pad) = self.pads.get(pad).copied() else { return };
        unsafe {
            if let Some(button) = BUTTONS.iter().position(|b| *b == name) {
                SDL_SetJoystickVirtualButton(pad, button as i32, value != 0.0);
            } else if let Some(axis) = AXES.iter().position(|a| *a == name) {
                // A trigger at rest is at the least end of its axis
                let value = if axis >= 4 { value * 2.0 - 1.0 } else { value };
                SDL_SetJoystickVirtualAxis(pad, axis as i32, (value.clamp(-1.0, 1.0) * 32767.0) as i16);
            } else {
                log(format!("error script: no button {name}"));
            }
        }
    }
}
