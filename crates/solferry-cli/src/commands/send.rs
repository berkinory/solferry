use std::path::PathBuf;
use std::time::Duration;

use clap::CommandFactory;
use clap::error::ErrorKind;
use futures::future::join_all;
use indicatif::{HumanBytes, ProgressBar, ProgressStyle};
use iroh::{EndpointAddr, EndpointId};
use serde_json::json;
use solferry_core::{Direction, Error, Event, NamedFile, Node, Result, Route, SendReport};
use tokio::sync::broadcast::{self, error::RecvError};

use crate::args::Cli;

const NEARBY_WINDOW: Duration = Duration::from_secs(3);
/// Stands for the device this one last sent files to, ahead of any device named "last".
const LAST: &str = "last";
/// Each takes up to 3 seconds.
const PROBES: usize = 3;
const DRAIN_WAIT: Duration = Duration::from_secs(2);
const BAR_TEMPLATE: &str = "{msg} [{bar:32}] {bytes}/{total_bytes} {bytes_per_sec} eta {eta}";

/// What `send` was given: paths, or a lone `-` for stdin with the name it should arrive under.
pub enum Payload {
    Paths(Vec<PathBuf>),
    Stdin(Option<String>),
}

impl Payload {
    pub fn parse(paths: Vec<PathBuf>, name: Option<String>) -> Self {
        let stdin = paths.iter().any(|path| path.as_os_str() == "-");
        match (stdin, paths.len(), name) {
            (true, 1, name) => Self::Stdin(name),
            (true, ..) => usage("- sends stdin and can't be combined with other paths"),
            (false, _, Some(_)) => usage("--name names stdin, so it needs - as the only path"),
            (false, _, None) => Self::Paths(paths),
        }
    }
}

enum Files {
    Paths(Vec<PathBuf>),
    Spooled(NamedFile),
}

fn usage(message: &str) -> ! {
    Cli::command().error(ErrorKind::ArgumentConflict, message).exit()
}

pub async fn run(
    data_dir: PathBuf,
    payload: Payload,
    targets: Vec<String>,
    queue: bool,
    json: bool,
) -> Result<()> {
    let (node, _offers) = super::start(data_dir.clone()).await?;
    let addrs = resolve(&node, &targets, json).await?;
    // Read only once the targets are known, so a typo fails before a long pipe is drained.
    let files = match payload {
        Payload::Paths(paths) => Files::Paths(paths),
        Payload::Stdin(name) => Files::Spooled(super::stdin::spool(&data_dir, name).await?),
    };
    // Piped stdin lives only as long as this run, so only paths can wait in the queue.
    let queueable = match &files {
        Files::Paths(paths) if queue => Some(paths),
        _ => None,
    };
    let mut progress = if json {
        tokio::spawn(super::json::print_events(node.events()))
    } else {
        tokio::spawn(show_progress(node.events()))
    };
    let sends = addrs.iter().map(|addr| async {
        if queueable.is_some() && is_away(&node, addr.id).await {
            return Err(Error::Unreachable("no answer to a probe".to_owned()));
        }
        match &files {
            Files::Paths(paths) => node.send(addr.clone(), paths.clone()).await,
            Files::Spooled(spooled) => node.send_named(addr.clone(), vec![copy(spooled)?]).await,
        }
    });
    let mut failure = None;
    let outcomes = tokio::select! {
        outcomes = join_all(sends) => Some(outcomes),
        () = super::interrupted() => None,
    };
    let Some(outcomes) = outcomes else {
        // Shutting down closes the connections, so receivers drop the offer at once.
        node.shutdown().await?;
        progress.abort();
        return Err(Error::Cancelled);
    };
    for ((target, addr), outcome) in targets.iter().zip(&addrs).zip(outcomes) {
        match (outcome, queueable) {
            (Ok(report), _) => show_sent(target, &report, json),
            (Err(Error::Unreachable(_)), Some(paths))
                if node.find_device(&addr.id.to_z32()).is_ok() =>
            {
                match super::queue::add(&node, addr.id, paths) {
                    Ok(queued) => super::queue::show_queued(target, &queued, json),
                    Err(error) => {
                        show_failure(target, &error, json);
                        failure = Some(error);
                    }
                }
            }
            (Err(error), _) => {
                show_failure(target, &error, json);
                failure = Some(error);
            }
        }
    }
    let shutdown = node.shutdown().await;
    // Shutdown closes the event channel, so the printer ends once it has printed the last event.
    if tokio::time::timeout(DRAIN_WAIT, &mut progress).await.is_err() {
        progress.abort();
    }
    shutdown?;
    failure.map_or(Ok(()), Err)
}

/// Whether a paired target doesn't answer, so its files are queued without the 30 seconds that
/// trying to connect to a device that is off takes. A node that just started can miss a device
/// while it is still finding it on the network, which can take a few seconds, so it asks again.
async fn is_away(node: &Node, id: EndpointId) -> bool {
    let Some(device) = node.devices().into_iter().find(|device| device.id == id) else {
        return false;
    };
    for _ in 0..PROBES {
        if node.answers(&device).await {
            return false;
        }
    }
    true
}

/// Each target gets its own handle; reads go by offset, so they never share a position.
fn copy(spooled: &NamedFile) -> Result<NamedFile> {
    let file = spooled.file.try_clone().map_err(|error| Error::Storage {
        path: PathBuf::from(&spooled.name),
        source: std::sync::Arc::new(error),
    })?;
    Ok(NamedFile { name: spooled.name.clone(), file, preview: None })
}

/// Shares text with paired devices. They copy it, or show it to copy if they ask first.
fn show_sent(target: &str, report: &SendReport, json: bool) {
    if json {
        let sent = json!({
            "event": "sent",
            "target": target,
            "id": report.id.to_string(),
            "peer_name": report.peer_name,
            "route": super::json::route_name(report.route),
            "bytes_sent": report.bytes_sent,
            "resumed_bytes": report.resumed_bytes,
        });
        println!("{sent}");
        return;
    }
    let resumed = HumanBytes(report.resumed_bytes);
    let suffix =
        if report.resumed_bytes > 0 { format!(", resumed {resumed}") } else { String::new() };
    println!(
        "Sent {} to {} over {}{suffix}",
        HumanBytes(report.bytes_sent),
        report.peer_name,
        route_name(report.route),
    );
}

/// Under `--json` this goes to stdout as an event; the command's final error still goes to stderr.
fn show_failure(target: &str, error: &Error, json: bool) {
    if json {
        let failed = json!({ "event": "send_failed", "target": target });
        println!("{}", super::json::with_error(failed, error));
    } else {
        eprintln!("{target}: {}", crate::explain::render(error));
    }
}

pub async fn text(data_dir: PathBuf, text: String, targets: Vec<String>, json: bool) -> Result<()> {
    let text = if text == "-" {
        let mut input = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut input)
            .map_err(|error| Error::Protocol(format!("reading stdin: {error}")))?;
        input
    } else {
        text
    };
    let (node, _offers) = super::start(data_dir).await?;
    let addrs = resolve(&node, &targets, json).await?;
    let sends = addrs.into_iter().map(|addr| node.send_text(addr, text.clone()));
    let mut failure = None;
    for (target, outcome) in targets.iter().zip(join_all(sends).await) {
        match outcome {
            Ok(()) if json => println!("{}", json!({ "event": "text_sent", "target": target })),
            Ok(()) => println!("Shared text with {target}"),
            Err(error) => {
                show_failure(target, &error, json);
                failure = Some(error);
            }
        }
    }
    node.shutdown().await?;
    failure.map_or(Ok(()), Err)
}

async fn resolve(node: &Node, targets: &[String], json: bool) -> Result<Vec<EndpointAddr>> {
    let mut addrs = Vec::with_capacity(targets.len());
    for target in targets {
        if target == LAST {
            addrs.push(last_target(node)?);
            continue;
        }
        match node.find_device(target) {
            Ok(device) => addrs.push(device.addr()),
            Err(Error::UnknownDevice(_)) => {
                if let Ok(id) = EndpointId::from_z32(target) {
                    addrs.push(EndpointAddr::new(id));
                    continue;
                }
                let device = node.find_nearby(target, NEARBY_WINDOW).await;
                let device = device.ok_or_else(|| Error::UnknownDevice(target.clone()))?;
                if json {
                    let unpaired = json!({
                        "event": "unpaired_target",
                        "target": target,
                        "peer": device.addr.id.to_z32(),
                    });
                    println!("{unpaired}");
                } else {
                    eprintln!(
                        "{target} isn't paired, so its name is unverified. It will be asked first."
                    );
                }
                addrs.push(device.addr);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(addrs)
}

/// The device this one last finished sending files to, from the transfer history.
fn last_target(node: &Node) -> Result<EndpointAddr> {
    let history = node.history();
    let last = history.iter().find(|past| past.direction == Direction::Sending && past.completed);
    let peer = last.ok_or(Error::NoRecentTarget)?.peer;
    let paired = node.devices().into_iter().find(|device| device.id == peer);
    Ok(paired.map_or_else(|| EndpointAddr::new(peer), |device| device.addr()))
}

async fn show_progress(mut events: broadcast::Receiver<Event>) {
    let style =
        ProgressStyle::with_template(BAR_TEMPLATE).unwrap_or_else(|_| ProgressStyle::default_bar());
    let bar = ProgressBar::hidden();
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        match event {
            Event::Started { peer_name, direction: Direction::Sending, bytes, .. } => {
                bar.set_draw_target(indicatif::ProgressDrawTarget::stderr());
                bar.set_style(style.clone());
                bar.set_length(bytes);
                bar.set_message(peer_name);
            }
            Event::RouteChanged { route, .. } => {
                bar.println(format!("Now on {}", route_name(route)));
            }
            Event::Progress { transferred, .. } => bar.set_position(transferred),
            Event::Completed { .. } | Event::Failed { .. } => bar.finish_and_clear(),
            Event::Reconnecting { .. } => bar.set_message("reconnecting"),
            Event::Waiting { .. }
            | Event::LinkReceived { .. }
            | Event::LinkText { .. }
            | Event::Present { .. }
            | Event::Absent { .. }
            | Event::Started { .. }
            | Event::Paired { .. }
            | Event::TextReceived { .. }
            | Event::QueueChanged
            | Event::QueueSettled { .. } => {}
        }
    }
}

pub fn route_name(route: Route) -> &'static str {
    match route {
        Route::Local => "the local network",
        Route::Overlay => "an overlay network",
        Route::Direct => "a direct connection",
        Route::Relay => "a relay",
    }
}
