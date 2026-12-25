mod manifest;
mod meter;
pub(crate) mod paths;
mod placement;
mod preview;
pub(crate) mod quarantine;
pub(crate) mod receiver;
pub(crate) mod segments;
pub(crate) mod sender;
mod session;
mod source;
mod staging;
mod throttle;

pub use manifest::NamedFile;
pub(crate) use manifest::{Manifest, transfer_id as files_id};
pub(crate) use meter::Meter;
pub use preview::{OfferItem, Thumbnailer};
pub(crate) use preview::{draw as draw_previews, items as offer_items};
pub(crate) use session::{
    exchange_hello, remote_failure, transfer_label, validate_offer, within_handshake,
};
pub(crate) use staging::{Held, Staging, Upload, prune_abandoned};
pub(crate) use throttle::{RelayLimit, Throttle};

const CHUNK_SIZE: usize = 1024 * 1024;
