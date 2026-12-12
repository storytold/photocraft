//! The participants panel's data: one row per peer, latest position wins.
//!
//! Presence is ephemeral ([`crate::presence`]), so the panel is a view over the board rather than
//! a second store: a cursor move replaces the row instead of appending, a reordered or duplicated
//! frame is ignored, and removing a closed socket removes its row. The UI layer renders
//! [`Participant`] values and never touches the board's clocks.

use photocraft_doc::LayerId;

use crate::presence::{PresenceBoard, PresenceEntry};
use crate::seam::Role;

/// One row of the panel.
#[derive(Clone, Debug, PartialEq)]
pub struct Participant {
    /// The session's identifier for the peer.
    pub peer: String,
    /// The role the relay holds for the peer.
    pub role: Role,
    /// The layer the peer selected, when it published one.
    pub layer: Option<LayerId>,
    /// The peer's pointer in document pixels, when it published one.
    pub cursor: Option<(f32, f32)>,
    /// Whether this row is the local peer.
    pub is_self: bool,
}

impl Participant {
    /// Whether the peer published no position (it joined and has not moved).
    pub fn is_idle(&self) -> bool {
        self.layer.is_none() && self.cursor.is_none()
    }
}

/// The panel's model: a [`PresenceBoard`] plus which peer is local.
#[derive(Clone, Debug)]
pub struct ParticipantsPanel {
    me: String,
    board: PresenceBoard,
}

impl ParticipantsPanel {
    /// A panel for `me` (the session's own peer id).
    pub fn new(me: impl Into<String>) -> ParticipantsPanel {
        ParticipantsPanel { me: me.into(), board: PresenceBoard::new() }
    }

    /// Merge entries from [`crate::session::DocSession::presence`] or a wire feed.
    ///
    /// Returns how many rows were added or replaced; `0` means the panel needs no redraw.
    pub fn merge(&mut self, entries: impl IntoIterator<Item = PresenceEntry>) -> usize {
        self.board.merge(entries)
    }

    /// Drop a peer whose socket closed.
    pub fn remove(&mut self, peer: &str) -> bool {
        self.board.remove(peer).is_some()
    }

    /// The rows, ordered by peer id so a redraw does not shuffle people.
    pub fn rows(&self) -> Vec<Participant> {
        self.board
            .handoff()
            .into_iter()
            .map(|entry| Participant {
                is_self: entry.peer == self.me,
                peer: entry.peer,
                role: entry.role,
                layer: entry.at.and_then(|at| at.layer),
                cursor: entry.at.and_then(|at| at.cursor),
            })
            .collect()
    }

    /// The local peer's row, when it has published anything.
    pub fn self_row(&self) -> Option<Participant> {
        self.board.get(&self.me).map(|entry| Participant {
            is_self: true,
            peer: entry.peer.clone(),
            role: entry.role,
            layer: entry.at.and_then(|at| at.layer),
            cursor: entry.at.and_then(|at| at.cursor),
        })
    }

    /// How many peers the panel shows.
    pub fn len(&self) -> usize {
        self.board.len()
    }

    /// Whether nobody has published presence.
    pub fn is_empty(&self) -> bool {
        self.board.is_empty()
    }

    /// The board's clock, for a driver that only redraws on change.
    pub fn clock(&self) -> u64 {
        self.board.clock()
    }

    /// The local peer's id.
    pub fn me(&self) -> &str {
        &self.me
    }
}
