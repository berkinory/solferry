use std::cell::LazyCell;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bytes::Bytes;
use iroh::EndpointId;
use rand::Rng;
use solferry_proto::Entry;
use tokio::sync::mpsc;

use super::CHUNK_SIZE;
use super::paths::crosses_symlink;
use super::placement::{find_placed, folded, is_placed, move_free, restore_modified};
use super::quarantine::mark_downloaded;
use super::segments::{Progress, segments};
use crate::error::{Error, Result, StorageContext};
use crate::event::TransferId;

const PARTIAL_DIR: &str = ".solferry-partial";
const ABANDONED_AFTER: Duration = Duration::from_hours(7 * 24);
/// How often a segment writer records how far it got, so a restart resumes close to where it stopped.
const PROGRESS_STEP: u64 = 8 * 1024 * 1024;

/// What a transfer already has, by entry.
#[derive(Debug, Default)]
pub(crate) struct Held {
    pub(crate) progress: Progress,
    /// Files an earlier attempt moved to their final place before it was cut off.
    pub(crate) placed: Vec<Option<PathBuf>>,
}

#[derive(Debug)]
pub(crate) struct Staging {
    root: PathBuf,
}

impl Staging {
    /// The sender picks the transfer id, so the peer is part of the name: nobody can continue
    /// or poison another device's partial files by repeating its id.
    pub(crate) fn open(destination: &Path, peer: EndpointId, id: TransferId) -> Result<Self> {
        let parent = destination.join(PARTIAL_DIR);
        let owner = blake3::Hasher::new().update(peer.as_bytes()).update(&id.0).finalize();
        let root = parent.join(owner.to_hex().as_str());
        create_root(&root).at(&root)?;
        Ok(Self { root })
    }

    pub(crate) fn part(&self, index: usize) -> PathBuf {
        self.root.join(index.to_string())
    }

    pub(crate) fn progress_file(&self, index: usize, segment: usize) -> PathBuf {
        self.root.join(format!("{index}.{segment}"))
    }

    /// What an earlier attempt left. Moving a file into place takes its part but leaves its
    /// progress behind, so complete progress without a part means the file was moved.
    ///
    /// With every file in place, all that was missing is the sender's goodbye. Once `sender_gone`
    /// has passed since, the files are being sent again on purpose and start afresh.
    pub(crate) fn held(
        &self,
        destination: &Path,
        entries: &[Entry],
        targets: &[PathBuf],
        sender_gone: Duration,
    ) -> Result<Held> {
        let held = self.left_behind(destination, entries, targets);
        let finished =
            entries.iter().zip(&held.placed).all(|(e, placed)| e.is_dir || placed.is_some());
        if !finished || last_touched(&self.root).is_none_or(|age| age < sender_gone) {
            return Ok(held);
        }
        fs::remove_dir_all(&self.root).at(&self.root)?;
        create_root(&self.root).at(&self.root)?;
        Ok(self.left_behind(destination, entries, targets))
    }

    fn left_behind(&self, destination: &Path, entries: &[Entry], targets: &[PathBuf]) -> Held {
        let mut held = Held::default();
        let offered = LazyCell::new(|| {
            targets.iter().map(|target| folded(&destination.join(target))).collect::<HashSet<_>>()
        });
        for (index, (entry, target)) in entries.iter().zip(targets).enumerate() {
            let mut recorded = self.recorded(index, entry);
            let mut placed = None;
            if !entry.is_dir && !self.part(index).exists() {
                let sizes = segments(entry).into_iter().map(|range| Some(range.end - range.start));
                if sizes.eq(recorded.iter().copied()) {
                    placed = find_placed(destination.join(target), entry, &offered);
                }
                if placed.is_none() {
                    self.forget_all(index, &mut recorded);
                }
            }
            held.progress.push(recorded.into_iter().map(Option::unwrap_or_default).collect());
            held.placed.push(placed);
        }
        held
    }

    /// What each segment of a file recorded. Anything unreadable or impossible counts as nothing.
    fn recorded(&self, index: usize, entry: &Entry) -> Vec<Option<u64>> {
        let ranges = segments(entry).into_iter().enumerate();
        ranges
            .map(|(segment, range)| {
                let bytes = fs::read(self.progress_file(index, segment)).ok()?;
                let held = u64::from_le_bytes(bytes.try_into().ok()?);
                (held <= range.end - range.start).then_some(held)
            })
            .collect()
    }

    /// A new part must not inherit the progress of one that is gone.
    fn forget_all(&self, index: usize, recorded: &mut [Option<u64>]) {
        for (segment, held) in recorded.iter_mut().enumerate() {
            if held.take().is_some() {
                let _ = fs::remove_file(self.progress_file(index, segment));
            }
        }
    }

    /// Moves every file into place, except those an earlier attempt already placed. The folder
    /// stays until [`Self::retire`], or a crash before the sender knows would lose track of them.
    /// Fails with a lost connection if a file placed earlier is gone or changed by now, so that the
    /// sender comes back with it.
    pub(crate) fn finalize(
        &self,
        destination: &Path,
        entries: &[Entry],
        targets: &[PathBuf],
        placed: &[Option<PathBuf>],
    ) -> Result<Vec<PathBuf>> {
        let mut delivered = Vec::with_capacity(entries.len());
        let mut changed = false;
        for (index, (entry, target)) in entries.iter().zip(targets).enumerate() {
            if crosses_symlink(destination, target) {
                return Err(Error::InvalidOffer(format!("{} leaves the destination", entry.path)));
            }
            let target = destination.join(target);
            if entry.is_dir {
                fs::create_dir_all(&target).at(&target)?;
                continue;
            }
            if let Some(placed) = &placed[index] {
                if !is_placed(placed, entry) {
                    self.forget_all(index, &mut self.recorded(index, entry));
                    changed = true;
                }
                delivered.push(placed.clone());
                continue;
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).at(parent)?;
            }
            let part = self.part(index);
            // Marked and dated before the move, so a file in its place is finished. The mark goes
            // first because on Windows it can change the date.
            mark_downloaded(&part);
            restore_modified(&part, entry.modified_ms);
            delivered.push(move_free(&part, target.clone()).at(&target)?);
        }
        if changed { Err(Error::ConnectionLost) } else { Ok(delivered) }
    }

    /// Ends the transfer at once, so the same files sent again start afresh, and returns the
    /// folder that is left to delete.
    pub(crate) fn retire(&self) -> PathBuf {
        let retired = self.root.with_file_name(hex::encode(rand::random::<[u8; 16]>()));
        match fs::rename(&self.root, &retired) {
            Ok(()) => retired,
            Err(_) => self.root.clone(),
        }
    }
}

/// Deletes one folder of partial files, then the shared parent if that leaves it empty.
pub(crate) fn remove(root: &Path) {
    if let Err(error) = fs::remove_dir_all(root) {
        tracing::warn!(%error, "could not remove partial files");
    }
    if let Some(parent) = root.parent() {
        let _ = fs::remove_dir(parent);
    }
}

/// A file a browser is uploading. Dropping it removes what has arrived, unless it finished.
#[derive(Debug)]
pub(crate) struct Upload {
    root: PathBuf,
}

impl Upload {
    pub(crate) fn open(destination: &Path) -> io::Result<(Self, File)> {
        let mut id = [0; 16];
        rand::rng().fill_bytes(&mut id);
        let upload = Self { root: destination.join(PARTIAL_DIR).join(hex::encode(id)) };
        create_root(&upload.root)?;
        let file = File::create(upload.part())?;
        Ok((upload, file))
    }

    /// Moves the complete file to `target`, or beside it when that name is taken.
    pub(crate) fn finish(self, target: PathBuf) -> io::Result<PathBuf> {
        move_free(&self.part(), target)
    }

    fn part(&self) -> PathBuf {
        self.root.join("0")
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        remove(&self.root);
    }
}

/// Tries twice, since a transfer that ends can remove the shared parent just before `root` goes in.
fn create_root(root: &Path) -> io::Result<()> {
    fs::create_dir_all(root).or_else(|_| fs::create_dir_all(root))
}

/// Removes partial transfers nobody resumed within a week, then the folder if it is left empty.
pub(crate) fn prune_abandoned(destination: &Path) {
    let parent = destination.join(PARTIAL_DIR);
    let Ok(transfers) = fs::read_dir(&parent) else {
        return;
    };
    for transfer in transfers.flatten() {
        if last_touched(&transfer.path()).is_some_and(|age| age > ABANDONED_AFTER) {
            let _ = fs::remove_dir_all(transfer.path());
        }
    }
    let _ = fs::remove_dir(&parent);
}

/// Time since anything in a partial transfer was last written. Writing into a file does not
/// touch its folder, so the files themselves decide.
fn last_touched(transfer: &Path) -> Option<Duration> {
    let files = fs::read_dir(transfer).ok()?.flatten().map(|file| file.path());
    std::iter::once(transfer.to_owned())
        .chain(files)
        .filter_map(|path| fs::metadata(path).and_then(|metadata| metadata.modified()).ok())
        .max()
        .and_then(|modified| modified.elapsed().ok())
}

/// One segment of a partial file: where it lives, which bytes it covers, and how many it has.
pub(crate) struct Segment {
    /// `part` is the finished file in its final place, which is only read.
    pub(crate) placed: bool,
    pub(crate) part: PathBuf,
    pub(crate) progress: PathBuf,
    pub(crate) range: Range<u64>,
    pub(crate) held: u64,
}

/// Writes incoming chunks after the bytes the segment already holds and returns the hash of the
/// whole segment, recording progress as it goes.
pub(crate) fn write_part(
    segment: &Segment,
    mut chunks: mpsc::Receiver<Bytes>,
) -> Result<blake3::Hash> {
    let path = &segment.part;
    let mut file = if segment.placed {
        File::open(path)
    } else {
        File::options().read(true).write(true).create(true).truncate(false).open(path)
    }
    .at(path)?;
    let mut hasher = blake3::Hasher::new();
    file.seek(SeekFrom::Start(segment.range.start)).at(path)?;
    let mut prefix = (&mut file).take(segment.held);
    let mut buffer = vec![0; CHUNK_SIZE];
    loop {
        let read = prefix.read(&mut buffer).at(path)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    file.seek(SeekFrom::Start(segment.range.start + segment.held)).at(path)?;
    let mut writer = BufWriter::with_capacity(CHUNK_SIZE, file);
    let mut held = segment.held;
    let mut recorded = held;
    let outcome = loop {
        let Some(chunk) = chunks.blocking_recv() else { break Ok(()) };
        if let Err(error) = writer.write_all(&chunk) {
            break Err(error);
        }
        hasher.update(&chunk);
        held += chunk.len() as u64;
        if held - recorded >= PROGRESS_STEP {
            if let Err(error) = writer.flush() {
                break Err(error);
            }
            record(&segment.progress, held);
            recorded = held;
        }
    };
    outcome.and_then(|()| writer.flush()).at(path)?;
    record(&segment.progress, held);
    Ok(hasher.finalize())
}

fn record(progress: &Path, held: u64) {
    let _ = fs::write(progress, held.to_le_bytes());
}

/// Forgets what a segment held, so the next attempt sends it again from the start.
pub(crate) fn forget(segment: &Segment) {
    let _ = fs::remove_file(&segment.progress);
}
