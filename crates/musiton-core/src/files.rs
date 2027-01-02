//! Opening files that come from outside (songs, samples, imports).
//!
//! A path can lead to something that is no file: a named pipe makes `File::open` wait for
//! ever, and a device never ends. Everything the user can pick is opened through here.

use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result};
use std::path::Path;

/// Opens `path` if it is a normal file (or a link to one).
pub fn open(path: &Path) -> Result<File> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "this is not a file"));
    }
    File::open(path)
}

/// The contents of the normal file `path`, an error if it has more than `most` bytes.
pub fn read(path: &Path, most: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    // One byte more shows a file that is too large (or grows while it is read).
    open(path)?
        .take(most.saturating_add(1))
        .read_to_end(&mut data)?;
    if data.len() as u64 > most {
        return Err(Error::new(ErrorKind::InvalidData, "the file is too large"));
    }
    Ok(data)
}

/// Like [`read`], for text.
pub fn read_text(path: &Path, most: u64) -> Result<String> {
    String::from_utf8(read(path, most)?)
        .map_err(|_| Error::new(ErrorKind::InvalidData, "the file holds no text"))
}

/// Longest name [`name_for`] gives, in bytes (systems allow 255 with ending and number).
const MAX_NAME: usize = 120;

/// A file name (without ending) for `text`, which may be anything a song calls a track:
/// one part of a path, never a way to another folder, allowed on Windows and Linux.
pub fn name_for(text: &str) -> String {
    let mut name: String = text
        .chars()
        .map(|c| {
            if c.is_control() || "\\/:*?\"<>|".contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    while name.len() > MAX_NAME {
        name.pop();
    }
    let name = name.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if name.is_empty() {
        return "audio".to_owned();
    }
    // Windows keeps these names for devices, with any ending.
    let first = name.split('.').next().unwrap_or(name).trim_end();
    let device = ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|d| first.eq_ignore_ascii_case(d))
        || (first.len() == 4
            && first.is_ascii()
            && ["COM", "LPT"]
                .iter()
                .any(|d| first[..3].eq_ignore_ascii_case(d))
            && first.ends_with(|c: char| c.is_ascii_digit()));
    if device {
        format!("_{name}")
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_gives_one_allowed_name() {
        assert_eq!(name_for("Kick 2 (loud)"), "Kick 2 (loud)");
        assert_eq!(name_for("Kick/Snare"), "Kick-Snare");
        assert_eq!(name_for("../../home/x"), "-..-home-x");
        assert_eq!(name_for("C:\\x"), "C--x");
        assert_eq!(name_for(" .. "), "audio");
        assert_eq!(name_for("a\0b\n"), "a-b-");
        assert_eq!(
            (name_for("nul"), name_for("COM1.x")),
            ("_nul".into(), "_COM1.x".into())
        );
        assert_eq!(name_for("Comet"), "Comet");
        let long = name_for(&"ä".repeat(500));
        assert!(long.len() <= MAX_NAME && long.chars().all(|c| c == 'ä'));
    }

    #[test]
    fn only_normal_files_up_to_the_limit_are_read() {
        let dir = std::env::temp_dir().join(format!("musiton-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "hello").unwrap();
        assert_eq!(read(&file, 5).unwrap(), b"hello");
        assert_eq!(read_text(&file, 5).unwrap(), "hello");
        assert!(read(&file, 4).is_err());
        assert!(read(&dir, 100).is_err());
        assert!(open(&dir.join("missing")).is_err());
        #[cfg(unix)]
        {
            // Would wait for a writer for ever, or never end.
            let pipe = dir.join("pipe");
            let made = std::process::Command::new("mkfifo").arg(&pipe).status();
            assert!(made.unwrap().success());
            assert!(open(&pipe).is_err());
            assert!(read(Path::new("/dev/zero"), 100).is_err());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
