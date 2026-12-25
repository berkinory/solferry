use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::Instant;

use futures::StreamExt;
use futures::channel::mpsc;
use gpui_kit::{Context, ScrollStrategy, SharedString};

use super::main_view::{MainView, Page};
use crate::assets::{Glyph, file_glyph};

const READ_AT_ONCE: usize = 256;

/// A file or folder waiting in the send sheet, with what its row says about it.
pub struct Picked {
    id: u64,
    pub path: PathBuf,
    pub name: SharedString,
    pub glyph: Glyph,
    /// Only for a file, once it has been read. One that can't be read never gets a size.
    pub size: Option<u64>,
    pub staged: Instant,
}

impl Picked {
    fn new(id: u64, path: &Path) -> Self {
        let name = path
            .file_name()
            .map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
        Self {
            id,
            path: path.to_owned(),
            glyph: file_glyph(&name),
            name: name.into(),
            size: None,
            staged: Instant::now(),
        }
    }

    fn describe(&mut self, meta: &Metadata) {
        if meta.is_dir() {
            self.glyph = Glyph::Folder;
        }
        self.size = meta.is_file().then_some(meta.len());
    }
}

impl MainView {
    /// Shows the files right away. Their sizes follow, so a slow drive never holds up the window.
    pub fn stage(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.pending_scroll.scroll_to_item(self.pending.len(), ScrollStrategy::Top);
        let mut unread = Vec::with_capacity(paths.len());
        for path in paths {
            self.picks_made += 1;
            self.pending.push(Picked::new(self.picks_made, &path));
            unread.push((self.picks_made, path));
        }
        self.page = Page::Send;
        cx.notify();
        Self::read_sizes(unread, cx);
    }

    /// A drive that stopped answering can hold a read for minutes, so this takes a thread of its
    /// own rather than one of the few GPUI shares between all background work.
    fn read_sizes(unread: Vec<(u64, PathBuf)>, cx: &mut Context<Self>) {
        let (found, read) = mpsc::unbounded();
        std::thread::spawn(move || {
            for (id, path) in unread {
                if found.is_closed() {
                    return;
                }
                if let Ok(meta) = std::fs::metadata(&path) {
                    let _ = found.unbounded_send((id, meta));
                }
            }
        });
        cx.spawn(async move |view, cx| {
            let mut read = read.ready_chunks(READ_AT_ONCE);
            while let Some(batch) = read.next().await {
                let waiting = view.update(cx, |view, cx| {
                    for (id, meta) in batch {
                        // Files are only ever added at the end, so their ids stay in order.
                        if let Ok(index) = view.pending.binary_search_by_key(&id, |file| file.id) {
                            view.pending[index].describe(&meta);
                        }
                    }
                    cx.notify();
                    !view.pending.is_empty()
                });
                if !waiting.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }
}
