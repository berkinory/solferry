mod accepted;
mod confirm;
mod health;
mod inbound;
mod link;
mod nearby;
mod outbound;
mod overlay;
mod pairing;
mod presence;
mod probe;
mod queued;
mod relays;
mod subnet;
pub(crate) mod text;

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use iroh::endpoint::Connection;
use iroh::protocol::Router;
use iroh::{Endpoint, EndpointAddr, EndpointId};
use iroh_mdns_address_lookup::MdnsAddressLookup;
use solferry_proto::{
    ALPN_LEAVING, ALPN_PAIR, ALPN_PRESENCE, ALPN_RELAYS, ALPN_TEXT, ALPN_TRANSFER, close,
};
use tokio::sync::{Notify, Semaphore, broadcast, mpsc, watch};

pub use confirm::PairingRequest;
pub use health::RelayHealth;
pub use inbound::{IncomingOffer, OfferSummary};
pub use nearby::NearbyDevice;
pub use outbound::SendReport;
pub use pairing::Invite;
pub use queued::Reopen;

use crate::config::Config;
use crate::error::{Error, Result};
use crate::event::{Event, TransferId};
use crate::history::{History, PastTransfer};
use crate::queue::Queue;
use crate::relay::RelayLink;
use crate::route;
use crate::transfer::{RelayLimit, Thumbnailer};
use crate::trust::{BlockedDevice, Device, TrustStore};
use crate::{identity, net};

const EVENT_BUFFER: usize = 1024;
const OFFER_BUFFER: usize = 16;
/// How long a node that stops waits for data that already arrived to reach the disk.
const WRITERS_WAIT: Duration = Duration::from_secs(5);
const MAX_INBOUND: usize = 8;
/// Unpaired devices get their own small pool, so they can never crowd out your own devices.
const MAX_STRANGERS: usize = 2;

#[derive(Clone)]
pub struct NodeOptions {
    pub data_dir: PathBuf,
    /// Disables relays and every discovery service. Peers must be dialed by explicit address.
    pub isolated: bool,
    /// Draws previews of files sent by path. Without one, only open files the app hands over
    /// with a preview show one.
    pub thumbnailer: Option<Thumbnailer>,
}

impl fmt::Debug for NodeOptions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NodeOptions")
            .field("data_dir", &self.data_dir)
            .field("isolated", &self.isolated)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub struct Node {
    shared: Arc<Shared>,
    router: Router,
}

pub(crate) struct Shared {
    pub(crate) endpoint: Endpoint,
    pub(crate) config: Config,
    pub(crate) trust: Mutex<TrustStore>,
    pub(crate) events: broadcast::Sender<Event>,
    pub(crate) offers: mpsc::Sender<IncomingOffer>,
    pub(crate) invites: Mutex<HashMap<[u8; 32], u64>>,
    pair_listener: Mutex<Option<mpsc::Sender<PairingRequest>>>,
    pub(crate) mdns: Option<MdnsAddressLookup>,
    /// Addresses typed in by hand that answered, kept in the nearby list while they answer.
    addresses: watch::Sender<Vec<std::net::Ipv4Addr>>,
    pub(crate) inbound_slots: Arc<Semaphore>,
    pub(crate) stranger_slots: Arc<Semaphore>,
    pub(crate) active: Mutex<HashMap<TransferId, Connection>>,
    pub(crate) accepted: Mutex<accepted::Accepted>,
    /// Sends in progress, woken by [`Node::cancel`] when it has no connection to close.
    pub(crate) sending: Mutex<HashMap<TransferId, Arc<Notify>>>,
    history: Mutex<History>,
    running: Mutex<HashMap<TransferId, PastTransfer>>,
    pub(crate) heard: Mutex<presence::Heard>,
    on_screen: watch::Sender<bool>,
    queue: Mutex<Queue>,
    /// Wakes queue delivery when a send joins the queue.
    queue_added: Notify,
    uses_relays: bool,
    pub(crate) relay_limit: RelayLimit,
    relay_shares: relays::Shares,
    /// Watched by everything that still writes received files, so stopping can wait for it.
    pub(crate) writers: watch::Sender<()>,
    pub(crate) thumbnailer: Option<Thumbnailer>,
}

impl fmt::Debug for Shared {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Shared").field("id", &self.endpoint.id()).finish_non_exhaustive()
    }
}

impl Shared {
    /// Lets [`Node::cancel`] close `connection` for as long as the returned guard lives.
    pub(crate) fn track(&self, id: TransferId, connection: &Connection) -> Tracked<'_> {
        self.active_map().insert(id, connection.clone());
        Tracked { shared: self, id, connection: connection.stable_id() }
    }

    fn pair_listener(&self) -> MutexGuard<'_, Option<mpsc::Sender<PairingRequest>>> {
        self.pair_listener.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn has_invites(&self) -> bool {
        !self.invites.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_empty()
    }

    pub(crate) fn accepted(&self) -> MutexGuard<'_, accepted::Accepted> {
        self.accepted.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn sending(&self) -> MutexGuard<'_, HashMap<TransferId, Arc<Notify>>> {
        self.sending.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn active_map(&self) -> MutexGuard<'_, HashMap<TransferId, Connection>> {
        self.active.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Tells the app what happened, keeping the record first so the app can read it back at once.
    pub(crate) fn publish(&self, event: Event) {
        self.remember(&event);
        let _ = self.events.send(event);
    }

    fn remember(&self, event: &Event) {
        let mut running = self.running.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (id, completed, path) = match event {
            Event::Started {
                id,
                peer,
                peer_name,
                label,
                direction,
                files,
                bytes,
                platform,
                ..
            } => {
                let entry = PastTransfer {
                    peer: *peer,
                    peer_name: peer_name.clone(),
                    label: label.clone(),
                    direction: *direction,
                    files: *files,
                    bytes: *bytes,
                    finished_ms: 0,
                    completed: false,
                    platform: *platform,
                    path: None,
                };
                running.insert(*id, entry);
                return;
            }
            Event::Completed { id, path } => (id, true, path.clone()),
            Event::Failed { id, error } if !matches!(error, Error::Cancelled) => (id, false, None),
            Event::Failed { id, .. } => {
                running.remove(id);
                return;
            }
            _ => return,
        };
        if let Some(entry) = running.remove(id) {
            let finished =
                PastTransfer { finished_ms: pairing::now_ms(), completed, path, ..entry };
            self.history().add(finished);
        }
    }

    fn history(&self) -> MutexGuard<'_, History> {
        self.history.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn trust(&self) -> MutexGuard<'_, TrustStore> {
        self.trust.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Forgets a transfer's connection when the transfer ends or is dropped midway. A connection kept
/// after that stays open, and the next send to the device goes to the address it last used, even
/// if the device has come back on another one.
pub(crate) struct Tracked<'a> {
    shared: &'a Shared,
    id: TransferId,
    connection: usize,
}

impl Drop for Tracked<'_> {
    fn drop(&mut self) {
        let mut active = self.shared.active_map();
        // The same files arriving twice at once share an id; leave the newer connection alone.
        if active.get(&self.id).is_some_and(|held| held.stable_id() == self.connection) {
            active.remove(&self.id);
        }
    }
}

/// Your own relays plus the ones paired devices wait on, which is how a device reaches them.
fn known_relays(config: &Config, trust: &TrustStore) -> Result<Vec<RelayLink>> {
    let mut relays =
        config.relays.iter().map(|link| RelayLink::parse(link)).collect::<Result<Vec<_>>>()?;
    let shared = trust.all().iter().flat_map(|device| &device.relays);
    relays.extend(shared.filter_map(|link| RelayLink::parse(link).ok()));
    relays.sort_by(|a, b| a.url().cmp(b.url()));
    relays.dedup_by(|a, b| a.url() == b.url());
    Ok(relays)
}

impl Node {
    pub async fn start(options: NodeOptions) -> Result<(Self, mpsc::Receiver<IncomingOffer>)> {
        let NodeOptions { data_dir, isolated, thumbnailer } = options;
        identity::prepare_private_dir(&data_dir)?;
        let config = Config::load(&data_dir)?;
        let downloads = config.download_dir.clone();
        tokio::task::spawn_blocking(move || crate::transfer::prune_abandoned(&downloads));
        let key_dir = data_dir.clone();
        let secret = tokio::task::spawn_blocking(move || identity::load_or_create(&key_dir))
            .await
            .map_err(|error| Error::Protocol(error.to_string()))??;
        let trust = TrustStore::load(&data_dir)?;
        let relays = if isolated { Vec::new() } else { known_relays(&config, &trust)? };
        let uses_relays = !relays.is_empty();
        let network = net::bind(secret, &config, &relays, isolated).await?;
        let relay_limit = RelayLimit::new(config.relay_speed_limit);
        let (offers, offer_queue) = mpsc::channel(OFFER_BUFFER);
        let shared = Arc::new(Shared {
            endpoint: network.endpoint.clone(),
            config,
            trust: Mutex::new(trust),
            events: broadcast::channel(EVENT_BUFFER).0,
            offers,
            invites: Mutex::new(HashMap::new()),
            pair_listener: Mutex::new(None),
            mdns: network.mdns,
            addresses: watch::Sender::new(Vec::new()),
            inbound_slots: Arc::new(Semaphore::new(MAX_INBOUND)),
            stranger_slots: Arc::new(Semaphore::new(MAX_STRANGERS)),
            active: Mutex::new(HashMap::new()),
            accepted: Mutex::default(),
            sending: Mutex::default(),
            history: Mutex::new(History::load(&data_dir)),
            running: Mutex::new(HashMap::new()),
            heard: Mutex::new(presence::Heard::default()),
            on_screen: watch::Sender::new(true),
            queue: Mutex::new(Queue::load(&data_dir)),
            queue_added: Notify::new(),
            uses_relays,
            relay_limit,
            relay_shares: relays::Shares::default(),
            writers: watch::Sender::default(),
            thumbnailer,
        });
        if !isolated {
            probe::answer_probes(shared.clone());
        }
        let router = Router::builder(network.endpoint)
            .accept(ALPN_TRANSFER, inbound::TransferHandler(shared.clone()))
            .accept(ALPN_PAIR, pairing::PairHandler(shared.clone()))
            .accept(ALPN_TEXT, text::TextHandler(shared.clone()))
            .accept(ALPN_PRESENCE, presence::PresenceHandler(shared.clone()))
            .accept(ALPN_LEAVING, presence::LeavingHandler(shared.clone()))
            .accept(ALPN_RELAYS, relays::RelaysHandler(shared.clone()))
            .spawn();
        Ok((Self { shared, router }, offer_queue))
    }

    #[must_use]
    pub fn id(&self) -> EndpointId {
        self.shared.endpoint.id()
    }

    #[must_use]
    pub fn addr(&self) -> EndpointAddr {
        self.shared.endpoint.addr()
    }

    #[must_use]
    pub fn config(&self) -> &Config {
        &self.shared.config
    }

    /// Tells the node whether the app shows anything. While it doesn't, the node stops asking
    /// every host on the network whether it is a nearby device. Presence checks go on, since
    /// other devices may only know this one is there from them.
    pub fn set_on_screen(&self, shown: bool) {
        self.shared
            .on_screen
            .send_if_modified(|current| std::mem::replace(current, shown) != shown);
    }

    #[must_use]
    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.shared.events.subscribe()
    }

    #[must_use]
    pub fn devices(&self) -> Vec<Device> {
        self.shared.trust().all().to_vec()
    }

    pub fn find_device(&self, query: &str) -> Result<Device> {
        self.shared.trust().resolve(query).cloned()
    }

    /// Unpairs the device, dropping any sends queued for it.
    pub fn forget(&self, query: &str) -> Result<Device> {
        let device = {
            let mut trust = self.shared.trust();
            let device = trust.resolve(query)?.clone();
            trust.remove(&device.id)?;
            device
        };
        self.drop_unpaired();
        Ok(device)
    }

    /// This device's address on an overlay such as Tailscale, if it joined one.
    #[must_use]
    pub fn overlay_address(&self) -> Option<std::net::Ipv4Addr> {
        route::overlay_address()
    }

    /// Decides whether this paired device may send files without asking.
    pub fn set_auto_accept(&self, id: EndpointId, enabled: bool) -> Result<()> {
        self.shared.trust().set_auto_accept(&id, enabled)
    }

    #[must_use]
    pub fn history(&self) -> Vec<PastTransfer> {
        self.shared.history().entries().to_vec()
    }

    pub fn clear_history(&self) {
        self.shared.history().clear();
    }

    #[must_use]
    pub fn blocked(&self) -> Vec<BlockedDevice> {
        self.shared.trust().blocked().to_vec()
    }

    /// Refuses every connection from this device and forgets it if it was paired.
    pub fn block(&self, id: EndpointId, name: Option<String>) -> Result<()> {
        self.shared.trust().block(id, name)?;
        self.drop_unpaired();
        Ok(())
    }

    pub fn unblock(&self, id: EndpointId) -> Result<()> {
        self.shared.trust().unblock(&id)
    }

    /// Stops a running transfer. Partial data stays, so sending again resumes it.
    pub fn cancel(&self, id: TransferId) {
        if let Some(stop) = self.shared.sending().get(&id) {
            // Stores a permit, so a send between attempts stops at its next wait.
            stop.notify_one();
        }
        if let Some(connection) = self.shared.active_map().remove(&id) {
            connection.close(close::CANCELLED.into(), b"cancelled");
        } else if self.shared.accepted().cancel(id) {
            // A received transfer waiting for its sender to come back has no connection to close.
            self.shared.publish(Event::Failed { id, error: Error::Cancelled });
        }
    }

    /// Resolves when the endpoint can be reached through its home relay.
    pub async fn online(&self) {
        self.shared.endpoint.online().await;
    }

    /// Waits for a relay connection, but never longer than `limit`.
    pub async fn online_within(&self, limit: Duration) {
        if self.shared.uses_relays {
            let _ = tokio::time::timeout(limit, self.online()).await;
        }
    }

    /// Says goodbye to the paired devices, then stops. A transfer notes how far it got only once
    /// its data is on disk, and the next node resumes from those notes.
    pub async fn shutdown(self) -> Result<()> {
        tokio::join!(self.leave(), self.shared.relay_shares.finish());
        let stopped = self.router.shutdown().await;
        let _ = tokio::time::timeout(WRITERS_WAIT, self.shared.writers.closed()).await;
        stopped.map_err(|error| Error::Protocol(error.to_string()))
    }
}
