use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};

use iroh::EndpointId;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result, StorageContext};
use crate::event::TransferId;
use crate::store;

const QUEUE_FILE: &str = "queue.json";
/// How long a send waits for its device before it is dropped.
pub const QUEUE_DAYS: u64 = 7;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// Where a queued send's files come from when it is finally delivered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum QueuedFiles {
    /// Files and folders this process can open by path.
    Paths(Vec<PathBuf>),
    /// Files only the app can reopen, such as an Android content URI. `reference` means nothing
    /// to the core; the app hands back an open file for it.
    Shared(Vec<SharedSource>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedSource {
    pub name: String,
    pub reference: String,
    /// A JPEG of the file for paired devices, taken when it was queued, as for `NamedFile`.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "base64")]
    pub preview: Option<Vec<u8>>,
}

/// Keeps previews in the queue file as base64 rather than a list of numbers.
mod base64 {
    use data_encoding::BASE64;
    use serde::{Deserialize, Deserializer, Serializer};

    // serde's `with` hands over the field itself, so the signature has to take `&Option`.
    #[allow(clippy::ref_option)]
    pub fn serialize<S: Serializer>(
        bytes: &Option<Vec<u8>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(bytes) => serializer.serialize_some(&BASE64.encode(bytes)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Vec<u8>>, D::Error> {
        let text = Option::<String>::deserialize(deserializer)?;
        text.map(|text| BASE64.decode(text.as_bytes()).map_err(serde::de::Error::custom))
            .transpose()
    }
}

/// A send to a paired device that wasn't there, delivered once it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedSend {
    pub id: u64,
    pub peer: EndpointId,
    pub peer_name: String,
    pub label: String,
    pub files: QueuedFiles,
    pub queued_ms: u64,
}

impl QueuedSend {
    #[must_use]
    pub fn expires_ms(&self) -> u64 {
        self.queued_ms.saturating_add(QUEUE_DAYS * DAY_MS)
    }

    /// The app-owned references, which the app may release once the send is settled.
    #[must_use]
    pub fn references(&self) -> Vec<String> {
        match &self.files {
            QueuedFiles::Paths(_) => Vec::new(),
            QueuedFiles::Shared(shared) => shared.iter().map(|s| s.reference.clone()).collect(),
        }
    }
}

/// How a queued send ended.
#[derive(Clone, Debug)]
pub enum QueueOutcome {
    Delivered,
    /// The device declined, or the send failed in a way waiting won't fix.
    Failed(Error),
    Expired,
    /// The user took it back, or forgot the device.
    Cancelled,
}

/// The waiting sends, read from disk each time, since the desktop app, `solferry receive` and
/// one-off commands can share a data directory.
#[derive(Debug)]
pub(crate) struct Queue {
    path: PathBuf,
    /// Settled here but not yet gone from the file, so a failed save can't deliver them again.
    settled: HashSet<u64>,
    /// The ids this process last saw or wrote, to tell when another one changed the queue.
    seen: Vec<u64>,
    changed_elsewhere: bool,
    /// Which transfer each entry being delivered runs as, so taking it back can stop it.
    in_flight: HashMap<u64, TransferId>,
}

impl Queue {
    pub(crate) fn load(data_dir: &Path) -> Self {
        let mut queue = Self {
            path: data_dir.join(QUEUE_FILE),
            settled: HashSet::new(),
            seen: Vec::new(),
            changed_elsewhere: false,
            in_flight: HashMap::new(),
        };
        queue.seen = ids(&queue.entries());
        queue
    }

    pub(crate) fn entries(&self) -> Vec<QueuedSend> {
        self.read().unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read the send queue");
            Vec::new()
        })
    }

    pub(crate) fn add(&mut self, entry: QueuedSend) -> Result<()> {
        self.update(|entries| entries.push(entry))
    }

    /// `None` if it was already gone. After an error the entry may still be in the file, but this
    /// process won't deliver it again.
    pub(crate) fn remove(&mut self, id: u64) -> Result<Option<QueuedSend>> {
        let removed = self.read().map(|entries| entries.into_iter().find(|entry| entry.id == id));
        if !matches!(removed, Ok(None)) {
            self.settle([id])?;
        }
        removed
    }

    /// Takes out every entry `stale` picks, with what it says happened to each.
    pub(crate) fn drain_stale(
        &mut self,
        stale: impl Fn(&QueuedSend) -> Option<QueueOutcome>,
    ) -> Vec<(QueuedSend, QueueOutcome)> {
        let entries = self.entries().into_iter();
        let drained: Vec<_> =
            entries.filter_map(|entry| stale(&entry).map(|outcome| (entry, outcome))).collect();
        if !drained.is_empty()
            && let Err(error) = self.settle(drained.iter().map(|(entry, _)| entry.id))
        {
            tracing::warn!(%error, "could not save the send queue");
        }
        drained
    }

    /// Marks an entry as being delivered, unless it was taken back meanwhile.
    pub(crate) fn start(&mut self, id: u64, transfer: TransferId) -> bool {
        // A file that can't be read for a moment doesn't mean it was taken back.
        let queued = self.read().map_or(true, |entries| entries.iter().any(|entry| entry.id == id));
        if queued {
            self.in_flight.insert(id, transfer);
        }
        queued
    }

    pub(crate) fn finish(&mut self, id: u64) -> Option<TransferId> {
        self.in_flight.remove(&id)
    }

    /// Whether another process changed the queue since the last look.
    pub(crate) fn changed_elsewhere(&mut self) -> bool {
        if let Ok(entries) = self.read() {
            self.see(&entries);
        }
        std::mem::take(&mut self.changed_elsewhere)
    }

    /// Transfers still running for entries that another process took back.
    pub(crate) fn taken_back(&self) -> Vec<TransferId> {
        let Ok(entries) = self.read() else { return Vec::new() };
        let queued = ids(&entries);
        let gone = self.in_flight.iter().filter(|(id, _)| !queued.contains(id));
        gone.map(|(_, transfer)| *transfer).collect()
    }

    /// The right to deliver, held until the file is dropped. `None` while another process has it,
    /// so two of them never send the same entry.
    pub(crate) fn claim_delivery(&self) -> Option<File> {
        let file = self.lock_file("delivery.lock").inspect_err(|error| {
            tracing::warn!(%error, "could not open the queue's delivery lock");
        });
        let file = file.ok()?;
        (!matches!(fs4::FileExt::try_lock(&file), Err(fs4::TryLockError::WouldBlock)))
            .then_some(file)
    }

    fn settle(&mut self, ids: impl IntoIterator<Item = u64>) -> Result<()> {
        self.settled.extend(ids);
        self.seen.retain(|id| !self.settled.contains(id));
        self.update(|_| ())
    }

    /// Changes the file under a lock, so a change another process makes meanwhile isn't lost.
    fn update(&mut self, change: impl FnOnce(&mut Vec<QueuedSend>)) -> Result<()> {
        let lock = self.lock_file("lock")?;
        if let Err(error) = fs4::FileExt::lock(&lock) {
            tracing::warn!(%error, "this file system has no locks, changing the queue without one");
        }
        let mut entries = self.read()?;
        self.see(&entries);
        change(&mut entries);
        store::write_json(&self.path, &entries)?;
        self.settled.clear();
        self.seen = ids(&entries);
        Ok(())
    }

    fn see(&mut self, entries: &[QueuedSend]) {
        let now = ids(entries);
        self.changed_elsewhere |= now != self.seen;
        self.seen = now;
    }

    /// A damaged file starts the queue over rather than stopping the app; the loss is logged.
    fn read(&self) -> Result<Vec<QueuedSend>> {
        let mut entries: Vec<QueuedSend> = match store::read_json(&self.path) {
            Err(error @ Error::CorruptData { .. }) => {
                tracing::warn!(%error, "the send queue is damaged");
                Vec::new()
            }
            read => read?.unwrap_or_default(),
        };
        entries.retain(|entry| !self.settled.contains(&entry.id));
        Ok(entries)
    }

    fn lock_file(&self, extension: &str) -> Result<File> {
        let path = self.path.with_extension(extension);
        File::options().create(true).truncate(false).write(true).open(&path).at(&path)
    }
}

fn ids(entries: &[QueuedSend]) -> Vec<u64> {
    entries.iter().map(|entry| entry.id).collect()
}
