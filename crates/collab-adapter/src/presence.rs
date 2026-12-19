//! Ephemeral presence: who else is in the session and where they are.
//!
//! Presence is the transport's data half, not the document's. Publishing a cursor or a selected
//! layer moves a clock, never the sequence: it is not journalled, not replayed and not part of a
//! snapshot. The relay stamps the peer's role from the session identity and fans the entry out;
//! a replica keeps the latest entry per peer, so a reordered or duplicated frame cannot move a
//! cursor backwards. The socket itself (WebSocket, host bridge) lives outside this crate; what is
//! here is what such a socket carries and what the participants panel reads.
//!
//! A joining or reconnecting peer gets the [`PresenceBoard::handoff`] — the current entry per
//! peer — instead of a replay, exactly like the document join hands over the state rather than
//! every operation that produced it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::seam::{Presence, Role};

/// One peer's current position, stamped by the relay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PresenceEntry {
    /// The session's identifier for the peer.
    pub peer: String,
    /// The role the relay holds for the peer; a frame never names its own role.
    pub role: Role,
    /// The layer the peer has selected and the pointer, when the session sends one.
    pub at: Option<Presence>,
    /// The presence clock the entry was published at. Latest wins per peer.
    pub clock: u64,
}

impl PresenceEntry {
    /// Whether the entry carries no position at all (a peer that joined and published nothing).
    pub fn is_empty(&self) -> bool {
        self.at.is_none()
    }
}

/// The latest presence entry per peer, with a monotonic clock.
///
/// One entry per peer: a cursor move replaces the previous cursor for that peer instead of
/// growing a list, and a stale frame merged out of order is ignored because its clock is not
/// newer. The board is the client's view; the relay keeps its own and fans out entries.
#[derive(Clone, Debug, Default)]
pub struct PresenceBoard {
    entries: BTreeMap<String, PresenceEntry>,
    clock: u64,
}

impl PresenceBoard {
    /// An empty board whose clock starts at zero.
    pub fn new() -> PresenceBoard {
        PresenceBoard::default()
    }

    /// Publish `at` for `peer` and return the entry the relay would fan out.
    pub fn publish(&mut self, peer: impl Into<String>, role: Role, at: Option<Presence>) -> PresenceEntry {
        self.clock = self.clock.saturating_add(1);
        let entry = PresenceEntry { peer: peer.into(), role, at, clock: self.clock };
        self.entries.insert(entry.peer.clone(), entry.clone());
        entry
    }

    /// Forget a peer, e.g. when its socket closed: a stale cursor never lingers in the panel.
    pub fn remove(&mut self, peer: &str) -> Option<PresenceEntry> {
        self.entries.remove(peer)
    }

    /// The current entry per peer, ordered by peer id. This is the join handoff.
    pub fn handoff(&self) -> Vec<PresenceEntry> {
        self.entries.values().cloned().collect()
    }

    /// The entry held for one peer.
    pub fn get(&self, peer: &str) -> Option<&PresenceEntry> {
        self.entries.get(peer)
    }

    /// Merge entries with latest-wins per peer. An entry whose clock is not newer than the one
    /// held is ignored, so a duplicated, reordered or stale frame is idempotent. Returns how many
    /// entries were added or replaced, so a panel can skip a redraw when nothing changed.
    pub fn merge(&mut self, entries: impl IntoIterator<Item = PresenceEntry>) -> usize {
        let mut changed = 0;
        for entry in entries {
            self.clock = self.clock.max(entry.clock);
            let newer = self.entries.get(&entry.peer).is_none_or(|held| entry.clock > held.clock);
            if newer {
                self.entries.insert(entry.peer.clone(), entry);
                changed += 1;
            }
        }
        changed
    }

    /// The version clock of this board: the highest entry clock it holds.
    pub fn clock(&self) -> u64 {
        self.clock
    }

    /// How many peers the board holds an entry for.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the board holds no peer.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
