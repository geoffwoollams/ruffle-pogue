//! ruffle-pogue: Flash and Shockwave games in a window of their own, for Pogue to run games with.
//!
//! There are two processes. This one has the window, the sound, the controllers and the saves, and never reads a game's
//! file (window.rs). The other reads and runs the game, shut in so that a hostile one gets nowhere (player.rs, confine.rs).

mod child;
mod common;
mod confine;
#[cfg(feature = "escape")]
mod escape;
mod flash;
mod fonts;
mod gles;
mod graphics;
mod input;
mod inside;
mod keys;
mod memory;
mod movie;
mod overlay;
mod place;
mod player;
mod saves;
mod script;
mod settings;
mod shockwave;
mod watch;
mod window;
mod wire;

use common::{Problem, problem};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

#[global_allocator]
static MEMORY: memory::Counted = memory::Counted;

const USAGE: &str = "ruffle-pogue runs Flash and Shockwave games.

  ruffle-pogue info PATH                the games at PATH, as JSON
  ruffle-pogue saves PATH               where a game's saves are in the data folder, as JSON
  ruffle-pogue settings                 what --set takes, as JSON
  ruffle-pogue controllers              the controllers plugged in, as JSON
  ruffle-pogue launch PATH [OPTION...]  runs a game until it is closed
      --title NAME         the window's title
      --player DEVICE=N    gives a controller's id, or keyboard, to player N; the rest are player 1's
      --only-players       the rest are nobody's: this copy ignores them, the keyboard and mouse included
      --windowed           starts in a window rather than full screen
      --set NAME=VALUE     a setting
  ruffle-pogue version
  ruffle-pogue update                   gets the newest release and puts it in this one's place
";

fn main() {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let words: Vec<&OsStr> = arguments.iter().map(|a| a.as_os_str()).collect();
    // The other process: this program again
    match &words[..] {
        [word] if *word == "player" => player::run(),
        [word, path, skip] if *word == "look" => player::look(Path::new(path), skip.to_string_lossy().parse().unwrap_or(0)),
        _ => {}
    }
    let status = match std::panic::catch_unwind(|| command(&words)) {
        Ok(Ok(status)) => status,
        Ok(Err(problem)) => common::fail(&problem),
        Err(_) => common::fail(&problem("crashed", "the program stopped by mistake")),
    };
    std::process::exit(status)
}

fn command(words: &[&OsStr]) -> Result<i32, Problem> {
    let usage = || {
        eprint!("{USAGE}");
        Ok(2)
    };
    let Some((command, rest)) = words.split_first() else { return usage() };
    let mut launch = window::Launch { path: PathBuf::new(), title: String::new(), windowed: false, input: Default::default() };
    let mut paths = Vec::new();
    let mut wrong = None;
    let mut rest = rest.iter();
    while let Some(word) = rest.next() {
        match word.to_str() {
            Some("--windowed") => launch.windowed = true,
            Some("--only-players") => launch.input.only_players(),
            Some(option @ ("--title" | "--player" | "--set")) => {
                let Some(value) = rest.next() else { return usage() };
                let value = value.to_string_lossy();
                match option {
                    "--title" => launch.title = value.into_owned(),
                    "--player" => launch.input.add_player(&value)?,
                    _ => wrong = wrong.or(settings::set(&value).err()),
                }
            }
            Some(other) if other.starts_with("--") => return usage(),
            _ => paths.push(PathBuf::from(word)),
        }
    }
    match (command.to_str().unwrap_or_default(), &paths[..]) {
        ("version", []) => println!("{}", env!("RUFFLE_POGUE_VERSION")),
        // Before anything of a game is read, and in this process: a player's can't start programs or write files
        ("update", []) if words.len() == 1 => return Ok(pogue_update::update("ruffle-pogue", env!("RUFFLE_POGUE_VERSION"))),
        ("settings", []) => common::print(&settings::list()),
        ("controllers", []) => input::print()?,
        ("info", [path]) => common::print(&window::Look::begin(path)?.games()?.into()),
        ("saves", [path]) => {
            let ids: Vec<_> = window::Look::begin(path)?.games()?.iter().filter_map(window::checked_id).map(|id| saves::relative(&id).to_string_lossy().into_owned()).collect();
            common::print(&serde_json::json!({"saves": ids, "shared": false}));
        }
        ("launch", [path]) => {
            if let Some(wrong) = wrong {
                return Err(problem("bad-setting", wrong));
            }
            launch.path = path.clone();
            window::play(launch)?;
        }
        _ => return usage(),
    }
    Ok(0)
}
