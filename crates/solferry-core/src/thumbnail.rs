//! Draws the small JPEGs paired devices see of the files this one offers them, for apps that
//! send files by path. Phones draw their own, from what their systems can read.

use std::io::{BufRead, Cursor, Seek};
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageDecoder, ImageReader};
use solferry_proto::{PREVIEW_BYTES, PREVIEW_SIDE};

/// Larger files aren't decoded for a preview, which would hold up the offer.
const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;

/// A preview of the image at `path`, or `None` when it isn't one this build can read. JPEG and
/// PNG always; other formats when the app turns on `image` features for them.
#[must_use]
pub fn of_path(path: &Path) -> Option<Vec<u8>> {
    if std::fs::metadata(path).ok()?.len() > MAX_SOURCE_BYTES {
        return None;
    }
    draw(ImageReader::open(path).ok()?)
}

/// A preview of an image held in memory, such as one copied to the clipboard.
#[must_use]
pub fn of_bytes(bytes: &[u8]) -> Option<Vec<u8>> {
    draw(ImageReader::new(Cursor::new(bytes)))
}

fn draw<R: BufRead + Seek>(reader: ImageReader<R>) -> Option<Vec<u8>> {
    let reader = reader.with_guessed_format().ok()?;
    reader.format()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    let small = image.thumbnail(PREVIEW_SIDE, PREVIEW_SIDE).into_rgb8();
    // Busy photos can pass the size limit at the first quality.
    [80, 60, 40].into_iter().find_map(|quality| {
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, quality).encode_image(&small).ok()?;
        (jpeg.len() <= PREVIEW_BYTES).then_some(jpeg)
    })
}
