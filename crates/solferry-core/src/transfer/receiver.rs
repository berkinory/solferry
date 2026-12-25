use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use solferry_proto::{
    Entry, FileResult, FileStart, Finalized, HASH_LEN, read_small_frame, write_frame,
};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;

use super::segments::{Progress, segments};
use super::staging::{Segment, forget, write_part};
use super::{CHUNK_SIZE, Meter, Staging, Throttle};
use crate::error::{Error, Result};

const CLOSE_WAIT: Duration = Duration::from_secs(5);
const WRITE_BEHIND: usize = 16;
/// Files written at once, each with a thread, an open file and up to 2 MiB of buffers. Keep it at
/// or above the sender's `STREAM_CONCURRENCY`: streams waiting for a writer hold connection
/// window, and with fewer writers they could hold all of it while every writer waits for data.
const MAX_WRITERS: usize = 32;
/// Streams the sender may have open during a transfer. A small file needs a whole stream, so this
/// is how many arrive per round trip. Those without a writer stay in the connection window.
const TRANSFER_STREAMS: u32 = 512;

/// One segment for a writer thread, answered with the hash of what is on disk.
type Job = (Arc<Segment>, mpsc::Receiver<Bytes>, oneshot::Sender<Result<blake3::Hash>>);

#[derive(Debug)]
pub(crate) struct Plan {
    pub(crate) destination: PathBuf,
    pub(crate) entries: Vec<Entry>,
    pub(crate) targets: Vec<PathBuf>,
    pub(crate) progress: Progress,
    pub(crate) staging: Staging,
}

pub(crate) async fn run(
    connection: &Connection,
    control: &mut SendStream,
    plan: Plan,
    meter: Arc<Meter>,
    throttle: Throttle,
) -> Result<Vec<PathBuf>> {
    let plan = Arc::new(plan);
    let needed: usize = plan.progress.iter().map(Vec::len).sum();
    let (results, mut pending) = mpsc::channel::<FileResult>(32);
    let mut files = JoinSet::new();
    let mut idle_writers = Vec::new();
    let mut accepted = 0;
    let mut completed = 0;
    let seen = Arc::new(Mutex::new(HashSet::new()));
    // Every segment is checked even after one fails, so each damaged one forgets itself and the
    // next attempt sends exactly those again.
    let mut damaged = None;

    connection.set_max_concurrent_uni_streams(TRANSFER_STREAMS.into());
    while completed < needed {
        tokio::select! {
            stream = connection.accept_uni(), if accepted < needed && files.len() < MAX_WRITERS => {
                let stream = stream.map_err(|_| Error::ConnectionLost)?;
                accepted += 1;
                let (plan, seen) = (plan.clone(), seen.clone());
                let (meter, results, throttle) = (meter.clone(), results.clone(), throttle.clone());
                let writer = idle_writers.pop().unwrap_or_else(start_writer);
                files.spawn(async move {
                    let outcome = receive_segment(
                        stream, &writer, &plan, &seen, &meter, &results, &throttle,
                    )
                    .await;
                    (writer, outcome)
                });
            }
            Some(result) = pending.recv() => write_frame(control, &result).await?,
            Some(joined) = files.join_next() => {
                let (writer, outcome) =
                    joined.map_err(|error| Error::Protocol(error.to_string()))?;
                idle_writers.push(writer);
                match outcome {
                    Err(Error::HashMismatch(name)) => {
                        damaged.get_or_insert(Error::HashMismatch(name));
                    }
                    Err(error) => return Err(error),
                    Ok(()) => {}
                }
                completed += 1;
            }
        }
    }
    drop(results);
    while let Some(result) = pending.recv().await {
        write_frame(control, &result).await?;
    }
    if let Some(error) = damaged {
        let _ = control.finish();
        let _ = tokio::time::timeout(CLOSE_WAIT, connection.closed()).await;
        return Err(error);
    }

    let finished = plan.clone();
    let delivered = tokio::task::spawn_blocking(move || {
        finished.staging.finalize(&finished.destination, &finished.entries, &finished.targets)
    })
    .await
    .map_err(|error| Error::Protocol(error.to_string()))?;
    write_frame(control, &Finalized { ok: delivered.is_ok() }).await?;
    let _ = tokio::time::timeout(CLOSE_WAIT, connection.closed()).await;
    delivered
}

/// Accepts a stream only for a segment that was offered, starting exactly where the receiver said
/// it stopped, and only once.
fn claim(plan: &Plan, seen: &Mutex<HashSet<(u32, u32)>>, start: &FileStart) -> Result<Segment> {
    let (index, number) = (start.index as usize, start.segment as usize);
    let range = plan.entries.get(index).and_then(|entry| segments(entry).get(number).cloned());
    let held = plan.progress.get(index).and_then(|held| held.get(number)).copied();
    let (Some(range), Some(held)) = (range, held) else {
        return Err(Error::Protocol(format!("unexpected file stream {index}.{number}")));
    };
    let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
    if range.start + held != start.offset || !seen.insert((start.index, start.segment)) {
        return Err(Error::Protocol(format!("unexpected file stream {index}.{number}")));
    }
    Ok(Segment {
        part: plan.staging.part(index),
        progress: plan.staging.progress_file(index, number),
        range,
        held,
    })
}

/// A thread that writes one segment after another until its sender is dropped. A blocking task per
/// file would not bound the threads: tokio starts another one while the last is still winding down.
fn start_writer() -> mpsc::Sender<Job> {
    let (jobs, mut queue) = mpsc::channel::<Job>(1);
    tokio::task::spawn_blocking(move || {
        while let Some((segment, chunks, hash)) = queue.blocking_recv() {
            let _ = hash.send(write_part(&segment, chunks));
        }
    });
    jobs
}

async fn receive_segment(
    mut stream: RecvStream,
    writer: &mpsc::Sender<Job>,
    plan: &Plan,
    seen: &Mutex<HashSet<(u32, u32)>>,
    meter: &Meter,
    results: &mpsc::Sender<FileResult>,
    throttle: &Throttle,
) -> Result<()> {
    let start: FileStart = read_small_frame(&mut stream).await?;
    let segment = Arc::new(claim(plan, seen, &start)?);
    let remaining = segment.range.end - segment.range.start - segment.held;
    let (chunks, incoming) = mpsc::channel::<Bytes>(WRITE_BEHIND);
    let (hash, written) = oneshot::channel();
    let stopped = || Error::Protocol("a file writer stopped".to_owned());
    writer.send((segment.clone(), incoming, hash)).await.map_err(|_| stopped())?;
    let received = pump(&mut stream, remaining, &chunks, meter, throttle).await;
    drop(chunks);
    let actual = written.await.map_err(|_| stopped())??;
    let expected = received?;

    let ok = actual == expected;
    if !ok {
        forget(&segment);
    }
    let _ = results.send(FileResult { index: start.index, ok, segment: start.segment }).await;
    if ok {
        Ok(())
    } else {
        Err(Error::HashMismatch(plan.entries[start.index as usize].path.clone()))
    }
}

async fn pump(
    stream: &mut RecvStream,
    mut remaining: u64,
    chunks: &mpsc::Sender<Bytes>,
    meter: &Meter,
    throttle: &Throttle,
) -> Result<blake3::Hash> {
    while remaining > 0 {
        let limit = usize::try_from(remaining).unwrap_or(CHUNK_SIZE).min(CHUNK_SIZE);
        let chunk = stream.read_chunk(limit).await.map_err(|_| Error::ConnectionLost)?;
        let chunk = chunk.ok_or(Error::ConnectionLost)?;
        remaining -= chunk.len() as u64;
        throttle.pass(chunk.len()).await;
        meter.add(chunk.len() as u64);
        chunks.send(chunk).await.map_err(|_| Error::ConnectionLost)?;
    }
    let mut hash = [0; HASH_LEN];
    stream.read_exact(&mut hash).await.map_err(|_| Error::ConnectionLost)?;
    Ok(blake3::Hash::from_bytes(hash))
}
