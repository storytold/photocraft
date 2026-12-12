//! The socket state a client driver sees: a link that can be cut and reopened.
//!
//! The session seam ([`crate::seam::Session`]) is synchronous: an implementation keeps its own
//! queue and answers from it. That leaves one transport fact the adapter must still model — a
//! link that is down. [`Link`] wraps any backend and answers [`RefusalCode::Offline`] while it is
//! cut, instead of blocking or pretending the request crossed. Nothing is silently dropped: the
//! caller keeps the delta and resends it after the link is back, and a reconnect replays the
//! journal from the version this replica applied.
//!
//! This is not a wire format. The WebSocket (native and wasm) and the cabinet host bridge sit in
//! the server and client layers above the adapter; they implement the same seam and hand a fresh
//! backend to [`Link::reopen`] (or to [`crate::session::DocSession::reconnect`]).

use crate::presence::PresenceEntry;
use crate::seam::{Accepted, Delivery, Edit, Join, Peer, Presence, Refusal, RefusalCode, Role, Session};

/// A session link that can lose its socket and come back.
///
/// The wrapper delegates every request to the backend while it is open and refuses with
/// [`RefusalCode::Offline`] while it is cut. Reopening takes a new backend — the driver builds it
/// from the socket it now has, so the adapter never reconnects a transport it does not own.
pub struct Link {
    inner: Option<Box<dyn Session>>,
}

impl Link {
    /// A link around a live backend.
    pub fn connect(inner: Box<dyn Session>) -> Link {
        Link { inner: Some(inner) }
    }

    /// Cut the link: every request is refused until [`Link::reopen`]. Nothing is queued here;
    /// the caller owns the request and decides whether to resend it.
    pub fn cut(&mut self) {
        self.inner = None;
    }

    /// Put a fresh backend on the link.
    pub fn reopen(&mut self, inner: Box<dyn Session>) {
        self.inner = Some(inner);
    }

    /// Whether requests still go through.
    pub fn is_open(&self) -> bool {
        self.inner.is_some()
    }

    fn backend(&mut self) -> Result<&mut (dyn Session + 'static), Refusal> {
        self.inner.as_deref_mut().ok_or_else(|| Refusal::new(RefusalCode::Offline, "the transport link is cut; reconnect and resend"))
    }
}

impl Session for Link {
    fn join(&mut self, role: Role, since: Option<u64>) -> Result<Join, Refusal> {
        self.backend()?.join(role, since)
    }

    fn submit(&mut self, edit: Edit, base: u64) -> Result<Accepted, Refusal> {
        self.backend()?.submit(edit, base)
    }

    fn receive(&mut self, since: u64) -> Result<Vec<Delivery>, Refusal> {
        self.backend()?.receive(since)
    }

    fn publish_presence(&mut self, at: Option<Presence>) -> Result<(), Refusal> {
        self.backend()?.publish_presence(at)
    }

    fn presence_since(&mut self, since: u64) -> Result<Vec<PresenceEntry>, Refusal> {
        self.backend()?.presence_since(since)
    }

    fn peers(&self) -> Vec<Peer> {
        // A cut link has no view; an empty panel beats a stale one that never updates.
        self.inner.as_ref().map(|backend| backend.peers()).unwrap_or_default()
    }
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Link").field("open", &self.inner.is_some()).finish()
    }
}
