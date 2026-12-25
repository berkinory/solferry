use std::fs::{File, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::error::{Error, Result, StorageContext};
use crate::transfer::NamedFile;

/// Something to offer through a link: a path on disk, or a file a phone handed over already open.
#[derive(Debug)]
pub enum LinkFile {
    Path(PathBuf),
    Named(NamedFile),
}

pub(crate) struct Served {
    pub(crate) name: String,
    pub(crate) size: u64,
    source: Source,
}

/// Paths are opened per download, because a folder can hold more files than a process may keep
/// open. Files that came open stay open, since they may have no path to open again.
enum Source {
    Open(Arc<File>),
    Path { path: PathBuf, version: Version },
}

/// Tells the file that was shared from another one now at its path, or behind a link there.
struct Version {
    size: u64,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
    inode: Option<(u64, u64)>,
}

impl Version {
    fn of(metadata: &Metadata) -> Self {
        Self {
            size: metadata.len(),
            modified: metadata.modified().ok(),
            created: metadata.created().ok(),
            inode: inode(metadata),
        }
    }

    /// Either identity will do: Linux gives files on FAT drives new inode numbers at any time,
    /// and not every platform or file system tells when a file was created.
    fn matches(&self, now: &Self) -> bool {
        let same_inode = self.inode.is_some() && self.inode == now.inode;
        let same_creation = self.created.is_some() && self.created == now.created;
        self.size == now.size && self.modified == now.modified && (same_inode || same_creation)
    }
}

#[cfg(unix)]
#[expect(clippy::unnecessary_wraps, reason = "platforms without inodes return None")]
fn inode(metadata: &Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
fn inode(_: &Metadata) -> Option<(u64, u64)> {
    None
}

impl Served {
    /// The file as it was shared, or `None` if it has changed or been replaced since.
    pub(crate) async fn open(&self) -> io::Result<Option<Arc<File>>> {
        match &self.source {
            Source::Open(file) => Ok(Some(file.clone())),
            Source::Path { path, version } => {
                let file = tokio::fs::File::open(path).await?;
                if !version.matches(&Version::of(&file.metadata().await?)) {
                    return Ok(None);
                }
                Ok(Some(Arc::new(file.into_std().await)))
            }
        }
    }
}

/// Opens each path once, so a file that can't be read fails here and not in the browser.
pub(crate) fn collect(files: Vec<LinkFile>) -> Result<Vec<Served>> {
    let mut served = Vec::new();
    for file in files {
        match file {
            LinkFile::Named(named) => {
                let size = named.file.metadata().at(&named.name)?.len();
                let source = Source::Open(Arc::new(named.file));
                served.push(Served { name: named.name, size, source });
            }
            LinkFile::Path(path) if path.is_dir() => folder(&path, &mut served)?,
            LinkFile::Path(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                served.push(probe(path, name)?);
            }
        }
    }
    if served.is_empty() {
        return Err(Error::NothingToSend);
    }
    Ok(served)
}

fn folder(root: &Path, served: &mut Vec<Served>) -> Result<()> {
    let base = root.parent().unwrap_or(root);
    for entry in walkdir::WalkDir::new(root).sort_by_file_name() {
        let entry = entry.map_err(std::io::Error::from).at(root)?;
        if entry.file_type().is_file() {
            let relative = entry.path().strip_prefix(base).unwrap_or(entry.path());
            let parts: Vec<_> =
                relative.components().map(|part| part.as_os_str().to_string_lossy()).collect();
            let name = parts.join("/");
            served.push(probe(entry.into_path(), name)?);
        }
    }
    Ok(())
}

fn probe(path: PathBuf, name: String) -> Result<Served> {
    let version = Version::of(&File::open(&path).and_then(|file| file.metadata()).at(&path)?);
    Ok(Served { name, size: version.size, source: Source::Path { path, version } })
}
