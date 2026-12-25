use std::path::{self, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iroh::EndpointAddr;
use iroh::endpoint::{ConnectOptions, Connection, RecvStream, SendStream};
use rust_i18n::t;
use solferry_proto::{
    ALPN_TRANSFER, Decision, Offer, OfferReply, Preview, read_frame, write_frame,
};
use tokio::sync::Notify;

use super::{Node, Shared};
use crate::error::{Error, Result};
use crate::event::{Direction, Event, TransferId};
use crate::net::local_transport_config;
use crate::route::{self, Route, current_route};
use crate::transfer::segments;
use crate::transfer::{Manifest, Meter, NamedFile, exchange_hello, remote_failure};
use crate::transfer::{draw_previews, sender, transfer_label};

const FIRST_CONTACT_WINDOW: Duration = Duration::from_secs(20);
const RESUME_WINDOW: Duration = Duration::from_secs(300);
const RETRY_BASE: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendReport {
    pub id: TransferId,
    pub peer_name: String,
    pub route: Route,
    pub bytes_sent: u64,
    pub resumed_bytes: u64,
}

impl Node {
    /// Sends `paths` to a device, reconnecting and resuming after network interruptions.
    pub async fn send(
        &self,
        target: impl Into<EndpointAddr>,
        paths: Vec<PathBuf>,
    ) -> Result<SendReport> {
        let sender_id = self.id();
        let manifest = tokio::task::spawn_blocking(move || Manifest::scan(&paths, sender_id))
            .await
            .map_err(|error| Error::Protocol(error.to_string()))??;
        self.deliver(target.into(), Arc::new(manifest)).await
    }

    /// Sends files that arrive with their own names, such as shared content on a phone.
    pub async fn send_named(
        &self,
        target: impl Into<EndpointAddr>,
        files: Vec<NamedFile>,
    ) -> Result<SendReport> {
        let sender_id = self.id();
        let manifest = tokio::task::spawn_blocking(move || Manifest::named(files, sender_id))
            .await
            .map_err(|error| Error::Protocol(error.to_string()))??;
        self.deliver(target.into(), Arc::new(manifest)).await
    }

    /// Sends an image the user copied as a file named for what it is. `image` holds its bytes,
    /// `extension` names its format, such as `png`, and `preview` is as for [`NamedFile`].
    pub async fn send_image(
        &self,
        target: impl Into<EndpointAddr>,
        image: std::fs::File,
        extension: &str,
        preview: Option<Vec<u8>>,
    ) -> Result<SendReport> {
        let name = format!("{}.{extension}", t!("transfer.copied_image"));
        if extension.is_empty() || !extension.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(Error::UnsupportedName(name.into()));
        }
        let sender_id = self.id();
        let file = NamedFile { name, file: image, preview };
        let manifest = tokio::task::spawn_blocking(move || Manifest::named(vec![file], sender_id))
            .await
            .map_err(|error| Error::Protocol(error.to_string()))??;
        if manifest.entries.iter().all(|entry| entry.size == 0) {
            return Err(Error::NothingToSend);
        }
        self.deliver(target.into(), Arc::new(manifest)).await
    }

    pub(super) async fn deliver(
        &self,
        target: EndpointAddr,
        manifest: Arc<Manifest>,
    ) -> Result<SendReport> {
        let peer_name = self.shared.trust().get(&target.id).map(|device| device.name.clone());
        let stop = Stop::register(&self.shared, manifest.id);
        let _ = self.shared.events.send(Event::Waiting {
            id: manifest.id,
            peer: target.id,
            peer_name: peer_name.unwrap_or_else(|| target.id.fmt_short().to_string()),
            label: transfer_label(&manifest.entries),
            bytes: manifest.entries.iter().map(|entry| entry.size).sum(),
        });
        // Cancelling closes the connection if there is one; this covers the waits between.
        let outcome = tokio::select! {
            outcome = self.attempts(target, &manifest) => outcome,
            () = stop.signal.notified() => Err(Error::Cancelled),
        };
        match outcome {
            Err(error) => {
                self.shared.publish(Event::Failed { id: manifest.id, error: error.clone() });
                Err(error)
            }
            Ok(report) => {
                let path = manifest.first_file().and_then(|file| path::absolute(file).ok());
                self.shared.publish(Event::Completed { id: manifest.id, path });
                Ok(report)
            }
        }
    }

    /// Tries until the files arrive, or until the device stays gone for too long.
    async fn attempts(&self, target: EndpointAddr, manifest: &Arc<Manifest>) -> Result<SendReport> {
        let previews = self.previews_for(&target, manifest).await;
        let mut delay = RETRY_BASE;
        let mut contact = Contact::default();
        // Counted from the last time files were moving, so a long transfer that drops late
        // gets the same chance to come back as one that drops early.
        let mut since = Instant::now();
        loop {
            contact.moving = false;
            let outcome =
                attempt(&self.shared, target.clone(), manifest, &previews, &mut contact).await;
            if contact.moving {
                since = Instant::now();
                delay = RETRY_BASE;
            }
            let window = if contact.reached { RESUME_WINDOW } else { FIRST_CONTACT_WINDOW };
            match outcome {
                Err(error) if error.is_retryable() && since.elapsed() < window => {
                    tracing::info!(%error, "retrying transfer");
                    let id = manifest.id;
                    let _ = self.shared.events.send(Event::Reconnecting { id, reason: error });
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(RETRY_MAX);
                }
                outcome => return outcome,
            }
        }
    }

    /// Pictures of the first files, drawn only for a paired device: anyone else could decline
    /// after seeing them.
    async fn previews_for(&self, target: &EndpointAddr, manifest: &Arc<Manifest>) -> Vec<Preview> {
        if self.shared.trust().get(&target.id).is_none() {
            return Vec::new();
        }
        let (manifest, thumbnailer) = (manifest.clone(), self.shared.thumbnailer.clone());
        tokio::task::spawn_blocking(move || {
            draw_previews(
                &manifest.entries,
                &manifest.sources,
                &manifest.previews,
                thumbnailer.as_ref(),
            )
        })
        .await
        .unwrap_or_default()
    }
}

/// Lets [`Node::cancel`] reach a send while it runs.
struct Stop<'a> {
    shared: &'a Shared,
    id: TransferId,
    signal: Arc<Notify>,
}

impl<'a> Stop<'a> {
    fn register(shared: &'a Shared, id: TransferId) -> Self {
        let signal = Arc::new(Notify::new());
        shared.sending().insert(id, signal.clone());
        Self { shared, id, signal }
    }
}

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        let mut sending = self.shared.sending();
        // The same files sent again at once share an id; leave the newer send's entry alone.
        if sending.get(&self.id).is_some_and(|signal| Arc::ptr_eq(signal, &self.signal)) {
            sending.remove(&self.id);
        }
    }
}

/// How far attempts at a transfer got.
#[derive(Default)]
struct Contact {
    /// Some attempt connected to the device.
    reached: bool,
    /// The latest attempt had its offer accepted, so files were moving when it ended.
    moving: bool,
}

async fn attempt(
    shared: &Shared,
    target: EndpointAddr,
    manifest: &Arc<Manifest>,
    previews: &[Preview],
    contact: &mut Contact,
) -> Result<SendReport> {
    let peer = target.id;
    let mut options = ConnectOptions::new();
    let local = route::on_local_network(&target);
    tracing::info!(local, "connecting to send");
    if local {
        options = options.with_transport_config(local_transport_config()?);
    }
    let unreachable = |error: &dyn std::fmt::Display| Error::Unreachable(error.to_string());
    let connecting = shared
        .endpoint
        .connect_with_opts(target, ALPN_TRANSFER, options)
        .await
        .map_err(|error| unreachable(&error))?;
    let connection = connecting.await.map_err(|error| unreachable(&error))?;
    contact.reached = true;
    shared.share_relays(peer);
    let tracked = shared.track(manifest.id, &connection);
    let result = async {
        let (send, recv) = connection.open_bi().await.map_err(|_| Error::ConnectionLost)?;
        negotiate(shared, &connection, send, recv, manifest, previews, &mut contact.moving).await
    }
    .await;
    drop(tracked);
    result.map_err(|error| remote_failure(&connection, error))
}

async fn negotiate(
    shared: &Shared,
    connection: &Connection,
    mut send: SendStream,
    mut recv: RecvStream,
    manifest: &Arc<Manifest>,
    previews: &[Preview],
    moving: &mut bool,
) -> Result<SendReport> {
    let peer = connection.remote_id();
    let hello = exchange_hello(&mut send, &mut recv, &shared.config.name).await?;
    let offer = Offer {
        transfer_id: manifest.id.0.to_vec(),
        entries: manifest.entries.clone(),
        previews: previews.to_vec(),
    };
    write_frame(&mut send, &offer).await?;
    let reply: OfferReply = read_frame(&mut recv).await?;
    match reply.decision() {
        Decision::Accepted => {}
        Decision::Declined => return Err(Error::Declined),
        Decision::NoSpace => return Err(Error::NoSpace),
        Decision::InvalidOffer => return Err(Error::InvalidOffer("rejected by peer".to_owned())),
        Decision::Unspecified => return Err(Error::Protocol("empty decision".to_owned())),
    }
    let progress = segments::unflatten(&manifest.entries, &reply.offsets)
        .ok_or_else(|| Error::Protocol("resume table does not match the offer".to_owned()))?;
    *moving = true;

    let route = current_route(connection);
    let bytes: u64 = manifest.entries.iter().map(|entry| entry.size).sum();
    let resumed = segments::total(&progress);
    let files = manifest.entries.iter().filter(|entry| !entry.is_dir).count();
    shared.publish(Event::Started {
        id: manifest.id,
        peer,
        peer_name: hello.name.clone(),
        label: transfer_label(&manifest.entries),
        direction: Direction::Sending,
        route,
        files,
        bytes,
        platform: crate::Platform::parse(&hello.platform),
    });
    let meter = Meter::start(manifest.id, resumed, bytes, shared.events.clone());
    let throttle = shared.relay_limit.sending(connection);
    let final_route = tokio::select! {
        finished = sender::run(connection, &mut recv, manifest, &progress, &meter, &throttle) => finished?,
        () = route::report_changes(connection, manifest.id, route, &shared.events) => unreachable!(),
    };
    Ok(SendReport {
        id: manifest.id,
        peer_name: hello.name,
        route: final_route,
        bytes_sent: bytes - resumed,
        resumed_bytes: resumed,
    })
}
