//! Small pictures of an offer's first files, so a paired device can see what's coming before it
//! accepts. The sender's app draws them; the receiver redraws them here before any app sees them.

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use image::{ImageFormat, ImageReader, Limits};
use solferry_proto::{Entry, PREVIEW_BYTES, PREVIEW_ITEMS, PREVIEW_SIDE, Preview};

use super::source::Source;

/// Draws a JPEG of at most 256 pixels a side and 32 KiB of the file at a path, or `None` for
/// files it can't picture. Runs on a blocking thread.
pub type Thumbnailer = Arc<dyn Fn(&Path) -> Option<Vec<u8>> + Send + Sync>;

/// One of the first files or folders at the top of an offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfferItem {
    pub name: String,
    pub is_dir: bool,
    /// A PNG of at most 256 pixels a side, drawn here from the sender's preview. Only paired
    /// devices send one.
    pub preview: Option<Vec<u8>>,
}

/// Indexes of the entries at the top of the offer, folders included, in offer order.
fn top_level(entries: &[Entry]) -> impl Iterator<Item = usize> + '_ {
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| !entry.path.contains('/'))
        .map(|(index, _)| index)
}

/// The previews to offer a paired device: those the app handed over for open files, and ones the
/// thumbnailer draws for files sent by path, side by side since big photos take a while.
pub(crate) fn draw(
    entries: &[Entry],
    sources: &[Source],
    handed: &[Preview],
    thumbnailer: Option<&Thumbnailer>,
) -> Vec<Preview> {
    let wanted: Vec<usize> =
        top_level(entries).take(PREVIEW_ITEMS).filter(|&index| !entries[index].is_dir).collect();
    let drawn: Vec<(usize, Option<Vec<u8>>)> = std::thread::scope(|scope| {
        let drawing: Vec<_> = wanted
            .iter()
            .map(|&index| {
                scope.spawn(move || {
                    let jpeg = match &sources[index] {
                        Source::Path(path) => thumbnailer.and_then(|draw| draw(path)),
                        Source::Open { .. } => handed
                            .iter()
                            .find(|preview| usize::try_from(preview.index) == Ok(index))
                            .map(|preview| preview.jpeg.clone()),
                    };
                    (index, jpeg)
                })
            })
            .collect();
        drawing.into_iter().filter_map(|thread| thread.join().ok()).collect()
    });
    drawn
        .into_iter()
        .filter_map(|(index, jpeg)| {
            let (index, jpeg) = (u32::try_from(index).ok()?, jpeg?);
            (!jpeg.is_empty() && jpeg.len() <= PREVIEW_BYTES).then_some(Preview { index, jpeg })
        })
        .collect()
}

/// The first items of an offer and how many more follow them. Previews are kept only from
/// paired devices, and only once they decode as small JPEGs.
pub(crate) fn items(
    entries: &[Entry],
    previews: &[Preview],
    paired: bool,
) -> (Vec<OfferItem>, usize) {
    let mut top = top_level(entries);
    let items = top
        .by_ref()
        .take(PREVIEW_ITEMS)
        .map(|index| {
            let entry = &entries[index];
            let preview = (paired && !entry.is_dir)
                .then(|| previews.iter().find(|p| usize::try_from(p.index) == Ok(index)))
                .flatten()
                .and_then(|preview| redraw(&preview.jpeg));
            OfferItem { name: entry.path.clone(), is_dir: entry.is_dir, preview }
        })
        .collect();
    (items, top.count())
}

/// Decodes a sender's JPEG in Rust, within the preview limits, and encodes it again as PNG, so
/// the apps' own decoders only ever read pictures made here.
fn redraw(jpeg: &[u8]) -> Option<Vec<u8>> {
    if jpeg.len() > PREVIEW_BYTES {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(PREVIEW_SIDE);
    limits.max_image_height = Some(PREVIEW_SIDE);
    limits.max_alloc = Some(1024 * 1024);
    let mut reader = ImageReader::with_format(Cursor::new(jpeg), ImageFormat::Jpeg);
    reader.limits(limits);
    let image = reader.decode().ok()?.into_rgb8();
    let mut png = Vec::new();
    image.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).ok()?;
    Some(png)
}

#[cfg(test)]
mod tests {
    use image::codecs::jpeg::JpegEncoder;
    use image::{ImageFormat, RgbImage};

    use super::*;

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        JpegEncoder::new(&mut bytes).encode_image(&RgbImage::new(width, height)).unwrap();
        bytes
    }

    fn file(path: &str) -> Entry {
        Entry { path: path.to_owned(), size: 1, modified_ms: 0, is_dir: false }
    }

    #[test]
    fn only_small_pictures_from_paired_devices_get_drawn() {
        let entries = [file("small.jpg"), file("huge.jpg")];
        let previews = [
            Preview { index: 0, jpeg: jpeg(PREVIEW_SIDE, 10) },
            Preview { index: 1, jpeg: jpeg(PREVIEW_SIDE + 1, 10) },
        ];

        let (stranger, _) = items(&entries, &previews, false);
        assert!(stranger.iter().all(|item| item.preview.is_none()));

        let (paired, _) = items(&entries, &previews, true);
        let drawn = paired[0].preview.as_deref().unwrap();
        assert_eq!(image::guess_format(drawn).unwrap(), ImageFormat::Png);
        assert!(paired[1].preview.is_none());
    }
}
