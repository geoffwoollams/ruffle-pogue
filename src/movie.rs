//! What kind of game a file is, by its contents. A projector is a program with the movie in it: the movie is taken out, and
//! the program is never run. Everything here reads hostile bytes, and only the confined process calls it.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The largest file that is looked at
pub const MOST: u64 = 512 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Flash,
    Shockwave,
}

#[derive(Debug, PartialEq)]
pub enum Wrong {
    NotAMovie,
    Damaged,
}

/// The movie in a file: its kind, and where it is
pub fn find(file: &[u8]) -> Result<(Kind, std::ops::Range<usize>), Wrong> {
    let all = 0..file.len();
    if is_flash(file) {
        return Ok((Kind::Flash, all));
    }
    if is_shockwave(file) {
        return Ok((Kind::Shockwave, all));
    }
    let program = file.starts_with(b"MZ") || file.starts_with(b"\x7FELF") || is_mac_program(file);
    if !program {
        return Err(Wrong::NotAMovie);
    }
    // A Flash projector ends with the movie, a number that says so, and the movie's size
    if let Some(end) = file.len().checked_sub(8) {
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        if word(end) == 0xFA12_3456 {
            return match end.checked_sub(word(end + 4) as usize) {
                Some(start) if is_flash(&file[start..end]) => Ok((Kind::Flash, start..end)),
                _ => Err(Wrong::Damaged),
            };
        }
    }
    // Others have it somewhere in them. The player itself has a few small ones of its own, so the largest is it
    let mut best: Option<(Kind, std::ops::Range<usize>, usize)> = None;
    let mut tries = 0;
    for at in 0..file.len().saturating_sub(16) {
        let rest = &file[at..];
        let found = if matches!(rest[..3], [b'F' | b'C' | b'Z', b'W', b'S']) && is_flash(rest) {
            let size = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
            let packed = rest[0] != b'F';
            if !packed && size > rest.len() {
                continue;
            }
            tries += 1;
            if tries > 200 || swf::decompress_swf(rest).is_err() {
                continue;
            }
            // How long a packed one is isn't written anywhere. What follows it isn't read
            Some((Kind::Flash, at..if packed { file.len() } else { at + size }, size))
        } else if is_shockwave(rest) && !rest[8..12].iter().any(|b| *b == 0) {
            let (_, size) = shockwave_size(rest);
            if !matches!(&rest[8..12], b"LPPA" | b"APPL") && size <= rest.len() { Some((Kind::Shockwave, at..at + size, size)) } else { None }
        } else {
            None
        };
        if let Some(found) = found
            && best.as_ref().is_none_or(|best| found.2 > best.2)
        {
            best = Some(found);
        }
    }
    best.map(|(kind, range, _)| (kind, range)).ok_or(Wrong::NotAMovie)
}

fn is_flash(file: &[u8]) -> bool {
    file.len() > 12
        && matches!(file[..3], [b'F' | b'C' | b'Z', b'W', b'S'])
        && (1..=60).contains(&file[3])
        && (16..=(1 << 30)).contains(&u32::from_le_bytes(file[4..8].try_into().unwrap()))
}

fn is_shockwave(file: &[u8]) -> bool {
    file.len() > 12
        && matches!(&file[..4], b"RIFX" | b"XFIR")
        && matches!(&file[8..12], b"MV93" | b"39VM" | b"FGDM" | b"MDGF" | b"FGDC" | b"CDGF" | b"MC95" | b"59CM" | b"APPL" | b"LPPA")
}

fn shockwave_size(file: &[u8]) -> (bool, usize) {
    let size: [u8; 4] = file[4..8].try_into().unwrap();
    let little = file[0] == b'X';
    (little, (if little { u32::from_le_bytes(size) } else { u32::from_be_bytes(size) } as usize).saturating_add(8))
}

fn is_mac_program(file: &[u8]) -> bool {
    matches!(file.first_chunk::<4>(), Some([0xCA, 0xFE, 0xBA, 0xBE] | [0xFE, 0xED, 0xFA, 0xCE] | [0xCE, 0xFA, 0xED, 0xFE] | [0xCF, 0xFA, 0xED, 0xFE]))
}

/// The key of a game: of the movie, not of a program around it
pub fn id(kind: Kind, movie: &[u8]) -> String {
    let sum = Sha256::digest(movie);
    let start = match kind {
        Kind::Flash => "SWF",
        Kind::Shockwave => "DCR",
    };
    format!("{start}-{}", sum[..8].iter().map(|b| format!("{b:02X}")).collect::<String>())
}

/// A name for people from a file's: "my_game-2.swf" is "my game 2"
pub fn name(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let spaced: String = if stem.contains(' ') { stem.into_owned() } else { stem.replace(['_', '-', '+', '.'], " ").replace("%20", " ") };
    let name = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut letters = name.chars();
    match letters.next() {
        Some(first) if !name.chars().any(char::is_uppercase) => first.to_uppercase().chain(letters).collect(),
        Some(_) => name,
        None => "Game".into(),
    }
}

/// All there is to say of a file for `info`, or why it isn't a game
pub fn describe(path: &Path, file: &[u8]) -> Result<Value, Wrong> {
    let (kind, range) = find(file)?;
    let movie = &file[range.clone()];
    let mut about = json!({
        "path": path.to_string_lossy(),
        "name": name(path),
        "id": id(kind, movie),
        "kind": match kind { Kind::Flash => "flash", Kind::Shockwave => "shockwave" },
        "system": match kind { Kind::Flash => "flash", Kind::Shockwave => "shockwave" },
        "projector": range.start > 0,
    });
    match kind {
        Kind::Flash => {
            let swf = swf::decompress_swf(movie).map_err(|_| Wrong::Damaged)?;
            let size = swf.header.stage_size();
            about["version"] = swf.header.version().into();
            about["width"] = (size.width().to_pixels().max(0.0) as u32).into();
            about["height"] = (size.height().to_pixels().max(0.0) as u32).into();
            about["complete"] = (swf.data.len() as i64 + 64 >= swf.header.uncompressed_len() as i64).into();
        }
        Kind::Shockwave => {
            let read = vm_rust::director::file::read_director_file_bytes(&movie.to_vec(), "movie", "file:///game/").map_err(|_| Wrong::Damaged)?;
            let config = &read.config;
            // Director's own number, of which 1201 is 10
            about["version"] = (vm_rust::director::utils::human_version(config.director_version) / 100).into();
            about["width"] = config.movie_right.saturating_sub(config.movie_left).into();
            about["height"] = config.movie_bottom.saturating_sub(config.movie_top).into();
            about["complete"] = (shockwave_size(movie).1 <= movie.len() + 64).into();
        }
    }
    Ok(about)
}

/// The files at a path that may be games, by their names and nothing else
pub fn files(path: &Path) -> Vec<PathBuf> {
    if !path.is_dir() {
        return vec![path.to_owned()];
    }
    let mut found = Vec::new();
    let mut folders = vec![(path.to_owned(), 0)];
    while let Some((folder, depth)) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let (Ok(kind), path) = (entry.file_type(), entry.path()) else { continue };
            if entry.file_name().as_encoded_bytes().starts_with(b".") || found.len() >= 20_000 {
                continue;
            }
            if kind.is_dir() && depth < 12 {
                folders.push((path, depth + 1));
            } else if (kind.is_file() || (kind.is_symlink() && path.is_file()))
                && path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["swf", "exe", "dcr", "dir", "dxr"].contains(&e.to_ascii_lowercase().as_str()))
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn swf(frames: u16) -> Vec<u8> {
        let mut body = vec![0x78, 0, 5, 0x5F, 0, 0, 0x0F, 0xA0, 0, 0, 12];
        body.extend(frames.to_le_bytes());
        body.extend([0x40, 0, 0, 0]);
        let mut file = b"FWS\x06".to_vec();
        file.extend((body.len() as u32 + 8).to_le_bytes());
        file.extend(body);
        file
    }

    #[test]
    fn projectors_give_their_movie() {
        let movie = swf(1);
        assert_eq!(find(&movie), Ok((Kind::Flash, 0..movie.len())));
        let mut projector = b"MZ".to_vec();
        projector.resize(5000, 7);
        let start = projector.len();
        projector.extend(&movie);
        let end = projector.len();
        projector.extend(0xFA12_3456u32.to_le_bytes());
        projector.extend((movie.len() as u32).to_le_bytes());
        assert_eq!(find(&projector), Ok((Kind::Flash, start..end)));
        // a size that leads out of the file
        projector.truncate(end + 4);
        projector.extend(u32::MAX.to_le_bytes());
        assert_eq!(find(&projector), Err(Wrong::Damaged));
        // without the number at the end it is looked for
        projector.truncate(end);
        projector.extend([0; 100]);
        assert_eq!(find(&projector), Ok((Kind::Flash, start..end)));
        assert_eq!(find(b"MZ nothing in here at all, really"), Err(Wrong::NotAMovie));
        assert_eq!(find(b""), Err(Wrong::NotAMovie));
        assert_eq!(find(b"FWS"), Err(Wrong::NotAMovie));
    }

    #[test]
    fn names() {
        assert_eq!(name(Path::new("/x/my_game-2.swf")), "My game 2");
        assert_eq!(name(Path::new("/x/My Game-2.swf")), "My Game-2");
        assert_eq!(name(Path::new("/x/_.swf")), "Game");
    }
}
