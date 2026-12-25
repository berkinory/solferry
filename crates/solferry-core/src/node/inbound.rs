use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iroh::EndpointId;
use iroh::TransportAddr;
use iroh::endpoint::{Connection, SendStream};
use iroh::protocol::{AcceptError, ProtocolHandler};
use solferry_proto::{Decision, Hello, Offer, OfferReply, close, read_frame, write_frame};
use tokio::sync::oneshot;

use super::{Node, Shared, accepted};
use crate::config::Visibility;
use crate::error::{Error, Result, StorageContext};
use crate::event::{Direction, Event, TransferId};
use crate::route::{self, current_route, shares_network};
use crate::transfer::paths::crosses_symlink;
use crate::transfer::receiver::{self, Plan};
use crate::transfer::segments;
use crate::transfer::{
    Meter, OfferItem, Staging, exchange_hello, offer_items, remote_failure, transfer_label,
    validate_offer, within_handshake,
};
use crate::trust::Device;

const ANSWER_TIMEOUT: Duration = Duration::from_secs(300);
const REFUSAL_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfferSummary {
    /// The id the transfer's events will carry once it is accepted.
    pub id: TransferId,
    pub peer: EndpointId,
    pub peer_name: String,
    pub paired: bool,
    /// The user chose to take files from this device without being asked.
    pub auto_accept: bool,
    pub files: usize,
    pub bytes: u64,
    pub first_path: String,
    /// The first files and folders at the top of the offer, with pictures from paired devices.
    pub items: Vec<OfferItem>,
    /// How many more files and folders at the top follow `items`.
    pub more_items: usize,
    pub platform: Option<crate::Platform>,
}

#[derive(Debug)]
pub struct IncomingOffer {
    pub summary: OfferSummary,
    reply: oneshot::Sender<Option<PathBuf>>,
}

impl IncomingOffer {
    /// True once the answer can no longer matter: the sender left or the wait ran out.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.reply.is_closed()
    }

    pub fn accept(self, destination: PathBuf) {
        let _ = self.reply.send(Some(destination));
    }

    /// Takes these files and every later offer from this device without asking again.
    pub fn accept_always(self, node: &Node, destination: PathBuf) -> Result<()> {
        node.set_auto_accept(self.summary.peer, true)?;
        self.accept(destination);
        Ok(())
    }

    pub fn decline(self) {
        let _ = self.reply.send(None);
    }
}

#[derive(Debug, Clone)]
pub(crate) struct TransferHandler(pub(crate) Arc<Shared>);

impl ProtocolHandler for TransferHandler {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let shared = self.0.clone();
        if let Err(error) = serve(&shared, &connection).await {
            tracing::warn!(peer = %connection.remote_id().fmt_short(), %error, "inbound transfer failed");
        }
        Ok(())
    }
}

async fn serve(shared: &Arc<Shared>, connection: &Connection) -> Result<()> {
    let peer = connection.remote_id();
    if shared.trust().is_blocked(&peer) {
        connection.close(close::NOT_PAIRED.into(), b"pair first");
        return Err(Error::NotPaired);
    }
    let device = shared.trust().get(&peer).cloned();
    if device.is_none() && !admits_stranger(shared, connection) {
        connection.close(close::NOT_PAIRED.into(), b"pair first");
        return Err(Error::NotPaired);
    }
    if device.is_some() {
        shared.share_relays(peer);
    }
    let slots = if device.is_some() { &shared.inbound_slots } else { &shared.stranger_slots };
    let Ok(_slot) = slots.clone().try_acquire_owned() else {
        connection.close(close::BUSY.into(), b"busy");
        return Err(Error::Busy);
    };
    let opening = within_handshake(async {
        let (mut send, mut recv) =
            connection.accept_bi().await.map_err(|_| Error::ConnectionLost)?;
        let hello = exchange_hello(&mut send, &mut recv, &shared.config.name).await?;
        let offer: Offer = read_frame(&mut recv).await?;
        Ok((send, hello, offer))
    })
    .await;
    let (mut send, hello, offer) = match opening {
        Err(error @ Error::VersionMismatch { .. }) => {
            connection.close(close::VERSION_MISMATCH.into(), b"version");
            return Err(error);
        }
        other => other?,
    };
    let id = transfer_id(&offer)?;
    let targets = match validate_offer(&offer) {
        Ok(targets) => targets,
        Err(error) => {
            refuse(connection, &mut send, Decision::InvalidOffer).await?;
            return Err(error);
        }
    };

    let key = accepted::key(peer, &offer.entries);
    let summary = summarize(id, peer, &hello, device.as_ref(), &offer);
    let Some(destination) = decide(shared, connection, key, summary).await else {
        refuse(connection, &mut send, Decision::Declined).await?;
        return Ok(());
    };
    std::fs::create_dir_all(&destination).at(&destination)?;
    if targets.iter().any(|target| crosses_symlink(&destination, target)) {
        refuse(connection, &mut send, Decision::InvalidOffer).await?;
        return Err(Error::InvalidOffer("path leaves the destination".to_owned()));
    }
    let staging = Staging::open(&destination, peer, id)?;
    let held = staging.held(&destination, &offer.entries, &targets, accepted::GRACE)?;
    let bytes: u64 = offer.entries.iter().map(|entry| entry.size).sum();
    let resumed = segments::total(&held.progress);
    if !has_room(&destination, bytes - resumed) {
        refuse(connection, &mut send, Decision::NoSpace).await?;
        return Err(Error::NoSpace);
    }
    accept(&mut send, segments::flatten(&held.progress)).await?;
    let since = shared.accepted().hold(key, id, destination.clone());

    let files = offer.entries.iter().filter(|entry| !entry.is_dir).count();
    let route = current_route(connection);
    shared.publish(Event::Started {
        id,
        peer,
        peer_name: hello.name,
        label: transfer_label(&offer.entries),
        direction: Direction::Receiving,
        route,
        files,
        bytes,
        platform: crate::Platform::parse(&hello.platform),
    });
    let tracked = shared.track(id, connection);
    let meter = Arc::new(Meter::start(id, resumed, bytes, shared.events.clone()));
    let plan = Plan {
        destination: destination.clone(),
        entries: offer.entries,
        targets,
        held,
        staging,
        writing: shared.writers.subscribe(),
    };
    let throttle = shared.relay_limit.receiving(connection);
    let result = tokio::select! {
        result = receiver::run(connection, &mut send, plan, meter, throttle) => result,
        () = route::report_changes(connection, id, route, &shared.events) => unreachable!(),
    }
    .map_err(|error| remote_failure(connection, error));
    drop(tracked);
    settle(shared, id, (key, since), destination, result);
    Ok(())
}

/// Tells the app how a transfer ended. A lost connection is not the end yet: the sender is
/// likely to come back for the rest, so the transfer waits for it, as the sender's side does. If
/// the sender already came back, this is only its old connection timing out, which ends nothing.
fn settle(
    shared: &Arc<Shared>,
    id: TransferId,
    (key, since): (TransferId, Instant),
    destination: PathBuf,
    result: Result<Vec<PathBuf>>,
) {
    let error = match result {
        Ok(saved) => {
            shared.accepted().release(key);
            return shared.publish(Event::Completed { id, path: saved.into_iter().next() });
        }
        Err(error) if error.is_retryable() => error,
        Err(error) => {
            shared.accepted().release(key);
            return shared.publish(Event::Failed { id, error });
        }
    };
    let since = {
        let mut accepted = shared.accepted();
        if !accepted.is_held(key, since) {
            return;
        }
        accepted.hold(key, id, destination)
    };
    let _ = shared.events.send(Event::Reconnecting { id, reason: error.clone() });
    let shared = shared.clone();
    tokio::spawn(async move {
        tokio::time::sleep(accepted::GRACE).await;
        if shared.accepted().expire(key, since) {
            shared.publish(Event::Failed { id, error });
        }
    });
}

pub(super) fn admits_stranger(shared: &Shared, connection: &Connection) -> bool {
    shared.config.visibility == Visibility::Everyone
        && connection.paths().iter().any(|path| match path.remote_addr() {
            TransportAddr::Ip(addr) => shares_network(addr.ip()),
            _ => false,
        })
}

fn transfer_id(offer: &Offer) -> Result<TransferId> {
    let bytes = offer.transfer_id.as_slice().try_into();
    bytes.map(TransferId).map_err(|_| Error::InvalidOffer("malformed transfer id".to_owned()))
}

fn summarize(
    id: TransferId,
    peer: EndpointId,
    hello: &Hello,
    device: Option<&Device>,
    offer: &Offer,
) -> OfferSummary {
    let (items, more_items) = offer_items(&offer.entries, &offer.previews, device.is_some());
    OfferSummary {
        id,
        peer,
        peer_name: device.map_or(hello.name.as_str(), |device| device.name.as_str()).to_owned(),
        platform: crate::Platform::parse(&hello.platform),
        paired: device.is_some(),
        auto_accept: device.is_some_and(|device| device.auto_accept),
        files: offer.entries.iter().filter(|entry| !entry.is_dir).count(),
        bytes: offer.entries.iter().map(|entry| entry.size).sum(),
        first_path: offer.entries.first().map(|entry| entry.path.clone()).unwrap_or_default(),
        items,
        more_items,
    }
}

/// Where to save an offer, or None when declined. An offer resuming a transfer the user already
/// accepted keeps that answer instead of asking again.
async fn decide(
    shared: &Shared,
    connection: &Connection,
    key: TransferId,
    summary: OfferSummary,
) -> Option<PathBuf> {
    let earlier = shared.accepted().destination(key);
    if earlier.is_some() {
        return earlier;
    }
    let (reply, decision) = oneshot::channel();
    shared.offers.send(IncomingOffer { summary, reply }).await.ok()?;
    tokio::select! {
        answer = tokio::time::timeout(ANSWER_TIMEOUT, decision) => answer.ok()?.ok().flatten(),
        _ = connection.closed() => None,
    }
}

async fn accept(send: &mut SendStream, offsets: Vec<u64>) -> Result<()> {
    let decision = Decision::Accepted as i32;
    Ok(write_frame(send, &OfferReply { decision, offsets }).await?)
}

/// Delivers a refusal and waits for the sender to read it before the connection goes away.
async fn refuse(connection: &Connection, send: &mut SendStream, decision: Decision) -> Result<()> {
    let refusal = OfferReply { decision: decision as i32, offsets: Vec::new() };
    write_frame(send, &refusal).await?;
    let _ = send.finish();
    let _ = tokio::time::timeout(REFUSAL_WAIT, connection.closed()).await;
    Ok(())
}

fn has_room(destination: &Path, needed: u64) -> bool {
    fs4::available_space(destination).is_ok_and(|available| available >= needed)
}
