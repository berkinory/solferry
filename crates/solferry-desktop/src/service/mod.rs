use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use iroh::{EndpointAddr, EndpointId};
use solferry_core::{
    Appearance, BlockedDevice, Config, Device, Error, Event, IncomingOffer, Link, NearbyDevice,
    Node, NodeOptions, OfferSummary, PairingRequest, PastTransfer, Platform, QueuedSend,
    RelayHealth, TransferId,
};
use tokio::sync::Mutex;
use tokio::task::AbortHandle;

mod dispatch;

use dispatch::{dispatch, open_link};

use crate::updater::Updater;
use crate::watch;

const ONLINE_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct Target {
    pub addr: EndpointAddr,
    pub name: String,
    pub platform: Option<Platform>,
}

/// A change to the saved settings.
pub type Edit = Box<dyn FnOnce(&mut Config) + Send>;

pub enum Command {
    Send {
        targets: Vec<Target>,
        paths: Vec<PathBuf>,
    },
    SendText {
        target: Target,
        text: String,
    },
    /// An image from the clipboard, sent as a file. `extension` names its format.
    SendImage {
        target: Target,
        bytes: Vec<u8>,
        extension: &'static str,
    },
    /// Keeps a send for paired devices that aren't there, until they are.
    Queue {
        targets: Vec<Target>,
        paths: Vec<PathBuf>,
    },
    Unqueue(u64),
    Cancel(TransferId),
    Answer {
        offer: u64,
        accept: bool,
    },
    AcceptAlways(u64),
    /// Blocks the device behind an offer, also when it has left since.
    BlockOffer {
        offer: u64,
        peer: EndpointId,
        name: String,
    },
    PairNearby {
        addr: EndpointAddr,
    },
    PairAddress {
        address: String,
    },
    AnswerPairing {
        key: u64,
        accept: bool,
    },
    Invite,
    Join {
        code: String,
    },
    Forget(EndpointId),
    SetAutoAccept {
        id: EndpointId,
        enabled: bool,
    },
    Unblock(EndpointId),
    ClearHistory,
    /// Saves a change the node has to restart for.
    Apply(Edit),
    /// Starts the node again with the settings it has.
    Restart,
    /// Whether any window is open, the popover included.
    OnScreen(bool),
    CheckForUpdates,
    InstallUpdate,
    SetCheckUpdates(bool),
    SetShowInTray(bool),
    SetLanguage(Option<String>),
    SetAppearance(Appearance),
    SetConvertHeic(bool),
    /// Shares these paths with browsers, or takes files from them when there are none.
    Link(Vec<PathBuf>),
    StopLink,
    Quit,
}

pub enum Update {
    LinkReady {
        urls: Vec<String>,
        receiving: bool,
    },
    LinkStopped,
    LinkFailed(Error),
    Updater(crate::updater::Status),
    InstallFailed,
    Restarting,
    Ready {
        id: EndpointId,
        config: Box<Config>,
        devices: Vec<Device>,
        blocked: Vec<BlockedDevice>,
    },
    StartFailed(Error),
    /// The settings as just saved.
    Config(Box<Config>),
    /// A setting or a block that couldn't be written to disk.
    SaveFailed(Error),
    Devices(Vec<Device>),
    Blocked(Vec<BlockedDevice>),
    RelayHealth(Vec<RelayHealth>),
    Nearby(Vec<NearbyDevice>),
    Reachable(HashSet<EndpointId>),
    Transfer(Event),
    History(Vec<PastTransfer>),
    Queue(Vec<QueuedSend>),
    Queued {
        name: String,
    },
    Offer {
        key: u64,
        summary: OfferSummary,
    },
    OfferGone(u64),
    PairingRequest {
        key: u64,
        peer: EndpointId,
        platform: Option<Platform>,
        name: String,
        code: String,
    },
    PairingGone(u64),
    PairingCode(String),
    Invite(String),
    Paired(Device),
    PairingFailed(Error),
    AddressFailed(Error),
    SendFailed {
        target: Target,
        paths: Vec<PathBuf>,
        error: Error,
    },
    ImageFailed {
        name: String,
        error: Error,
    },
    TextShared {
        name: String,
        result: Result<(), Error>,
    },
}

pub struct Handle {
    pub commands: UnboundedSender<Command>,
}

impl Handle {
    pub fn send(&self, command: Command) {
        let _ = self.commands.unbounded_send(command);
    }
}

pub fn spawn(data_dir: PathBuf) -> (Handle, UnboundedReceiver<Update>) {
    let (commands, command_queue) = unbounded();
    let (updates, update_queue) = unbounded();
    let restarts = commands.clone();
    std::thread::Builder::new()
        .name("solferry-core".to_owned())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            runtime.block_on(run(data_dir, command_queue, restarts, updates));
        })
        .expect("core thread");
    (Handle { commands }, update_queue)
}

pub type Pending = Arc<Mutex<HashMap<u64, IncomingOffer>>>;
pub type PendingPairings = Arc<Mutex<HashMap<u64, PairingRequest>>>;

struct Session {
    node: Node,
    tasks: Vec<AbortHandle>,
}

async fn start(
    data_dir: &Path,
    on_screen: bool,
    restarts: &UnboundedSender<Command>,
    updates: &UnboundedSender<Update>,
    pending: &Pending,
    pairing: &PendingPairings,
) -> Option<Session> {
    let options = NodeOptions {
        data_dir: data_dir.to_owned(),
        isolated: false,
        thumbnailer: Some(Arc::new(crate::thumbnail::of_path)),
    };
    let (node, mut offers) = match Node::start(options).await {
        Ok(started) => started,
        Err(error) => {
            let _ = updates.unbounded_send(Update::StartFailed(error));
            return None;
        }
    };
    let ready = Update::Ready {
        id: node.id(),
        config: Box::new(node.config().clone()),
        devices: node.devices(),
        blocked: node.blocked(),
    };
    let _ = updates.unbounded_send(ready);
    let _ = updates.unbounded_send(Update::History(node.history()));
    let _ = updates.unbounded_send(Update::Queue(node.queued()));

    node.set_on_screen(on_screen);
    let mut tasks = Vec::new();
    tasks.push(watch::forward_events(node.clone(), updates.clone()));

    let waiting = pending.clone();
    let outgoing = updates.clone();
    let downloads = node.config().download_dir.clone();
    tasks.push(
        tokio::spawn(async move {
            let mut next = 0;
            while let Some(offer) = offers.recv().await {
                if offer.summary.auto_accept {
                    offer.accept(downloads.clone());
                    continue;
                }
                next += 1;
                let summary = offer.summary.clone();
                waiting.lock().await.insert(next, offer);
                let _ = outgoing.unbounded_send(Update::Offer { key: next, summary });
            }
        })
        .abort_handle(),
    );

    let checker = node.clone();
    let outgoing = updates.clone();
    tasks.push(
        tokio::spawn(async move {
            let health = checker.relay_health(ONLINE_WAIT).await;
            let _ = outgoing.unbounded_send(Update::RelayHealth(health));
        })
        .abort_handle(),
    );

    let mut requests = node.pairing_requests();
    let waiting = pairing.clone();
    let outgoing = updates.clone();
    tasks.push(
        tokio::spawn(async move {
            let mut next = 0;
            while let Some(request) = requests.recv().await {
                next += 1;
                let (name, code) = (request.peer_name.clone(), request.code.clone());
                let (peer, platform) = (request.peer, request.platform);
                waiting.lock().await.insert(next, request);
                let prompt = Update::PairingRequest { key: next, peer, platform, name, code };
                let _ = outgoing.unbounded_send(prompt);
            }
        })
        .abort_handle(),
    );

    tasks.push(watch::sweep_prompts(pending.clone(), pairing.clone(), updates.clone()));

    let scanner = node.clone();
    let outgoing = updates.clone();
    tasks.push(
        tokio::spawn(async move {
            scanner
                .follow_nearby(|found| {
                    let _ = outgoing.unbounded_send(Update::Nearby(found));
                })
                .await;
        })
        .abort_handle(),
    );
    tasks.push(watch::follow_presence(node.clone(), updates.clone()));
    tasks.push(watch::restart_after_rotation(node.clone(), restarts.clone()));
    tasks.push(watch::release_converted(&node, data_dir.to_owned()));
    tasks.push(watch::deliver_queued(node.clone()));
    Some(Session { node, tasks })
}

/// Changes the settings as they are on disk, so changes made close together all last. The app
/// hears the result, since a `Ready` from before this change may have reached it in between.
/// Returns whether anything changed.
fn save(
    data_dir: &Path,
    updates: &UnboundedSender<Update>,
    edit: impl FnOnce(&mut Config),
) -> bool {
    let saved = Config::load(data_dir).and_then(|before| {
        let mut config = before.clone();
        edit(&mut config);
        let changed = config != before;
        if changed {
            config.save(data_dir)?;
        }
        Ok((config, changed))
    });
    let (update, changed) = match saved {
        Ok((config, changed)) => (Update::Config(Box::new(config)), changed),
        Err(error) => (Update::SaveFailed(error), false),
    };
    let _ = updates.unbounded_send(update);
    changed
}

fn block(node: &Node, peer: EndpointId, name: String, updates: &UnboundedSender<Update>) {
    if let Err(error) = node.block(peer, Some(name)) {
        let _ = updates.unbounded_send(Update::SaveFailed(error));
        return;
    }
    let _ = updates.unbounded_send(Update::Devices(node.devices()));
    let _ = updates.unbounded_send(Update::Blocked(node.blocked()));
}

async fn run(
    data_dir: PathBuf,
    mut commands: UnboundedReceiver<Command>,
    restarts: UnboundedSender<Command>,
    updates: UnboundedSender<Update>,
) {
    let pending: Pending = Arc::default();
    let pairing: PendingPairings = Arc::default();
    let mut on_screen = true;
    let mut session = start(&data_dir, on_screen, &restarts, &updates, &pending, &pairing).await;
    let mut link: Option<Link> = None;
    let releases = Updater::new(data_dir.clone(), updates.clone());
    releases.follow();
    while let Some(command) = commands.next().await {
        match command {
            Command::Quit => break,
            Command::CheckForUpdates => releases.check_now(),
            Command::InstallUpdate => releases.install(),
            Command::SetCheckUpdates(enabled) => {
                save(&data_dir, &updates, |config| config.check_updates = enabled);
            }
            Command::SetShowInTray(shown) => {
                save(&data_dir, &updates, |config| config.show_in_tray = shown);
            }
            Command::SetLanguage(language) => {
                save(&data_dir, &updates, |config| config.language = language);
            }
            Command::SetAppearance(appearance) => {
                save(&data_dir, &updates, |config| config.appearance = appearance);
            }
            Command::SetConvertHeic(convert_heic) => {
                save(&data_dir, &updates, |config| config.convert_heic = convert_heic);
            }
            Command::Link(paths) => {
                link = None;
                let Some(active) = &session else { continue };
                let (opened, update) = open_link(&active.node, paths).await;
                link = opened;
                let _ = updates.unbounded_send(update);
            }
            Command::StopLink => {
                link = None;
                let _ = updates.unbounded_send(Update::LinkStopped);
            }
            command @ (Command::Apply(_) | Command::Restart) => {
                if let Command::Apply(edit) = command
                    && !save(&data_dir, &updates, edit)
                {
                    continue;
                }
                if link.take().is_some() {
                    let _ = updates.unbounded_send(Update::LinkStopped);
                }
                if let Some(active) = session.take() {
                    stop(active).await;
                }
                session =
                    start(&data_dir, on_screen, &restarts, &updates, &pending, &pairing).await;
            }
            Command::OnScreen(shown) => {
                on_screen = shown;
                if let Some(active) = &session {
                    active.node.set_on_screen(shown);
                }
            }
            Command::AnswerPairing { key, accept } => {
                let Some(request) = pairing.lock().await.remove(&key) else { continue };
                if accept { request.accept() } else { request.decline() }
            }
            Command::AcceptAlways(offer) => {
                let Some(offer) = pending.lock().await.remove(&offer) else { continue };
                let Some(active) = &session else {
                    offer.decline();
                    continue;
                };
                let downloads = active.node.config().download_dir.clone();
                let _ = offer.accept_always(&active.node, downloads);
                let _ = updates.unbounded_send(Update::Devices(active.node.devices()));
            }
            Command::Answer { offer, accept } => {
                let Some(offer) = pending.lock().await.remove(&offer) else { continue };
                match (&session, accept) {
                    (Some(active), true) => offer.accept(active.node.config().download_dir.clone()),
                    _ => offer.decline(),
                }
            }
            Command::BlockOffer { offer, peer, name } => {
                if let Some(offer) = pending.lock().await.remove(&offer) {
                    offer.decline();
                }
                if let Some(active) = &session {
                    block(&active.node, peer, name, &updates);
                }
            }
            other => {
                if let Some(active) = &session {
                    dispatch(&active.node, &data_dir, other, &updates);
                }
            }
        }
    }
    if let Some(active) = session.take() {
        stop(active).await;
    }
}

async fn stop(session: Session) {
    for task in session.tasks {
        task.abort();
    }
    let _ = session.node.shutdown().await;
}
