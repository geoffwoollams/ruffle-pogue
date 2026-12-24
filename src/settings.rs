//! What --set takes.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::keys;

struct Setting {
    name: &'static str,
    values: &'static [&'static str], // none: a text
    default: &'static str,
    about: &'static str,
}

const fn choice(name: &'static str, values: &'static [&'static str], default: &'static str, about: &'static str) -> Setting {
    Setting { name, values, default, about }
}

const SWITCH: &[&str] = &["on", "off"];
const STICK: &[&str] = &["arrows", "wasd", "pointer", "off"];

const SETTINGS: &[Setting] = &[
    choice("quality", &["low", "medium", "high", "best", "game"], "best", "how smooth edges are; game: as the game asks"),
    choice("scale", &["fit", "exact", "stretch"], "fit", "fit: as large as the window allows; exact: the game's own size; stretch: all of the window"),
    choice("left_stick", STICK, "arrows", "what the left stick is"),
    choice("right_stick", STICK, "pointer", "what the right stick is"),
    choice("pointer_speed", &["slow", "normal", "fast"], "normal", "how fast a stick moves the pointer"),
    choice("p2_left_stick", STICK, "wasd", "what player 2's left stick is"),
    choice("p2_right_stick", STICK, "off", "what player 2's right stick is"),
    choice("address", &["web", "file"], "web", "what the game is told of where it is; web: http://localhost/, file: a file on this computer, without its real folder"),
    choice("variables", &[], "", "what the web page gave the game: name=value&name=value"),
    choice("memory", &["1", "2", "4", "8"], "4", "the most a game may use, in GB"),
    choice("show_fps", SWITCH, "off", "the pictures a second, in a corner"),
    choice("volume", &[], "last", "0 to 100; last: as it was the last time"),
    choice("graphics_card", &["auto", "fast", "saving"], "auto", "which, where there are two"),
];

/// A controller's buttons by their place, and what each is for player 1 and player 2
pub const BUTTONS: &[(&str, &str, &str)] = &[
    ("button_a", "space", "f"),
    ("button_b", "x", "g"),
    ("button_x", "z", "q"),
    ("button_y", "c", "e"),
    ("button_back", "escape", "escape"),
    ("button_start", "enter", "enter"),
    ("button_l3", "off", "off"),
    ("button_r3", "click", "off"),
    ("button_lb", "shift", "r"),
    ("button_rb", "ctrl", "t"),
    ("button_up", "up", "w"),
    ("button_down", "down", "s"),
    ("button_left", "left", "a"),
    ("button_right", "right", "d"),
    ("button_lt", "right_click", "off"),
    ("button_rt", "click", "off"),
];

static CHOSEN: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

fn button(name: &str) -> Option<&'static str> {
    let (name, second) = name.strip_prefix("p2_").map_or((name, false), |n| (n, true));
    BUTTONS.iter().find(|(known, ..)| *known == name).map(|(_, one, two)| if second { *two } else { *one })
}

pub fn set(text: &str) -> Result<(), String> {
    let (name, value) = text.split_once('=').ok_or_else(|| format!("--set takes NAME=VALUE, not {text}"))?;
    if button(name).is_some() {
        if press(value).is_none() {
            return Err(format!("{name} is a key's name, click, right_click or off, not {value}"));
        }
    } else {
        let known = SETTINGS.iter().find(|s| s.name == name).ok_or_else(|| format!("there is no setting {name}"))?;
        let good = match name {
            "volume" => value == "last" || value.parse::<u8>().is_ok_and(|v| v <= 100),
            "variables" => value.len() <= 16384,
            _ => known.values.contains(&value),
        };
        if !good {
            let can = if known.values.is_empty() { known.about.to_owned() } else { known.values.join(", ") };
            return Err(format!("{name} can't be {value}: {can}"));
        }
    }
    CHOSEN.lock().unwrap().insert(name.into(), value.into());
    Ok(())
}

pub fn get(name: &str) -> String {
    if let Some(value) = CHOSEN.lock().unwrap().get(name) {
        return value.clone();
    }
    let default = button(name).or_else(|| SETTINGS.iter().find(|s| s.name == name).map(|s| s.default));
    default.unwrap_or_else(|| panic!("no setting {name}")).into()
}

pub fn on(name: &str) -> bool {
    get(name) == "on"
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Press {
    Nothing,
    Key(u16),
    Mouse(u8),
}

/// What a button's setting says it does
pub fn press(value: &str) -> Option<Press> {
    match value {
        "off" => Some(Press::Nothing),
        "click" => Some(Press::Mouse(1)),
        "right_click" => Some(Press::Mouse(3)),
        _ => keys::place(value).map(Press::Key),
    }
}

pub fn list() -> Value {
    let mut all: Vec<Value> = SETTINGS
        .iter()
        .map(|s| {
            let mut one = json!({"name": s.name, "default": s.default, "about": s.about});
            if s.values.is_empty() {
                one["text"] = true.into();
            } else {
                one["values"] = s.values.into();
            }
            one
        })
        .collect();
    for (start, player) in [("", 1), ("p2_", 2)] {
        for (name, one, two) in BUTTONS {
            all.push(json!({
                "name": format!("{start}{name}"),
                "default": if player == 1 { one } else { two },
                "about": format!("what this button of player {player}'s controller is: a key's name, click, right_click or off"),
                "text": true,
            }));
        }
    }
    all.push(json!({"name": "--only-players", "default": "off", "option": true, "about": "this copy uses only the devices --player names"}));
    Value::Array(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_checked() {
        for good in ["quality=low", "button_a=click", "p2_button_y=numpad_4", "address=file", "volume=0", "variables=a=b&c=d"] {
            assert_eq!(set(good), Ok(()), "{good}");
        }
        assert_eq!((get("button_a"), get("variables"), get("scale")), ("click".into(), "a=b&c=d".into(), "fit".into()));
        for bad in ["quality=8k", "button_a=whatever", "address=http://example.com/", "volume=101", "nothing=1", "quality"] {
            assert!(set(bad).is_err(), "{bad}");
        }
        for (name, one, two) in BUTTONS {
            assert!(press(one).is_some() && press(two).is_some(), "{name}");
        }
    }
}
