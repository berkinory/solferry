//! Where finished files go, and finding them again after a crash.

use std::collections::HashSet;
use std::fs::{self, File, FileTimes};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use solferry_proto::Entry;

use super::manifest::modified_ms;

/// FAT keeps dates to two seconds.
const DATE_PRECISION_MS: u64 = 2000;

/// One at a time, or two files ending together could pick the same free name and one would
/// replace the other.
pub(super) fn move_free(part: &Path, target: PathBuf) -> io::Result<PathBuf> {
    static MOVING: Mutex<()> = Mutex::new(());
    let _moving = MOVING.lock().unwrap_or_else(PoisonError::into_inner);
    let target = free_path(target);
    fs::rename(part, &target)?;
    Ok(target)
}

fn free_path(target: PathBuf) -> PathBuf {
    candidates(target.clone()).find(|candidate| !candidate.exists()).unwrap_or(target)
}

/// `target`, then the names beside it, in the order [`free_path`] tries them.
fn candidates(target: PathBuf) -> impl Iterator<Item = PathBuf> {
    let stem = target.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let extension = target.extension().map(|extension| extension.to_string_lossy().into_owned());
    let first = target.clone();
    let numbered = (1..=u32::MAX).map(move |attempt| {
        let name = match &extension {
            Some(extension) => format!("{stem} ({attempt}).{extension}"),
            None => format!("{stem} ({attempt})"),
        };
        target.with_file_name(name)
    });
    std::iter::once(first).chain(numbered)
}

/// Finds a file moved to `target`, or beside it, by size and date. The hash check that every
/// resumed file goes through then compares its content.
///
/// A move takes the first free name, so an older file that looks the same comes earlier: the last
/// match counts. Names in `offered` belong to other files of the same transfer.
pub(super) fn find_placed(
    target: PathBuf,
    entry: &Entry,
    offered: &HashSet<String>,
) -> Option<PathBuf> {
    candidates(target)
        .take_while(|candidate| candidate.exists())
        .enumerate()
        .filter(|(number, candidate)| {
            is_placed(candidate, entry) && (*number == 0 || !offered.contains(&folded(candidate)))
        })
        .last()
        .map(|(_, candidate)| candidate)
}

/// Whether the file at `path` still looks the way `entry` was put there.
pub(super) fn is_placed(path: &Path, entry: &Entry) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| {
        metadata.is_file()
            && metadata.len() == entry.size
            && modified_ms(&metadata).abs_diff(entry.modified_ms) < DATE_PRECISION_MS
    })
}

/// A path as file systems that ignore case see it.
pub(super) fn folded(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

pub(super) fn restore_modified(path: &Path, modified_ms: u64) {
    let modified = UNIX_EPOCH + Duration::from_millis(modified_ms);
    if let Ok(file) = File::options().write(true).open(path) {
        let _ = file.set_times(FileTimes::new().set_modified(modified));
    }
}
