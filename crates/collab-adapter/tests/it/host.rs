//! The cabinet host: the relay behind a real WebSocket, reached by the desktop and browser
//! profiles.
//!
//! Every case here dials a `TcpListener` (`RelayHost`) instead of handing a `RelayService` a
//! `Loopback`, so the handshake, the frame codec, the correlation ids and the reconnect path are
//! the ones a deployed host serves. Two profiles are covered: `WireSession` (the desktop's
//! blocking seam) and `BrowserSession` (the browser's frame loop) over a `BridgedLink`, which is
//! the browser's data plane on a native socket.

use std::time::{Duration, Instant};

use photocraft_collab_adapter::{
    Actor, BridgedLink, BrowserEvent, BrowserSession, ClientMsg, DocSession, MockRelay, Presence, Refusal, RelayHost, Role, ServerMsg, TcpWebSocket, Wire,
    WireError, WireSession, diff,
};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerId};
use photocraft_geom::{Rect, Size};

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const DEADLINE: Duration = Duration::from_secs(10);

fn base() -> Document {
    let mut doc = Document::new("host", Size::new(600, 600), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::raster("Paint", doc.pixel_format()));
    doc.layers.push(Layer::raster("Other", doc.pixel_format()));
    doc
}

fn paint(doc: &mut Document, layer: LayerId, x: i32, y: i32, rgba: [f32; 4]) {
    let l = doc.layer_mut(layer).expect("a layer");
    let surface = l.surface_mut().expect("a raster surface");
    let px = photocraft_raster::from_rgba(&surface.format(), rgba);
    surface.fill_rect(Rect::from_xywh(x, y, 8, 8), &px);
}

fn stroke(doc: &Document, layer: LayerId, x: i32, y: i32, rgba: [f32; 4]) -> photocraft_collab_adapter::ChangeSet {
    let mut after = doc.clone();
    paint(&mut after, layer, x, y, rgba);
    diff(doc, &after).expect("the dab reads")
}

fn same(a: &Document, b: &Document) -> bool {
    diff(a, b).expect("the documents are readable").is_empty()
}

fn pixel(doc: &Document, layer: LayerId, x: i32, y: i32) -> [u8; 4] {
    let surface = doc.layer(layer).and_then(|l| l.surface()).expect("a raster surface");
    surface.rgba(x, y).map(|channel| (channel * 255.0).round() as u8)
}

/// A desktop client on a real socket.
fn desktop(relay: &RelayHost, peer: &str, starting: &Document, actor: Actor, role: Role) -> DocSession {
    let socket = TcpWebSocket::connect(&relay.url(peer)).expect("the host upgrades the connection");
    DocSession::join_from(starting.clone(), peer, actor, role, 200, Box::new(WireSession::new(Box::new(socket))), 0).expect("the desktop join answers")
}

/// Drive a browser profile's frame loop until `done`, sending every frame it hands over.
fn drive(session: &mut BrowserSession, link: &BridgedLink, done: impl Fn(&BrowserSession) -> bool) -> Result<Vec<BrowserEvent>, Refusal> {
    let deadline = Instant::now() + DEADLINE;
    let mut events = Vec::new();
    loop {
        while let Some(frame) = session.poll_outgoing() {
            link.send_frame(&frame).map_err(|error| Refusal::new(photocraft_collab_adapter::RefusalCode::Offline, error.to_string()))?;
        }
        match session.step() {
            Ok(Some(event)) => events.push(event),
            Ok(None) => {
                if done(session) {
                    return Ok(events);
                }
                if Instant::now() > deadline {
                    panic!("the browser profile did not settle in {DEADLINE:?}");
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(refusal) => return Err(refusal),
        }
    }
}

fn browser(relay: &RelayHost, peer: &str, starting: &Document, actor: Actor, role: Role) -> (BrowserSession, BridgedLink) {
    let (socket, link) = BridgedLink::open(&relay.url(peer)).expect("the browser profile dials the host");
    let session = BrowserSession::join_from(starting.clone(), peer, actor, role, 200, socket, 0).expect("the join queues");
    (session, link)
}

/// Wait for the host to have served the connections a case opened.
fn wait_for_connections(relay: &RelayHost, expected: usize) {
    let deadline = Instant::now() + DEADLINE;
    while relay.live_connections() < expected {
        assert!(Instant::now() <= deadline, "the host did not reach {expected} live connections");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Two desktop clients, a real TCP socket and the RFC 6455 handshake, converge; presence is not
/// journalled and roles are the relay's.
#[test]
fn two_desktop_clients_converge_over_a_real_socket() {
    let relay = MockRelay::new(base());
    let host = RelayHost::bind(relay.clone(), "127.0.0.1:0").expect("a loopback listener");
    let starting = relay.document().expect("the relay holds a document");

    let mut alice = desktop(&host, "alice", &starting, Actor(1), Role::Owner);
    let mut bob = desktop(&host, "bob", &starting, Actor(2), Role::Editor);
    wait_for_connections(&host, 2);
    let layer = alice.doc.layers[0].id;

    alice.submit("paint.stroke", stroke(&alice.doc, layer, 10, 10, RED)).expect("alice paints");
    assert_eq!(relay.head(), 1, "one stroke is one version");
    bob.sync().expect("bob reads the tail over his own socket");
    assert!(same(&alice.doc, &bob.doc));
    assert!(same(&relay.document().expect("a document"), &bob.doc));
    assert_eq!(pixel(&bob.doc, layer, 10, 10), [255, 0, 0, 255]);

    bob.submit("paint.stroke", stroke(&bob.doc, layer, 20, 20, GREEN)).expect("bob paints");
    alice.sync().expect("alice reads bob's stroke");
    assert!(same(&alice.doc, &bob.doc));
    assert_eq!(pixel(&alice.doc, layer, 10, 10), [255, 0, 0, 255], "bob's stroke did not erase alice's");

    let head = relay.head();
    alice.publish_presence(Some(Presence { layer: Some(layer), cursor: Some((12.0, 34.0)) })).expect("alice publishes presence");
    assert_eq!(relay.head(), head, "presence does not spend a version");
    bob.presence_updates().expect("bob reads the presence feed");
    assert!(bob.presence().iter().any(|entry| entry.peer == "alice"));

    let roles = relay.roles();
    assert_eq!(roles.get("alice").copied(), Some(Role::Owner));
    assert_eq!(roles.get("bob").copied(), Some(Role::Editor));
}

/// A cut socket reopens through the host and replays only the tail; the undo step survives.
#[test]
fn a_reconnect_replays_the_tail_over_a_socket() {
    let relay = MockRelay::new(base());
    let host = RelayHost::bind(relay.clone(), "127.0.0.1:0").expect("a loopback listener");
    let starting = relay.document().expect("the relay holds a document");

    let mut alice = desktop(&host, "alice", &starting, Actor(1), Role::Owner);
    let mut bob = desktop(&host, "bob", &starting, Actor(2), Role::Editor);
    let layer = alice.doc.layers[0].id;

    alice.submit("paint.stroke", stroke(&alice.doc, layer, 10, 10, RED)).expect("alice paints");
    bob.sync().expect("bob reads the tail");
    assert_eq!(bob.version(), 1);

    // Bob goes away while alice paints; the room keeps the version and the journal.
    alice.submit("paint.stroke", stroke(&alice.doc, layer, 40, 40, GREEN)).expect("alice paints again");
    assert_eq!(relay.head(), 2, "the cut peer missed one operation");

    let socket = TcpWebSocket::connect(&host.url("bob")).expect("the host upgrades the reconnection");
    bob.reconnect(Box::new(WireSession::new(Box::new(socket)))).expect("the reconnect replays the tail");
    assert_eq!(bob.version(), 2, "the replay caught up to the relay's head");
    assert!(same(&alice.doc, &bob.doc));
    assert_eq!(pixel(&bob.doc, layer, 40, 40), [0, 255, 0, 255], "the missed stroke arrived");
    assert!(alice.can_undo(), "the owner kept his step");
}

/// A connection the cabinet did not name is closed as a policy violation instead of serving an
/// anonymous peer.
#[test]
fn a_target_without_a_peer_is_closed() {
    let relay = MockRelay::new(base());
    let host = RelayHost::bind(relay.clone(), "127.0.0.1:0").expect("a loopback listener");
    let mut socket = TcpWebSocket::connect(&format!("ws://{}/session", host.addr())).expect("the upgrade itself succeeds");
    assert!(matches!(socket.recv(), Err(WireError::Closed)), "the host closes the unnamed connection");
}

/// Bytes that are not the envelope get one refusal (id 0) and a close, never a silent drop.
#[test]
fn a_bad_frame_is_refused_and_closes() {
    let relay = MockRelay::new(base());
    let host = RelayHost::bind(relay.clone(), "127.0.0.1:0").expect("a loopback listener");
    let mut socket = TcpWebSocket::connect(&host.url("mallory")).expect("the host upgrades the connection");
    socket.send(b"this is not the envelope").expect("the bytes leave the client");
    let answer: ServerMsg = photocraft_collab_adapter::wire::decode(&socket.recv().expect("a refusal answers")).expect("the refusal decodes");
    assert_eq!(answer.id(), 0, "a frame the host cannot parse has no request to answer");
    assert!(matches!(answer.refusal().map(|refusal| refusal.code), Some(photocraft_collab_adapter::RefusalCode::BadRequest)));
    assert!(matches!(socket.recv(), Err(WireError::Closed)), "an unparseable peer is closed");
}

/// The browser profile's frame loop over real sockets: two profiles, one room, convergence,
/// per-pixel merge in one tile and an undo that stays the author's.
#[test]
fn two_browser_profiles_converge_over_a_real_socket() {
    let relay = MockRelay::new(base());
    let host = RelayHost::bind(relay.clone(), "127.0.0.1:0").expect("a loopback listener");
    let starting = relay.document().expect("the relay holds a document");

    let (mut alice, alice_link) = browser(&host, "alice", &starting, Actor(1), Role::Owner);
    let (mut bob, bob_link) = browser(&host, "bob", &starting, Actor(2), Role::Editor);
    wait_for_connections(&host, 2);
    drive(&mut alice, &alice_link, BrowserSession::is_idle).expect("alice joins over the frame loop");
    drive(&mut bob, &bob_link, BrowserSession::is_idle).expect("bob joins over the frame loop");
    let layer = alice.doc.layers[0].id;

    // Mechanism B: the author's document does not move until the relay's answer arrives.
    alice.submit("paint.stroke", stroke(&alice.doc, layer, 10, 10, RED)).expect("alice queues a stroke");
    assert_eq!(pixel(&alice.doc, layer, 10, 10), [0, 0, 0, 0], "the author is not painted ahead");
    drive(&mut alice, &alice_link, BrowserSession::is_idle).expect("alice's stroke lands");
    assert_eq!(relay.head(), 1);
    assert!(same(&alice.doc, &relay.document().expect("a document")));

    bob.sync().expect("bob asks for the tail");
    drive(&mut bob, &bob_link, BrowserSession::is_idle).expect("bob reads alice's stroke");
    assert!(same(&alice.doc, &bob.doc));
    assert_eq!(pixel(&bob.doc, layer, 10, 10), [255, 0, 0, 255]);

    bob.submit("paint.stroke", stroke(&bob.doc, layer, 20, 20, GREEN)).expect("bob queues a stroke");
    drive(&mut bob, &bob_link, BrowserSession::is_idle).expect("bob's stroke lands");
    alice.sync().expect("alice asks for the tail");
    drive(&mut alice, &alice_link, BrowserSession::is_idle).expect("alice reads bob's stroke");
    assert!(same(&alice.doc, &bob.doc), "a second stroke in one tile converges");
    assert_eq!(pixel(&bob.doc, layer, 10, 10), [255, 0, 0, 255], "bob's stroke did not erase alice's");

    bob.undo().expect("bob undoes");
    drive(&mut bob, &bob_link, BrowserSession::is_idle).expect("the inverse lands");
    alice.sync().expect("alice asks for the tail");
    drive(&mut alice, &alice_link, BrowserSession::is_idle).expect("alice reads the inverse");
    assert!(same(&alice.doc, &bob.doc));
    assert_eq!(pixel(&alice.doc, layer, 20, 20), [0, 0, 0, 0], "bob's stroke is undone");
    assert_eq!(pixel(&alice.doc, layer, 10, 10), [255, 0, 0, 255], "alice's stroke survived");
    assert!(alice.can_undo(), "the owner's history is untouched");
}

/// The host hands the envelope through unchanged: a request answers with its own id, so a client
/// cannot confuse an answer from another connection.
#[test]
fn the_host_answers_with_the_request_id() {
    let relay = MockRelay::new(base());
    let host = RelayHost::bind(relay.clone(), "127.0.0.1:0").expect("a loopback listener");
    let mut socket = TcpWebSocket::connect(&host.url("alice")).expect("the host upgrades the connection");
    let request = ClientMsg::Join { id: 41, role: Role::Owner, since: Some(0) };
    socket.send(&photocraft_collab_adapter::wire::encode(&request).expect("the request encodes")).expect("the frame leaves");
    let answer: ServerMsg = photocraft_collab_adapter::wire::decode(&socket.recv().expect("an answer arrives")).expect("the answer decodes");
    assert_eq!(answer.id(), 41, "the answer carries the request's id");
    assert!(matches!(answer, ServerMsg::Joined { .. }));
}
