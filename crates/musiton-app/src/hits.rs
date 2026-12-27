//! The hits of the song's audio files, listened for in the background when a clip is opened.

use std::collections::HashMap;
use std::sync::mpsc::Receiver;

use eframe::egui;
use musiton_core::ids::AssetId;

use crate::assets::AssetStore;

/// Hits found so far (seconds from the start of the file, in order).
#[derive(Default)]
pub struct Hits {
    /// The song they belong to.
    song: u64,
    known: HashMap<AssetId, Vec<f64>>,
    listening: HashMap<AssetId, Receiver<Vec<f64>>>,
}

impl Hits {
    /// The hits of `asset` in the song `song`; `None` until they are found (the window is
    /// drawn again then).
    pub fn of(
        &mut self,
        asset: AssetId,
        song: u64,
        assets: &AssetStore,
        ctx: &egui::Context,
    ) -> Option<&[f64]> {
        if song != self.song {
            *self = Self {
                song,
                ..Self::default()
            };
        }
        if let Some(found) = self.listening.get(&asset).and_then(|r| r.try_recv().ok()) {
            self.listening.remove(&asset);
            self.known.insert(asset, found);
        }
        if !self.known.contains_key(&asset) && !self.listening.contains_key(&asset) {
            let audio = assets.original(asset)?.clone();
            let (send, receive) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = send.send(crate::slicing::hits(&audio));
                ctx.request_repaint();
            });
            self.listening.insert(asset, receive);
        }
        self.known.get(&asset).map(Vec::as_slice)
    }
}
