use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use iroh::EndpointId;
use solferry_proto::Entry;

use crate::event::TransferId;
use crate::transfer::files_id;

/// Longer than the sender keeps retrying after losing the connection, so a sender that is still
/// retrying always finds its transfer remembered.
pub(crate) const GRACE: Duration = Duration::from_secs(600);

/// Transfers the user accepted that may come back after losing their connection. A sender that
/// reconnects offers the same files again; those continue where they stopped without asking twice.
#[derive(Debug, Default)]
pub(crate) struct Accepted(HashMap<TransferId, Answer>);

#[derive(Debug)]
struct Answer {
    /// The transfer as the sender names it, which the app knows it by.
    id: TransferId,
    destination: PathBuf,
    since: Instant,
}

/// Names a sender's files by their content as offered, not by the id the sender claims, so a
/// different set of files can never ride on an earlier answer.
pub(crate) fn key(peer: EndpointId, entries: &[Entry]) -> TransferId {
    files_id(peer, entries.iter())
}

impl Accepted {
    /// Where an earlier answer saved these files, if it still holds. Answers leave through
    /// [`Self::expire`], [`Self::release`] or [`Self::cancel`], never here, so whoever waits on
    /// one learns its end.
    pub(crate) fn destination(&self, key: TransferId) -> Option<PathBuf> {
        let answer = self.0.get(&key)?;
        (answer.since.elapsed() < GRACE).then(|| answer.destination.clone())
    }

    /// Keeps an answer for a while, from now. Returns when, to tell this hold from later ones.
    pub(crate) fn hold(
        &mut self,
        key: TransferId,
        id: TransferId,
        destination: PathBuf,
    ) -> Instant {
        let since = Instant::now();
        self.0.insert(key, Answer { id, destination, since });
        since
    }

    /// Whether the answer held `since` is still the one that counts.
    pub(crate) fn is_held(&self, key: TransferId, since: Instant) -> bool {
        self.0.get(&key).is_some_and(|answer| answer.since == since)
    }

    /// Forgets an answer held `since` and not taken up again, saying whether it was.
    pub(crate) fn expire(&mut self, key: TransferId, since: Instant) -> bool {
        let unused = self.is_held(key, since);
        if unused {
            self.0.remove(&key);
        }
        unused
    }

    pub(crate) fn release(&mut self, key: TransferId) {
        self.0.remove(&key);
    }

    /// Forgets the answer for a transfer the user cancelled, saying whether there was one.
    pub(crate) fn cancel(&mut self, id: TransferId) -> bool {
        let before = self.0.len();
        self.0.retain(|_, answer| answer.id != id);
        self.0.len() < before
    }
}
