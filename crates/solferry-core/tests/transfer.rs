use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use solferry_core::{Config, Error, Event, IncomingOffer, Node, NodeOptions, Visibility};
use tempfile::TempDir;
use tokio::sync::mpsc;

struct Peer {
    node: Node,
    offers: mpsc::Receiver<IncomingOffer>,
    data: PathBuf,
    _dir: TempDir,
}

async fn peer(name: &str, visibility: Visibility) -> Peer {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let config = Config {
        name: name.to_owned(),
        visibility,
        download_dir: dir.path().join("downloads"),
        ..Config::default()
    };
    config.save(&data).unwrap();
    let (node, offers) = start(&data).await;
    Peer { node, offers, data, _dir: dir }
}

async fn start(data: &Path) -> (Node, mpsc::Receiver<IncomingOffer>) {
    Node::start(NodeOptions { data_dir: data.to_owned(), isolated: true, thumbnailer: None })
        .await
        .unwrap()
}

/// Every MiB differs, so data that lands in the wrong place shows. Only one MiB is made byte by
/// byte, which an unoptimized build takes seconds to do for the larger files.
fn write_random(path: &Path, size: usize) {
    let mut block: Vec<u8> =
        (0..1024 * 1024_usize).map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes()[1]).collect();
    let mut file = fs::File::create(path).unwrap();
    for start in (0..size).step_by(block.len()) {
        block[..8].copy_from_slice(&(start as u64).to_le_bytes());
        let len = block.len().min(size - start);
        file.write_all(&block[..len]).unwrap();
    }
}

fn accept_all(mut offers: mpsc::Receiver<IncomingOffer>, destination: PathBuf) {
    tokio::spawn(async move {
        while let Some(offer) = offers.recv().await {
            offer.accept(destination.clone());
        }
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn delivers_a_directory_tree_intact() {
    let sender = peer("sender", Visibility::Everyone).await;
    let receiver = peer("receiver", Visibility::Everyone).await;
    let source = TempDir::new().unwrap();
    let root = source.path().join("album");
    fs::create_dir_all(root.join("empty")).unwrap();
    fs::create_dir_all(root.join("nested")).unwrap();
    write_random(&root.join("nested/big.bin"), 5 * 1024 * 1024);
    fs::write(root.join("zero.txt"), b"").unwrap();

    let destination = receiver.data.join("inbox");
    let mut events = receiver.node.events();
    accept_all(receiver.offers, destination.clone());
    let report = sender.node.send(receiver.node.addr(), vec![root.clone()]).await.unwrap();
    wait_for(&mut events, |event| matches!(event, Event::Completed { .. })).await;

    assert_eq!(report.resumed_bytes, 0);
    assert_eq!(
        fs::read(root.join("nested/big.bin")).unwrap(),
        fs::read(destination.join("album/nested/big.bin")).unwrap()
    );
    assert!(destination.join("album/zero.txt").is_file());
    assert!(destination.join("album/empty").is_dir());
    assert!(!destination.join(".solferry-partial").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn resumes_after_the_receiver_restarts() {
    let sender = peer("sender", Visibility::Everyone).await;
    let receiver = peer("receiver", Visibility::Everyone).await;
    let source = TempDir::new().unwrap();
    let file = source.path().join("movie.bin");
    write_random(&file, 64 * 1024 * 1024);
    let destination = receiver.data.join("inbox");

    let mut events = receiver.node.events();
    accept_all(receiver.offers, destination.clone());
    let target = receiver.node.addr();
    let first = tokio::spawn({
        let node = sender.node.clone();
        let file = file.clone();
        async move { node.send(target, vec![file]).await }
    });
    wait_for_progress(&mut events, 8 * 1024 * 1024).await;
    first.abort();
    receiver.node.shutdown().await.unwrap();

    let (restarted, offers) = start(&receiver.data).await;
    accept_all(offers, destination.clone());
    let report = sender.node.send(restarted.addr(), vec![file.clone()]).await.unwrap();

    assert!(report.resumed_bytes > 0, "resumed {} bytes", report.resumed_bytes);
    assert_eq!(fs::read(&file).unwrap(), fs::read(destination.join("movie.bin")).unwrap());
}

/// A file where a folder has to go stops delivery halfway, which leaves the same as a crash there.
#[tokio::test(flavor = "multi_thread")]
async fn files_already_in_place_are_not_delivered_twice() {
    let sender = peer("sender", Visibility::Everyone).await;
    let receiver = peer("receiver", Visibility::Everyone).await;
    let source = TempDir::new().unwrap();
    let root = source.path().join("album");
    fs::create_dir_all(root.join("nested")).unwrap();
    for name in ["edited.txt", "kept.txt", "nested/last.txt"] {
        fs::write(root.join(name), name).unwrap();
    }
    fs::write(root.join("empty.txt"), b"").unwrap();
    let album = receiver.data.join("inbox/album");
    fs::create_dir_all(&album).unwrap();
    fs::write(album.join("nested"), b"in the way").unwrap();

    accept_all(receiver.offers, receiver.data.join("inbox"));
    let failed = sender.node.send(receiver.node.addr(), vec![root.clone()]).await;
    assert!(matches!(failed, Err(Error::DeliveryFailed)), "{failed:?}");
    assert!(album.join("kept.txt").exists());
    fs::remove_file(album.join("nested")).unwrap();
    fs::write(album.join("edited.txt"), b"the user's own words").unwrap();
    sender.node.send(receiver.node.addr(), vec![root]).await.unwrap();

    let mut names: Vec<_> = fs::read_dir(&album)
        .unwrap()
        .map(|item| item.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["edited (1).txt", "edited.txt", "empty.txt", "kept.txt", "nested"]);
    assert_eq!(fs::read(album.join("edited.txt")).unwrap(), b"the user's own words");
    assert_eq!(fs::read(album.join("edited (1).txt")).unwrap(), b"edited.txt");
    assert_eq!(fs::read(album.join("nested/last.txt")).unwrap(), b"nested/last.txt");
}

async fn wait_for_progress(events: &mut tokio::sync::broadcast::Receiver<Event>, bytes: u64) {
    let wait = async {
        loop {
            if let Ok(Event::Progress { transferred, .. }) = events.recv().await
                && transferred >= bytes
            {
                return;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(30), wait).await.unwrap();
}

/// Large enough that a transfer over loopback still runs for a while after its first segment
/// records progress, which happens halfway through each of its 16 MiB segments.
const CORRUPTED_SIZE: usize = 256 * 1024 * 1024;
const SEGMENT: u64 = 16 * 1024 * 1024;

/// The staging folder of the one transfer under `partial` and the index of a segment of its first
/// file that recorded progress. A segment records only once it holds a whole step on disk.
async fn wait_for_recorded(partial: &Path) -> (PathBuf, u64) {
    let wait = async {
        loop {
            let staging = fs::read_dir(partial).ok().and_then(|mut dirs| dirs.next()?.ok());
            let recorded = staging.as_ref().and_then(|staging| {
                (0..16).find(|segment| staging.path().join(format!("0.{segment}")).exists())
            });
            if let (Some(staging), Some(segment)) = (staging, recorded) {
                return (staging.path(), segment);
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), wait).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn corrupted_partial_data_is_never_delivered() {
    let sender = peer("sender", Visibility::Everyone).await;
    let receiver = peer("receiver", Visibility::Everyone).await;
    let source = TempDir::new().unwrap();
    let file = source.path().join("doc.bin");
    write_random(&file, CORRUPTED_SIZE);
    let destination = receiver.data.join("inbox");

    accept_all(receiver.offers, destination.clone());
    let target = receiver.node.addr();
    let first = tokio::spawn({
        let sender = sender.node.clone();
        let file = file.clone();
        async move { sender.send(target, vec![file]).await }
    });
    // Progress counts bytes off the wire. Only bytes a segment recorded on disk are trusted on
    // resume, so the corruption has to land in one of those.
    let (staging, segment) = wait_for_recorded(&destination.join(".solferry-partial")).await;
    first.abort();
    receiver.node.shutdown().await.unwrap();

    let mut part = fs::File::options().read(true).write(true).open(staging.join("0")).unwrap();
    let offset = segment * SEGMENT + 1024;
    let mut byte = [0];
    part.seek(SeekFrom::Start(offset)).unwrap();
    part.read_exact(&mut byte).unwrap();
    part.seek(SeekFrom::Start(offset)).unwrap();
    part.write_all(&[byte[0] ^ 0xff]).unwrap();
    drop(part);

    let (restarted, offers) = start(&receiver.data).await;
    accept_all(offers, destination.clone());
    let failed = sender.node.send(restarted.addr(), vec![file.clone()]).await;
    assert!(matches!(failed, Err(Error::HashMismatch(_))), "{failed:?}");
    assert!(!destination.join("doc.bin").exists());

    sender.node.send(restarted.addr(), vec![file.clone()]).await.unwrap();
    assert_eq!(fs::read(&file).unwrap(), fs::read(destination.join("doc.bin")).unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_mode_refuses_strangers_until_paired() {
    let sender = peer("sender", Visibility::Everyone).await;
    let receiver = peer("receiver", Visibility::Hidden).await;
    let source = TempDir::new().unwrap();
    let file = source.path().join("note.txt");
    fs::write(&file, b"hello").unwrap();

    let refused = sender.node.send(receiver.node.addr(), vec![file.clone()]).await;
    assert!(matches!(refused, Err(Error::NotPaired)), "{refused:?}");

    let invite = receiver.node.invite();
    let device = sender.node.join(invite.code()).await.unwrap();
    assert_eq!(device.name, "receiver");
    assert!(!device.auto_accept, "pairing alone never skips the question");
    assert!(sender.node.join(invite.code()).await.is_err(), "invites are single use");

    let destination = receiver.data.join("inbox");
    accept_all(receiver.offers, destination.clone());
    sender.node.send(receiver.node.addr(), vec![file]).await.unwrap();
    assert!(destination.join("note.txt").is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn nearby_pairing_shows_one_code_and_needs_the_other_person() {
    let requester = peer("requester", Visibility::Everyone).await;
    let responder = peer("responder", Visibility::Everyone).await;
    let mut requests = responder.node.pairing_requests();

    let (shown, seen) = tokio::sync::oneshot::channel();
    let answering = tokio::spawn(async move {
        let request = requests.recv().await.unwrap();
        let code = seen.await.unwrap();
        assert_eq!(request.code, code, "both screens must show the same digits");
        request.accept();
        requests
    });
    let device = requester
        .node
        .pair_nearby(responder.node.addr(), |code| shown.send(code.to_owned()).unwrap())
        .await
        .unwrap();
    assert_eq!(device.name, "responder");
    assert!(!device.auto_accept, "pairing alone never skips the question");

    let mut requests = answering.await.unwrap();
    let stored = responder.node.devices();
    assert_eq!(stored.len(), 1);
    assert!(!stored[0].auto_accept, "pairing alone never skips the question");

    let stranger = peer("stranger", Visibility::Everyone).await;
    let declining = tokio::spawn(async move { requests.recv().await.unwrap().decline() });
    let refused = stranger.node.pair_nearby(responder.node.addr(), |_| {}).await;
    assert!(matches!(refused, Err(Error::PairingRefused)), "{refused:?}");
    declining.await.unwrap();
    assert_eq!(stranger.node.devices().len(), 0);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn never_writes_through_a_symlink_in_the_destination() {
    let sender = peer("sender", Visibility::Everyone).await;
    let receiver = peer("receiver", Visibility::Everyone).await;
    let outside = TempDir::new().unwrap();
    let destination = receiver.data.join("inbox");
    fs::create_dir_all(&destination).unwrap();
    std::os::unix::fs::symlink(outside.path(), destination.join("album")).unwrap();
    let source = TempDir::new().unwrap();
    let root = source.path().join("album");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("payload.txt"), b"data").unwrap();

    accept_all(receiver.offers, destination);
    let result = sender.node.send(receiver.node.addr(), vec![root]).await;

    assert!(result.is_err());
    assert!(!outside.path().join("payload.txt").exists());
}

async fn wait_for(
    events: &mut tokio::sync::broadcast::Receiver<Event>,
    wanted: impl Fn(&Event) -> bool,
) {
    let wait = async { while !events.recv().await.is_ok_and(|event| wanted(&event)) {} };
    tokio::time::timeout(Duration::from_secs(10), wait).await.unwrap();
}

/// A phone that comes back while the other device keeps checking on it has to say so itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_back_from_a_goodbye_shows_as_there_again() {
    let desktop = peer("desktop", Visibility::Everyone).await;
    let phone = peer("phone", Visibility::Everyone).await;
    phone.node.join(desktop.node.invite().code()).await.unwrap();
    let id = phone.node.id();
    assert!(phone.node.reachable().await.contains(&desktop.node.id()));

    let (mut events, mut checked) = (desktop.node.events(), phone.node.events());
    phone.node.leave().await;
    wait_for(&mut events, |event| matches!(event, Event::Absent { peer } if *peer == id)).await;
    assert!(!desktop.node.reachable().await.contains(&id), "still down as gone");
    wait_for(&mut checked, |event| matches!(event, Event::Present { .. })).await;

    phone.node.reachable().await;
    wait_for(&mut events, |event| matches!(event, Event::Present { peer } if *peer == id)).await;
    assert!(desktop.node.reachable().await.contains(&id));
}
