use prost::{Enumeration, Message};

#[derive(Clone, PartialEq, Message)]
pub struct Hello {
    #[prost(uint32, tag = "1")]
    pub version: u32,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(uint64, tag = "3")]
    pub capabilities: u64,
    #[prost(string, tag = "4")]
    pub platform: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct Entry {
    #[prost(string, tag = "1")]
    pub path: String,
    #[prost(uint64, tag = "2")]
    pub size: u64,
    #[prost(uint64, tag = "3")]
    pub modified_ms: u64,
    #[prost(bool, tag = "4")]
    pub is_dir: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct Offer {
    #[prost(bytes = "vec", tag = "1")]
    pub transfer_id: Vec<u8>,
    #[prost(message, repeated, tag = "2")]
    pub entries: Vec<Entry>,
    /// Small pictures of the first files, sent only to paired devices.
    #[prost(message, repeated, tag = "3")]
    pub previews: Vec<Preview>,
}

/// A JPEG of at most [`PREVIEW_SIDE`] pixels a side and [`PREVIEW_BYTES`] bytes, picturing the
/// offer entry at `index`.
#[derive(Clone, PartialEq, Message)]
pub struct Preview {
    #[prost(uint32, tag = "1")]
    pub index: u32,
    #[prost(bytes = "vec", tag = "2")]
    pub jpeg: Vec<u8>,
}

/// How many of an offer's first items may come with a preview, and how many receivers list.
pub const PREVIEW_ITEMS: usize = 3;
pub const PREVIEW_SIDE: u32 = 256;
pub const PREVIEW_BYTES: usize = 32 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Enumeration)]
#[repr(i32)]
pub enum Decision {
    Unspecified = 0,
    Accepted = 1,
    Declined = 2,
    NoSpace = 3,
    InvalidOffer = 4,
}

#[derive(Clone, PartialEq, Message)]
pub struct OfferReply {
    #[prost(enumeration = "Decision", tag = "1")]
    pub decision: i32,
    /// Bytes already received for each segment of each file, in offer order.
    #[prost(uint64, repeated, tag = "2")]
    pub offsets: Vec<u64>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FileStart {
    #[prost(uint32, tag = "1")]
    pub index: u32,
    /// Where in the file this stream's bytes begin, past anything the receiver already has.
    #[prost(uint64, tag = "2")]
    pub offset: u64,
    #[prost(uint32, tag = "3")]
    pub segment: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct FileResult {
    #[prost(uint32, tag = "1")]
    pub index: u32,
    #[prost(bool, tag = "2")]
    pub ok: bool,
    #[prost(uint32, tag = "3")]
    pub segment: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct Finalized {
    #[prost(bool, tag = "1")]
    pub ok: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct PairRequest {
    #[prost(bytes = "vec", tag = "1")]
    pub secret: Vec<u8>,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(string, repeated, tag = "3")]
    pub relay_urls: Vec<String>,
    #[prost(string, repeated, tag = "4")]
    pub direct_addrs: Vec<String>,
    /// Hash of the requester's nonce. Set instead of `secret` when pairing without an invite.
    #[prost(bytes = "vec", tag = "5")]
    pub commitment: Vec<u8>,
    #[prost(string, tag = "6")]
    pub platform: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct PairChallenge {
    #[prost(bytes = "vec", tag = "1")]
    pub nonce: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PairReveal {
    #[prost(bytes = "vec", tag = "1")]
    pub nonce: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PairReply {
    #[prost(bool, tag = "1")]
    pub accepted: bool,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(string, repeated, tag = "3")]
    pub relay_urls: Vec<String>,
    #[prost(string, repeated, tag = "4")]
    pub direct_addrs: Vec<String>,
    #[prost(string, tag = "5")]
    pub platform: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct Ticket {
    #[prost(bytes = "vec", tag = "1")]
    pub endpoint_id: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub secret: Vec<u8>,
    #[prost(string, repeated, tag = "3")]
    pub direct_addrs: Vec<String>,
    #[prost(string, repeated, tag = "4")]
    pub relay_urls: Vec<String>,
    #[prost(uint64, tag = "5")]
    pub expires_at_ms: u64,
}

/// Copied text sent to a paired device, so it can land on that device's clipboard.
#[derive(Clone, PartialEq, Message)]
pub struct SharedText {
    #[prost(string, tag = "1")]
    pub text: String,
}

/// The relay links a paired device uses now, sent after a relay's token changed so the other side
/// can keep using it.
#[derive(Clone, PartialEq, Message)]
pub struct RelayLinks {
    #[prost(string, repeated, tag = "1")]
    pub links: Vec<String>,
}
