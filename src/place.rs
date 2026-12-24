//! What a game finds when it asks for a file or an address: its own folder, and nothing else

use std::path::{Path, PathBuf};
use url::Url;

/// Where a game believes it is, and the folder that is really there
#[derive(Clone)]
pub struct Place {
    pub base: Url,
    pub movie: Url,
    folder: PathBuf,
    file: String,
    alone: bool,
}

impl Place {
    /// A game is told a plain local address, and never its real folder
    pub fn new(address: &str, file: &str, folder: &Path, alone: bool) -> Result<Self, String> {
        let base = Url::parse(if address == "file" { "file:///game/" } else { "http://localhost/" }).map_err(|e| e.to_string())?;
        let mut movie = base.clone();
        movie.path_segments_mut().map_err(|()| "not an address")?.pop_if_empty().push(file);
        let folder = folder.canonicalize().map_err(|e| e.to_string())?;
        Ok(Self { base, movie, folder, file: file.to_owned(), alone })
    }

    /// How saves are named, whatever the file is called: the last part of the movie's address, which is in them
    pub fn own(&self) -> String {
        self.movie.path_segments().and_then(|mut s| s.next_back()).unwrap_or_default().to_owned()
    }

    /// The file for an address, if the game has it
    pub fn find(&self, url: &Url) -> Option<PathBuf> {
        let parts = |path: &str| -> Option<Vec<String>> {
            path.split('/').filter(|p| !p.is_empty()).map(|p| Some(percent_decode(p)).filter(|p| !p.starts_with('.') && !p.contains(['/', '\\', '\0']))).collect()
        };
        let mut tries = Vec::new();
        let path = url.path();
        if url.origin() == self.base.origin() || url.scheme() == "file" {
            if url.path() == self.movie.path() {
                tries.push(vec![self.file.clone()]);
            }
            if let Some(rest) = path.strip_prefix(self.base.path()) {
                tries.push(parts(rest)?);
            }
            tries.push(parts(path)?);
        } else if let Some(host) = url.host_str() {
            // Games kept with the addresses of what they loaded: a folder for each
            let mut from_host = vec![host.to_owned()];
            from_host.extend(parts(path)?);
            tries.push(from_host);
        }
        tries.into_iter().filter(|t| !t.is_empty() && (!self.alone || *t == [self.file.clone()])).find_map(|t| self.open(&t))
    }

    /// Names were made for Windows, where capitals don't matter
    fn open(&self, parts: &[String]) -> Option<PathBuf> {
        let mut at = self.folder.clone();
        for part in parts {
            let exact = at.join(part);
            at = if exact.symlink_metadata().is_ok() {
                exact
            } else {
                let wanted = part.to_lowercase();
                std::fs::read_dir(&at).ok()?.flatten().find(|e| e.file_name().to_string_lossy().to_lowercase() == wanted)?.path()
            };
        }
        let real = at.canonicalize().ok()?;
        (real.starts_with(&self.folder) && real.is_file()).then_some(real)
    }
}

fn percent_decode(text: &str) -> String {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let code = bytes.get(at + 1..at + 3).filter(|_| bytes[at] == b'%').and_then(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok());
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// An address for the log, without what is behind the question mark
pub fn short(url: &str) -> String {
    crate::wire::plain(url.split(['?', '#']).next().unwrap_or_default(), 200)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_finds_its_own_files_and_no_others() {
        let top = std::env::temp_dir().join(format!("ruffle-pogue-place-{}", std::process::id()));
        let folder = top.join("game");
        for each in ["game/Levels", "game/www.example.com/a", "game/.hidden", "other"] {
            std::fs::create_dir_all(top.join(each)).unwrap();
        }
        for each in ["game/Game One.swf", "game/Levels/Two.swf", "game/www.example.com/a/b.xml", "game/.hidden/x", "game/.x", "other/secret"] {
            std::fs::write(top.join(each), each).unwrap();
        }
        std::os::unix::fs::symlink(top.join("other/secret"), folder.join("link")).unwrap();
        std::os::unix::fs::symlink(top.join("other"), folder.join("links")).unwrap();
        let place = Place::new("web", "Game One.swf", &folder, false).unwrap();
        assert_eq!(place.movie.as_str(), "http://localhost/Game%20One.swf");
        let find = |place: &Place, url: &str| {
            let found = place.base.join(url).ok().and_then(|u| place.find(&u))?;
            Some(found.strip_prefix(folder.canonicalize().unwrap()).unwrap().to_string_lossy().into_owned())
        };
        for (url, file) in [
            ("Levels/Two.swf", "Levels/Two.swf"), ("levels/two.SWF?x=1", "Levels/Two.swf"), ("/levels/two.swf", "Levels/Two.swf"),
            ("http://www.example.com/a/b.xml", "www.example.com/a/b.xml"), ("game%20one.swf", "Game One.swf"), ("file:///Levels/Two.swf", "Levels/Two.swf"),
        ] {
            assert_eq!(find(&place, url).as_deref(), Some(file), "{url}");
        }
        for url in [
            "../other/secret", "..%2fother%2fsecret", "%2e%2e/other/secret", "link", "links/secret", ".x", ".hidden/x", "Levels", "", "/", "file:///etc/passwd",
            "http://example.com/Levels/Two.swf", "Levels\\..\\..\\other\\secret", "a%00b", "Levels/Two.swf/x", "javascript:alert(1)", "ftp://localhost/Levels/Two.swf",
        ] {
            assert_eq!(find(&place, url), None, "{url}");
        }
        let place = Place::new("web", "Game One.swf", &folder, true).unwrap();
        assert_eq!(find(&place, "Game One.swf").as_deref(), Some("Game One.swf"));
        assert_eq!(find(&place, "Levels/Two.swf"), None);
        let place = Place::new("file", "Game One.swf", &folder, false).unwrap();
        assert_eq!(place.movie.as_str(), "file:///game/Game%20One.swf");
        assert_eq!(find(&place, "Levels/two.swf").as_deref(), Some("Levels/Two.swf"));
        assert_eq!(find(&place, "../other/secret"), None);
        assert_eq!(find(&place, "file:///etc/passwd"), None);
        std::fs::remove_dir_all(top).unwrap();
    }
}
