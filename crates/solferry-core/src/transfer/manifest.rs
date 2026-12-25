use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{self, Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use iroh::EndpointId;
use solferry_proto::{Entry, Preview};
use walkdir::WalkDir;

use super::paths::sanitize;
use super::source::Source;
use crate::error::{Error, Result, StorageContext};
use crate::event::TransferId;

#[derive(Debug)]
pub(crate) struct Manifest {
    /// Names this send on this device. The same files going to two devices are two sends.
    pub(crate) id: TransferId,
    /// Names the files to the receiver, so sending them again resumes.
    pub(crate) offer_id: TransferId,
    pub(crate) entries: Vec<Entry>,
    pub(crate) sources: Vec<Source>,
    /// Previews the app handed over with open files, by entry index.
    pub(crate) previews: Vec<Preview>,
}

impl Manifest {
    pub(crate) fn scan(roots: &[PathBuf], sender: EndpointId) -> Result<Self> {
        let mut items = Vec::new();
        let mut picked = HashSet::new();
        let mut names = HashSet::new();
        for root in roots {
            // Paths such as `.` and `..` end in no name of their own.
            let root = match root.file_name() {
                Some(_) => Cow::Borrowed(root),
                None => Cow::Owned(root.canonicalize().at(root)?),
            };
            if !picked.insert(path::absolute(&*root).at(&*root)?) {
                continue;
            }
            let name = root.file_name().and_then(|name| name.to_str());
            let name = name.ok_or_else(|| Error::UnsupportedName(root.to_path_buf()))?;
            collect(&root, &free_name(name, &mut names), &mut items)?;
        }
        items.sort_by(|a, b| a.0.path.cmp(&b.0.path));
        Self::new(items, Vec::new(), sender)
    }

    /// Refuses names the receiver would turn the whole offer down for, while it can still be
    /// said which file has one.
    fn new(
        items: Vec<(Entry, Source)>,
        previews: Vec<Preview>,
        sender: EndpointId,
    ) -> Result<Self> {
        if items.is_empty() {
            return Err(Error::NothingToSend);
        }
        let mut seen = HashSet::with_capacity(items.len());
        for (entry, source) in &items {
            if sanitize(&entry.path).is_none() || !seen.insert(entry.path.to_lowercase()) {
                return Err(Error::UnsupportedName(source.label().to_owned()));
            }
        }
        let offer_id = transfer_id(sender, items.iter().map(|(entry, _)| entry));
        let (entries, sources) = items.into_iter().unzip();
        Ok(Self { id: TransferId(rand::random()), offer_id, entries, sources, previews })
    }

    /// Where the first file is read from, unless it came open from an app.
    pub(crate) fn first_file(&self) -> Option<&Path> {
        let index = self.entries.iter().position(|entry| !entry.is_dir)?;
        match &self.sources[index] {
            Source::Path(path) => Some(path),
            Source::Open { .. } => None,
        }
    }
}

/// A file someone handed over already open, as a phone's share sheet does: `name` is what the
/// receiver sees, and `preview` a JPEG of it for paired devices, at most 256 pixels a side and
/// 32 KiB.
#[derive(Debug)]
pub struct NamedFile {
    pub name: String,
    pub file: std::fs::File,
    pub preview: Option<Vec<u8>>,
}

impl Manifest {
    pub(crate) fn named(files: Vec<NamedFile>, sender: EndpointId) -> Result<Self> {
        let mut items = Vec::with_capacity(files.len());
        let mut previews = Vec::new();
        let mut names = HashSet::new();
        for file in files {
            let label = PathBuf::from(&file.name);
            let metadata = file
                .file
                .metadata()
                .map_err(|error| Error::Storage { path: label.clone(), source: Arc::new(error) })?;
            let name = file.name.rsplit(['/', '\\']).next().unwrap_or_default().to_owned();
            if name.is_empty() || metadata.is_dir() {
                return Err(Error::UnsupportedName(label));
            }
            let entry = Entry {
                path: free_name(&name, &mut names),
                size: metadata.len(),
                modified_ms: modified_ms(&metadata),
                is_dir: false,
            };
            if let (Some(jpeg), Ok(index)) = (file.preview, u32::try_from(items.len())) {
                previews.push(Preview { index, jpeg });
            }
            items.push((entry, Source::Open { name: label, file: Arc::new(file.file) }));
        }
        Self::new(items, previews, sender)
    }
}

/// Numbers `name` when another file at the top of the offer has it. Receivers refuse names that
/// differ only in case too, since not every file system can hold both.
fn free_name(name: &str, taken: &mut HashSet<String>) -> String {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    let mut free = name.to_owned();
    let mut attempt = 0;
    while !taken.insert(free.to_lowercase()) {
        attempt += 1;
        free = format!("{stem} ({attempt}){extension}");
    }
    free
}

pub(super) fn modified_ms(metadata: &std::fs::Metadata) -> u64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
}

fn collect(root: &Path, name: &str, items: &mut Vec<(Entry, Source)>) -> Result<()> {
    for item in WalkDir::new(root).sort_by_file_name() {
        let item = item.map_err(|error| Error::Storage {
            path: error.path().unwrap_or(root).to_owned(),
            source: Arc::new(error.into()),
        })?;
        // A link the user picked stands for what it points to. Links inside a folder are left out.
        let is_link = item.file_type().is_symlink();
        if is_link && item.depth() > 0 {
            continue;
        }
        let inside = item.path().strip_prefix(root).unwrap_or(item.path());
        let path = inside.components().try_fold(name.to_owned(), |mut joined, part| {
            joined.push('/');
            joined.push_str(part.as_os_str().to_str()?);
            Some(joined)
        });
        let path = path.ok_or_else(|| Error::UnsupportedName(item.path().to_owned()))?;
        // Windows lists dates and sizes that can be out of date until the item is opened. The id is
        // made from them, so the same files sent again would not resume.
        let metadata = if is_link || cfg!(windows) {
            item.path().metadata()
        } else {
            item.metadata().map_err(std::io::Error::from)
        };
        let metadata = metadata.at(item.path())?;
        let modified_ms = modified_ms(&metadata);
        let is_dir = metadata.is_dir();
        let size = if is_dir { 0 } else { metadata.len() };
        let source = Source::Path(item.into_path());
        items.push((Entry { path, size, modified_ms, is_dir }, source));
    }
    Ok(())
}

pub(crate) fn transfer_id<'a>(
    sender: EndpointId,
    entries: impl Iterator<Item = &'a Entry>,
) -> TransferId {
    let mut hasher = blake3::Hasher::new();
    hasher.update(sender.as_bytes());
    for entry in entries {
        hasher.update(&(entry.path.len() as u64).to_le_bytes());
        hasher.update(entry.path.as_bytes());
        hasher.update(&entry.size.to_le_bytes());
        hasher.update(&entry.modified_ms.to_le_bytes());
    }
    TransferId(*hasher.finalize().as_bytes())
}
