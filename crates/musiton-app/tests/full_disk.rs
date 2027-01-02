//! A full disk while saving: the song that was there stays whole. Needs a small file system
//! in `MUSITON_SMALL_DISK` (e.g. a 2 MB tmpfs); skipped without one.

use musiton_app::templates::TEMPLATES;

#[test]
fn a_full_disk_never_costs_the_saved_song() {
    let Some(disk) = std::env::var_os("MUSITON_SMALL_DISK") else {
        eprintln!("no small disk; skipping");
        return;
    };
    let dir = std::path::PathBuf::from(disk).join("song");
    let path = dir.join("a.musiton");
    let mut song = (TEMPLATES[0].build)();
    musiton_project::save(&song, &path).unwrap();
    std::fs::write(dir.join("filler"), vec![0; 1_700_000]).unwrap();
    let before = std::fs::read(&path).unwrap();
    for i in 0..4 {
        song.notepad = "x".repeat(2_000_000 + i);
        assert!(musiton_project::save(&song, &path).is_err());
        assert!(musiton_io::file::store_audio(
            musiton_core::audio::AudioData {
                sample_rate: 48_000,
                channels: vec![vec![0.1; 2_000_000]],
            },
            "big",
            &dir,
            48_000,
        )
        .is_err());
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let names = |d: &std::path::Path| std::fs::read_dir(d).unwrap().count();
    assert_eq!(names(&dir.join("audio")), 0, "no half files stay");
    std::fs::remove_file(dir.join("filler")).unwrap();
    song.notepad.clear();
    musiton_project::save(&song, &path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}
