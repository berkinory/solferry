//! Images on the clipboard, sent to another device as files.

use std::sync::Arc;

use gpui_kit::{App, ClipboardEntry, Image, ImageFormat};

/// Raster images, leaving out SVG and icons, which are rarely what someone copied to share.
const FORMATS: [ImageFormat; 6] = [
    ImageFormat::Png,
    ImageFormat::Jpeg,
    ImageFormat::Webp,
    ImageFormat::Gif,
    ImageFormat::Bmp,
    ImageFormat::Tiff,
];

/// The copied image, unless the clipboard also holds text: an app that copies both, such as a
/// spreadsheet, means the text and adds a picture of it.
pub fn pasted(cx: &App) -> Option<Arc<Image>> {
    let item = cx.read_from_clipboard()?;
    if item.text().is_some_and(|text| !text.trim().is_empty()) {
        return None;
    }
    item.into_entries().find_map(|entry| match entry {
        ClipboardEntry::Image(image)
            if !image.bytes.is_empty() && FORMATS.contains(&image.format) =>
        {
            Some(Arc::new(image))
        }
        _ => None,
    })
}
