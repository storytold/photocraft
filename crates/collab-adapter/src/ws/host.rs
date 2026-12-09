//! The cabinet host: a real socket in front of the relay, not an in-process pair.
//!
//! [`RelayService`](super::RelayService) answers one authenticated peer over a [`Wire`](super::Wire);
//! [`RelayHost`] supplies both halves a deployment needs around it: a TCP listener a browser can
//! dial, and the RFC 6455 server handshake ([`TcpWebSocket::accept`](super::native::TcpWebSocket::accept)).
//! Each accepted connection gets its own [`RelayService`](super::RelayService) thread and the same
//! authoritative [`MockRelay`], so two browsers in two processes converge through one room exactly
//! as the in-process cases do.
//!
//! ## Identity
//!
//! The cabinet terminates TLS and authenticates the user; it passes the settled socket down and
//! names the peer in the request target: `GET /session?peer=alice`. This host trusts that and
//! nothing else — the connection is refused (a WebSocket close, code 1008) when the target names
//! no peer, and a name is limited to ASCII letters, digits, `-` and `_`. The role still comes from
//! the join frame, because the relay is the one that decides it; the name here is what the relay
//! records as the connection's author. A production host reads a signed identity instead of the
//! query; the wire does not change.
//!
//! ## Lifetime
//!
//! [`RelayHost::bind`] returns once the listener is bound, so the URL is usable immediately.
//! [`RelayHost::shutdown`] stops accepting, unblocks the accept thread by dialling itself, and
//! joins it; live connections end when their peer closes. `Drop` calls it, so a test that forgets
//! the host still stops the thread.

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;

use super::RelayService;
use super::native::TcpWebSocket;
use crate::relay::MockRelay;
use crate::wire::WireError;

/// A listener that serves one relay over real WebSocket connections.
pub struct RelayHost {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    live: Arc<AtomicUsize>,
    accept: Option<JoinHandle<()>>,
}

impl RelayHost {
    /// Bind `addr` (`"127.0.0.1:0"` for an ephemeral port) and start accepting.
    pub fn bind(relay: MockRelay, addr: &str) -> Result<RelayHost, WireError> {
        let listener = TcpListener::bind(addr).map_err(|error| WireError::Io(error.to_string()))?;
        let addr = listener.local_addr().map_err(|error| WireError::Io(error.to_string()))?;
        let stop = Arc::new(AtomicBool::new(false));
        let live = Arc::new(AtomicUsize::new(0));
        let thread_stop = Arc::clone(&stop);
        let thread_live = Arc::clone(&live);
        let accept = std::thread::spawn(move || accept_loop(listener, relay, thread_stop, thread_live));
        Ok(RelayHost { addr, stop, live, accept: Some(accept) })
    }

    /// The address the listener is bound to (resolved, so a `:0` bind reports its port).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The URL a peer dials. The peer name is the identity the cabinet authenticated.
    pub fn url(&self, peer: &str) -> String {
        format!("ws://{}/session?peer={peer}", self.addr)
    }

    /// How many connections a [`RelayService`](super::RelayService) is serving right now.
    pub fn live_connections(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }

    /// Stop accepting and wait for the accept thread. Live connections are the peers' to close.
    pub fn shutdown(&mut self) {
        if self.accept.is_none() {
            return;
        }
        self.stop.store(true, Ordering::SeqCst);
        // The accept thread is blocked in `accept`: one more dial unblocks it.
        let _ = TcpStream::connect(self.addr);
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

impl Drop for RelayHost {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl std::fmt::Debug for RelayHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayHost").field("addr", &self.addr).field("live", &self.live_connections()).finish()
    }
}

fn accept_loop(listener: TcpListener, relay: MockRelay, stop: Arc<AtomicBool>, live: Arc<AtomicUsize>) {
    for incoming in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = incoming else { continue };
        let Ok((mut socket, target)) = TcpWebSocket::accept(stream) else { continue };
        let Some(peer) = peer_of(&target) else {
            // A connection the cabinet did not name cannot be given a role: close it as a policy
            // violation instead of serving an anonymous peer.
            socket.close_with(1008, "the session target names no peer");
            continue;
        };
        let relay = relay.clone();
        let live = Arc::clone(&live);
        std::thread::spawn(move || {
            live.fetch_add(1, Ordering::SeqCst);
            RelayService::new(relay, peer).serve(Box::new(socket));
            live.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

/// The peer a request target names: `/session?peer=alice`.
///
/// The name is what the cabinet authenticated, so it is deliberately narrow: ASCII letters,
/// digits, `-`, `_`, at most 64 bytes. Anything else is a connection the host will not serve.
fn peer_of(target: &str) -> Option<String> {
    let query = target.split_once('?')?.1;
    let raw = query.split('&').find_map(|pair| pair.strip_prefix("peer="))?;
    if raw.is_empty() || raw.len() > 64 {
        return None;
    }
    if !raw.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_') {
        return None;
    }
    Some(raw.to_owned())
}

#[cfg(test)]
mod tests {
    use super::peer_of;

    #[test]
    fn a_peer_name_is_narrow_and_required() {
        assert_eq!(peer_of("/session?peer=alice").as_deref(), Some("alice"));
        assert_eq!(peer_of("/session?room=x&peer=bob-2").as_deref(), Some("bob-2"));
        assert_eq!(peer_of("/session"), None);
        assert_eq!(peer_of("/session?peer="), None);
        assert_eq!(peer_of("/session?peer=alice%20").as_deref(), None);
        assert_eq!(peer_of("/session?peer=../../etc").as_deref(), None);
    }
}
