//! Previews of the files this app offers paired devices: HEIC through macOS, the rest through
//! the core.

use std::path::Path;

use crate::heic;

pub fn of_path(path: &Path) -> Option<Vec<u8>> {
    if heic::is_heic(path) {
        return heic::preview(path);
    }
    solferry_core::thumbnail::of_path(path)
}
