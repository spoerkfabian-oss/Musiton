//! Writes the songs made by the music-theory agents as Musiton song files. They are not
//! part of Musiton (not templates, not in the installer); this only creates them.
//!
//! `cargo run --example make_songs [folder]` (default `target/songs`) writes one folder
//! per song with its `.musiton` file.

#[path = "songs/energy_song.rs"]
mod energy_song;
#[path = "songs/phonk_song.rs"]
mod phonk_song;

use std::path::PathBuf;

use musiton_project::Project;

/// Builds a song.
type Build = fn() -> Project;

/// The songs: (name, builder).
const SONGS: [(&str, Build); 2] = [
    ("Phonk song", phonk_song::phonk_song),
    ("Energy", energy_song::energy_song),
];

fn main() -> anyhow::Result<()> {
    let dir = std::env::args()
        .nth(1)
        .map_or_else(|| PathBuf::from("target/songs"), PathBuf::from);
    for (name, build) in SONGS {
        let path = dir.join(name).join(format!("{name}.musiton"));
        musiton_project::save(&build(), &path)?;
        println!("{}", path.display());
    }
    Ok(())
}
