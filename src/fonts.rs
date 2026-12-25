//! The computer's own fonts, for text whose font a game doesn't bring

use std::cell::{Cell, OnceCell};
use std::thread::JoinHandle;

pub const SANS: &[&str] = &["Arial", "Liberation Sans", "Arimo", "Helvetica", "Nimbus Sans", "DejaVu Sans", "Noto Sans"];
pub const SERIF: &[&str] = &["Times New Roman", "Liberation Serif", "Tinos", "Nimbus Roman", "DejaVu Serif", "Noto Serif"];
pub const TYPEWRITER: &[&str] = &["Courier New", "Liberation Mono", "Cousine", "Nimbus Mono PS", "DejaVu Sans Mono", "Noto Sans Mono"];

/// Which fonts there are is looked up when the first is asked for, or beside other things from `ahead` on
#[derive(Default)]
pub struct Fonts(OnceCell<fontdb::Database>, Cell<Option<JoinHandle<fontdb::Database>>>);

pub struct Found {
    pub data: Vec<u8>,
    pub index: u32,
    pub bold: bool,
    pub italic: bool,
}

fn all() -> fontdb::Database {
    let mut fonts = fontdb::Database::new();
    for folder in ["/usr/share/fonts", "/usr/local/share/fonts", "/run/current-system/sw/share/X11/fonts"] {
        fonts.load_fonts_dir(folder);
    }
    fonts
}

impl Fonts {
    /// For one that is sure to need them
    pub fn ahead() -> Self {
        Self(OnceCell::new(), Cell::new(std::thread::Builder::new().name("fonts".into()).spawn(all).ok()))
    }

    /// The font of this name (in small letters), as near as there is to bold and italic
    pub fn find(&self, name: &str, bold: bool, italic: bool) -> Option<Found> {
        let all = self.0.get_or_init(|| self.1.take().and_then(|thread| thread.join().ok()).unwrap_or_else(all));
        let family = all.faces().find_map(|face| face.families.iter().find(|(f, _)| f.to_lowercase() == name).map(|(f, _)| f.clone()))?;
        let wanted = fontdb::Query {
            families: &[fontdb::Family::Name(&family)],
            weight: if bold { fontdb::Weight::BOLD } else { fontdb::Weight::NORMAL },
            style: if italic { fontdb::Style::Italic } else { fontdb::Style::Normal },
            ..Default::default()
        };
        let face = all.face(all.query(&wanted)?)?;
        let data = match &face.source {
            fontdb::Source::File(path) => crate::common::read_file(path, 128 << 20).ok()?,
            fontdb::Source::Binary(data) | fontdb::Source::SharedFile(_, data) => data.as_ref().as_ref().to_vec(),
        };
        Some(Found { data, index: face.index, bold: face.weight > fontdb::Weight::NORMAL, italic: face.style != fontdb::Style::Normal })
    }

    /// That font, or one like it: the names that Windows and the Mac had, and what stands for them here
    pub fn find_like(&self, name: &str, bold: bool, italic: bool) -> Option<Found> {
        let name = name.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
        let like = if has(&["courier", "mono", "typewriter", "console", "monaco", "fixed"]) {
            TYPEWRITER
        } else if has(&["times", "serif", "georgia", "garamond", "palatino", "new york", "roman", "bookman"]) && !has(&["sans"]) {
            SERIF
        } else {
            SANS
        };
        self.find(&name, bold, italic).or_else(|| like.iter().find_map(|name| self.find(&name.to_lowercase(), bold, italic)))
            .or_else(|| {
                // (on a computer without fonts)
                let data: &[u8] = if bold {
                    include_bytes!("../upstream/pogue-overlay/core/fonts/latin-bold.ttf")
                } else {
                    include_bytes!("../upstream/pogue-overlay/core/fonts/latin-regular.ttf")
                };
                Some(Found { data: data.to_vec(), index: 0, bold, italic: false })
            })
    }
}
