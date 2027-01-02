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

#[cfg(test)]
mod tests {
    use super::*;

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
