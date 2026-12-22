//! Addresses a delta can name, and the id space a live session mints new layers from.
//!
//! `LayerId` is stable inside a document and in `.pcraft`, but `LayerId::fresh` is a process
//! counter: two replicas that both create a layer would hand it the same id, and the first
//! insertion would make the second a collision. RFC-0020 constraint 3 puts identity in the
//! relay's hands. At join the relay grants each peer a replica number; every layer the peer
//! creates takes its id from that replica's slice of [`SERVER_ID_BASE`]-anchored space
//! ([`LayerIdIssuer`]). A PSD file stores only its 32-bit `psd_id`, not a server id, so a
//! committed PSD reopens with file ids; the relay-issued identity lives in the live document and
//! in `.pcraft`. A layer the document already had keeps the id it was loaded with, so no replica
//! has to renumber an existing stack.

use photocraft_doc::LayerId;
use photocraft_geom::TileCoord;
use serde::{Deserialize, Serialize};

/// The bottom of the id space a live session mints from. File ids start at 1 and a PSD `lyid` is
/// a `u32`; the server range is far above both, so a document loaded from a file can never already
/// hold one of these ids.
pub const SERVER_ID_BASE: u64 = 1 << 40;

/// How many ids one replica may mint. A session that creates more than four billion layers is not
/// a document anybody edits; the bound keeps every id inside its replica's slice.
pub const IDS_PER_REPLICA: u64 = 1 << 32;

/// The first id of `replica`'s slice.
pub fn replica_base(replica: u8) -> u64 {
    SERVER_ID_BASE.saturating_add(u64::from(replica).saturating_mul(IDS_PER_REPLICA))
}

/// Whether `id` belongs to the space the relay hands out rather than to the file counter.
pub fn is_server_id(id: LayerId) -> bool {
    id.0 >= SERVER_ID_BASE
}

/// The id issuer for one replica of a live session.
///
/// `allocate` is the only way a client should mint a `LayerId` while collaborating; the server
/// hands out the replica number at join (ADR-0008), and the slice guarantee is what makes two
/// peers' creations disjoint without a round trip per layer. [`Self::note`] advances past an id
/// that came back through a journal replay, so the next allocation cannot reuse it.
#[derive(Debug)]
pub struct LayerIdIssuer {
    next: u64,
    limit: u64,
}

impl LayerIdIssuer {
    /// The issuer of replica `replica`'s slice.
    pub fn for_replica(replica: u8) -> Self {
        let base = replica_base(replica);
        Self { next: base, limit: base.saturating_add(IDS_PER_REPLICA) }
    }

    /// The next id of this replica's slice, or `None` when the slice is exhausted. An exhausted
    /// slice is refused rather than clamped to its last id: a replayed journal could already name
    /// that id.
    pub fn allocate(&mut self) -> Option<LayerId> {
        if self.next >= self.limit {
            return None;
        }
        let id = LayerId(self.next);
        self.next = self.next.saturating_add(1);
        Some(id)
    }

    /// Move the counter past `id` when it belongs to this slice, so a journal replay cannot hand
    /// the same id out again.
    pub fn note(&mut self, id: LayerId) {
        if id.0 >= self.next && id.0 < self.limit {
            self.next = id.0.saturating_add(1);
        }
    }

    /// The next id this issuer would hand out (for diagnostics and tests).
    pub fn peek(&self) -> Option<LayerId> {
        (self.next < self.limit).then_some(LayerId(self.next))
    }
}

/// Which surface of a layer a tile belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Part {
    /// The layer's own pixels (`LayerContent::Raster`).
    Pixels,
    /// The layer mask (`Layer::mask`), edited separately from the pixels (TASK §5).
    Mask,
}

/// One tile of one layer part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileAddr {
    pub layer: LayerId,
    pub part: Part,
    pub coord: TileCoord,
}

impl TileAddr {
    pub const fn new(layer: LayerId, part: Part, coord: TileCoord) -> Self {
        Self { layer, part, coord }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_replicas_mint_disjoint_ids_above_every_file_id() {
        let mut a = LayerIdIssuer::for_replica(1);
        let b = LayerIdIssuer::for_replica(2);
        let first = a.peek().expect("a fresh slice has ids");
        let second = b.peek().expect("a fresh slice has ids");
        assert!(is_server_id(first));
        assert!(is_server_id(second));
        assert_ne!(first, second);
        assert!(first.0 < second.0);
        assert_eq!(a.allocate(), Some(first));
        assert_eq!(a.allocate(), Some(LayerId(first.0 + 1)));
    }

    #[test]
    fn note_moves_past_a_replayed_id_and_never_backwards() {
        let mut a = LayerIdIssuer::for_replica(3);
        let base = a.peek().unwrap();
        a.note(LayerId(base.0 + 10));
        assert_eq!(a.peek(), Some(LayerId(base.0 + 11)));
        a.note(base);
        assert_eq!(a.peek(), Some(LayerId(base.0 + 11)));
    }

    #[test]
    fn an_exhausted_slice_refuses_instead_of_reusing_its_last_id() {
        let mut a = LayerIdIssuer::for_replica(255);
        a.next = a.limit;
        assert_eq!(a.allocate(), None);
    }
}
