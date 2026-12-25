use std::collections::HashSet;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Arc;

use indicatif::HumanBytes;
use serde_json::json;
use solferry_core::{Direction, Event, Node, QUEUE_DAYS, QueueOutcome, Result};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::prompt::{self, Question};
use super::send::route_name;

pub async fn run(
    data_dir: PathBuf,
    dir: Option<PathBuf>,
    yes: bool,
    once: bool,
    json: bool,
) -> Result<()> {
    let (mut node, mut offers) = super::start(data_dir.clone()).await?;
    let destination = dir.unwrap_or_else(|| node.config().download_dir.clone());
    let mut events = node.events();
    let mut pairings = node.pairing_requests();
    let (blocks, mut to_block) = mpsc::unbounded_channel();
    let questions = prompt::spawn(json, blocks);
    // Under --json stdin is the answer channel by contract, so only plain output can be headless.
    let headless = !json && !std::io::stdin().is_terminal();
    let mut queue = deliver_queued(node.clone());
    let mut receiving = HashSet::new();
    if json {
        let ready = json!({
            "event": "ready",
            "id": node.id().to_z32(),
            "name": node.config().name,
            "dir": destination,
        });
        println!("{ready}");
    } else {
        println!("{} is ready ({})", node.config().name, node.id().to_z32());
        println!("Saving to {}", destination.display());
    }
    loop {
        tokio::select! {
            offer = offers.recv() => {
                let Some(offer) = offer else { break };
                let summary = &offer.summary;
                if summary.auto_accept || (yes && summary.paired) {
                    offer.accept(destination.clone());
                } else if yes && headless {
                    eprintln!(
                        "Refused files from {} ({}): not paired, and --yes only takes files from paired devices",
                        summary.peer_name,
                        summary.peer.to_z32(),
                    );
                    offer.decline();
                } else {
                    let _ = questions.send(Question::Offer(offer, destination.clone()));
                }
            }
            Some(request) = pairings.recv() => {
                let _ = questions.send(Question::Pairing(request));
            }
            Some(peer) = to_block.recv() => {
                match node.block(peer, None) {
                    Err(error) if json => eprintln!("{}", crate::explain::fields(&error)),
                    Err(error) => eprintln!("{}", crate::explain::render(&error)),
                    Ok(()) => {}
                }
            }
            event = events.recv() => {
                let Ok(event) = event else { continue };
                if json {
                    println!("{}", super::json::encode(&event));
                } else {
                    report(&event);
                }
                match event {
                    Event::Started { id, direction: Direction::Receiving, .. } => {
                        receiving.insert(id);
                    }
                    Event::Completed { id, .. } if once && receiving.contains(&id) => break,
                    _ => {}
                }
            }
            () = node.wants_restart() => {
                // Waited for, so it has let go of the queue before the next one asks for it.
                queue.abort();
                let _ = queue.await;
                node.shutdown().await?;
                (node, offers) = super::start(data_dir.clone()).await?;
                (events, pairings) = (node.events(), node.pairing_requests());
                queue = deliver_queued(node.clone());
            }
            () = super::interrupted() => break,
        }
    }
    queue.abort();
    node.shutdown().await
}

/// Only paths queue from the CLI, so there is nothing for it to reopen.
fn deliver_queued(node: Node) -> JoinHandle<()> {
    tokio::spawn(async move { node.deliver_queued(Arc::new(|_| None)).await })
}

pub fn file_count(files: usize) -> String {
    if files == 1 { "1 file".to_owned() } else { format!("{files} files") }
}

fn report(event: &Event) {
    match event {
        Event::Started {
            peer_name, direction: Direction::Receiving, route, files, bytes, ..
        } => {
            let size = HumanBytes(*bytes);
            println!(
                "Receiving {}, {size} from {peer_name} over {}",
                file_count(*files),
                route_name(*route)
            );
        }
        Event::TextReceived { peer_name, text, .. } => {
            println!("Text from {peer_name}:\n{}", super::printable(text));
        }
        Event::RouteChanged { route, .. } => println!("Now on {}", route_name(*route)),
        Event::Completed { id, .. } => println!("Transfer {id} finished"),
        Event::Failed { id, error } => {
            eprintln!("Transfer {id}: {}", crate::explain::render(error));
        }
        Event::QueueSettled { entry, outcome } => match outcome {
            QueueOutcome::Delivered => {
                println!("Delivered queued {} to {}", entry.label, entry.peer_name);
            }
            QueueOutcome::Failed(error) => eprintln!(
                "Queued {} for {}: {}",
                entry.label,
                entry.peer_name,
                crate::explain::render(error)
            ),
            QueueOutcome::Expired => println!(
                "Gave up on {} for {} after {QUEUE_DAYS} days",
                entry.label, entry.peer_name
            ),
            QueueOutcome::Cancelled => {}
        },
        _ => {}
    }
}
