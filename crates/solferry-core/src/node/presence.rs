//! Which paired devices are there. Each side probes the others, a probe that arrives counts as
//! an answer the other way, and a device about to go away says so.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::join_all;
use iroh::EndpointId;
use iroh::endpoint::Connection;
use iroh::protocol::{AcceptError, ProtocolHandler};
use solferry_proto::{ALPN_LEAVING, ALPN_PRESENCE, close};

use super::relays::lock;
use super::{Node, Shared};
use crate::event::Event;
use crate::trust::Device;

/// A handshake on a local network takes milliseconds, and one through a relay about a second.
const ANSWER_WAIT: Duration = Duration::from_secs(3);
/// Apps check every 3 seconds, so this covers a missed round and a slow answer.
const CHECK_IN_FRESH: Duration = Duration::from_secs(8);
/// Leaving can't hold up quitting for long; a device that misses it finds out on its next probe.
const LEAVE_WAIT: Duration = Duration::from_secs(1);

/// What this device and its paired devices know of each other's presence.
#[derive(Debug, Default)]
pub(crate) struct Heard {
    /// When each one last probed this device.
    checked_in: HashMap<EndpointId, Instant>,
    /// Said they were going away and haven't probed since. A frozen app may still answer for a
    /// moment, so their answers don't count until they reach out again.
    left: HashSet<EndpointId>,
    /// Answered this device's own probe since it started or last told them goodbye. Until then
    /// they may still have it down as gone, and only a probe from this side changes that.
    reached: HashSet<EndpointId>,
    /// May be showing this device as there, so they are owed a goodbye.
    aware: HashSet<EndpointId>,
}

impl Heard {
    fn checked_in_lately(&self, peer: &EndpointId) -> bool {
        self.checked_in.get(peer).is_some_and(|at| at.elapsed() < CHECK_IN_FRESH)
    }
}

impl Shared {
    /// Pairing shows each device to the other as there, before either has probed.
    pub(super) fn met(&self, peer: EndpointId) {
        lock(&self.heard).aware.insert(peer);
    }
}

/// A finished handshake is the whole answer, so nothing is ever said on this protocol.
///
/// A paired device that reached this one is there too, even when this side can't reach it:
/// multicast often stops between a router's 2.4 and 5 GHz bands, or at a phone saving power.
#[derive(Debug, Clone)]
pub(crate) struct PresenceHandler(pub(crate) Arc<Shared>);

impl ProtocolHandler for PresenceHandler {
    fn accept(
        &self,
        connection: Connection,
    ) -> impl Future<Output = Result<(), AcceptError>> + Send {
        let peer = connection.remote_id();
        connection.close(close::DONE.into(), b"here");
        if self.0.trust().get(&peer).is_some() {
            let mut heard = lock(&self.0.heard);
            heard.checked_in.insert(peer, Instant::now());
            heard.left.remove(&peer);
            heard.aware.insert(peer);
            drop(heard);
            let _ = self.0.events.send(Event::Present { peer });
            self.0.share_relays(peer);
        }
        std::future::ready(Ok(()))
    }
}

/// The handshake alone says the device is going away.
#[derive(Debug, Clone)]
pub(crate) struct LeavingHandler(pub(crate) Arc<Shared>);

impl ProtocolHandler for LeavingHandler {
    fn accept(
        &self,
        connection: Connection,
    ) -> impl Future<Output = Result<(), AcceptError>> + Send {
        let peer = connection.remote_id();
        connection.close(close::DONE.into(), b"bye");
        if self.0.trust().get(&peer).is_some() {
            let mut heard = lock(&self.0.heard);
            heard.checked_in.remove(&peer);
            heard.left.insert(peer);
            drop(heard);
            let _ = self.0.events.send(Event::Absent { peer });
        }
        std::future::ready(Ok(()))
    }
}

impl Node {
    /// Paired devices that are there: those that reached this one lately, and those that answer
    /// a probe now. Once probed, a device that keeps checking in isn't probed again, so two
    /// devices watching each other cost one handshake per round, not two.
    pub async fn reachable(&self) -> HashSet<EndpointId> {
        let shared = &self.shared;
        let (fresh, left, settled) = {
            let heard = lock(&shared.heard);
            let checked_in = heard.checked_in.keys().copied();
            let fresh: HashSet<EndpointId> =
                checked_in.filter(|id| heard.checked_in_lately(id)).collect();
            let settled: HashSet<EndpointId> =
                fresh.intersection(&heard.reached).copied().collect();
            (fresh, heard.left.clone(), settled)
        };
        let devices = self.devices().into_iter().filter(|device| !settled.contains(&device.id));
        let probes = devices
            .map(|device| async move { answers(shared, &device).await.then_some(device.id) });
        let answered: Vec<EndpointId> = join_all(probes).await.into_iter().flatten().collect();
        for peer in &answered {
            shared.share_relays(*peer);
        }
        answered.into_iter().filter(|id| !left.contains(id)).chain(fresh).collect()
    }

    /// Whether one paired device answers a probe right now. Takes up to 3 seconds.
    pub async fn answers(&self, device: &Device) -> bool {
        answers(&self.shared, device).await
    }

    /// Tells the paired devices that may show this one that it is going away, so they stop at once.
    /// The others are left alone: dialing one that is off holds up quitting for seconds.
    pub async fn leave(&self) {
        let shared = &self.shared;
        let aware = lock(&shared.heard).aware.clone();
        let devices = self.devices().into_iter().filter(|device| aware.contains(&device.id));
        let goodbyes = devices.map(|device| async move {
            let goodbye = shared.endpoint.connect(device.addr(), ALPN_LEAVING);
            if let Ok(Ok(connection)) = tokio::time::timeout(LEAVE_WAIT, goodbye).await {
                connection.close(close::DONE.into(), b"bye");
            }
            // Only now, so a probe answered just before the goodbye doesn't count as after it.
            lock(&shared.heard).reached.remove(&device.id);
        });
        join_all(goodbyes).await;
    }
}

/// Whether the device answers a presence probe right now.
pub(super) async fn answers(shared: &Shared, device: &Device) -> bool {
    let probe = shared.endpoint.connect(device.addr(), ALPN_PRESENCE);
    let answer = tokio::time::timeout(ANSWER_WAIT, probe).await;
    let mut heard = lock(&shared.heard);
    if let Ok(Ok(connection)) = answer {
        connection.close(close::DONE.into(), b"seen");
        heard.reached.insert(device.id);
        heard.aware.insert(device.id);
        return true;
    }
    // Neither side gets through, so it no longer shows this device either.
    if !heard.checked_in_lately(&device.id) {
        heard.aware.remove(&device.id);
    }
    false
}
