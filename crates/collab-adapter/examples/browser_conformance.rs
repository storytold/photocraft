//! Two browser peers in one frame loop — the conformance the web shell drives, runnable natively
//! or in a browser.
//!
//! ```sh
//! cargo run -p photocraft-collab-adapter --example browser_conformance
//! ```
//!
//! Built for `wasm32-unknown-unknown`, the module exports `main`; loading it in a page and calling
//! `exports.main()` runs the same scenario in the browser's WebAssembly runtime with no threads
//! and no event loop of its own. A failed check traps, so the page sees an exception instead of a
//! quiet success. The JS page is a test driver, not part of the app.
//!
//! What the scenario proves:
//!
//! * two replicas join through the correlated wire envelopes and the callback data plane;
//! * a stroke is one tile frame and spends one version, and the author's document does not move
//!   until the relay's delivery arrives (mechanism B);
//! * the other peer applies the delivery and the documents match the relay's;
//! * a cut after the frame loop handed the request over is reported as `Offline`, the rejoin
//!   replays the tail, and the actor keeps his undo step;
//! * undo is a new operation, and presence is never journalled.

use photocraft_collab_adapter::{Actor, BrowserEvent, BrowserSession, BrowserSocket, MockRelay, Presence, Refusal, RefusalCode, RelayService, Role, diff};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerId};
use photocraft_geom::{Rect, Size};

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];

fn base() -> Document {
    let mut doc = Document::new("browser", Size::new(600, 600), ColorMode::Rgb, SampleType::U8);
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

struct Peer {
    session: BrowserSession,
    service: RelayService,
}

fn peer(relay: &MockRelay, starting: &Document, name: &str, actor: Actor, role: Role) -> Peer {
    let mut socket = BrowserSocket::new();
    socket.on_open();
    let service = RelayService::new(relay.clone(), name);
    // Both browsers opened the same file, so the deltas name the relay's layer ids.
    let session = BrowserSession::join_from(starting.clone(), name, actor, role, 200, socket, 0).expect("the join frame queues");
    Peer { session, service }
}

/// Move every outgoing frame through the relay and apply every answer, until the peer is idle.
fn pump(peer: &mut Peer) -> Result<Vec<BrowserEvent>, Refusal> {
    let mut events = Vec::new();
    loop {
        let mut moved = false;
        while let Some(frame) = peer.session.poll_outgoing() {
            moved = true;
            match peer.service.answer(&frame) {
                Some(answer) => peer.session.on_message(&answer),
                None => peer.session.on_close(),
            }
        }
        match peer.session.step() {
            Ok(Some(event)) => {
                events.push(event);
                continue;
            }
            Ok(None) => {
                if !moved && peer.session.pending_outgoing() == 0 {
                    return Ok(events);
                }
            }
            Err(refusal) => return Err(refusal),
        }
    }
}

fn check(condition: bool, what: &str) {
    if !condition {
        panic!("browser conformance failed: {what}");
    }
}

fn main() {
    let starting = base();
    let relay = MockRelay::new(starting.clone());
    let mut alice = peer(&relay, &starting, "alice", Actor(1), Role::Owner);
    let mut bob = peer(&relay, &starting, "bob", Actor(2), Role::Editor);

    let alice_join = pump(&mut alice).expect("alice joins");
    check(alice_join.iter().any(|event| matches!(event, BrowserEvent::Joined { version: 0, .. })), "alice joined at version 0");
    pump(&mut bob).expect("bob joins");
    let layer = alice.session.doc.layers[0].id;

    // Mechanism B: nothing local until the relay answers.
    alice.session.submit("paint.stroke", stroke(&alice.session.doc, layer, 10, 10, RED)).expect("alice submits");
    check(relay.head() == 0, "no version before the answer");
    check(pixel(&alice.session.doc, layer, 10, 10) == [0, 0, 0, 0], "the author's document is not painted ahead");
    let events = pump(&mut alice).expect("alice's stroke lands");
    check(events.iter().any(|event| matches!(event, BrowserEvent::Synced { applied: 1, .. })), "alice applies her sequenced stroke");
    check(relay.head() == 1, "one version for one stroke");
    check(same(&alice.session.doc, &relay.document().expect("a document")), "alice matches the relay");

    bob.session.sync().expect("bob asks for the tail");
    pump(&mut bob).expect("bob reads alice's stroke");
    check(same(&alice.session.doc, &bob.session.doc), "both replicas converge");
    check(pixel(&bob.session.doc, layer, 10, 10) == [255, 0, 0, 255], "the red stroke crossed");

    // A second stroke in the same tile merges per pixel, then undo is a new operation.
    bob.session.submit("paint.stroke", stroke(&bob.session.doc, layer, 20, 20, GREEN)).expect("bob submits");
    pump(&mut bob).expect("bob's stroke lands");
    alice.session.sync().expect("alice asks for the tail");
    pump(&mut alice).expect("alice reads bob's stroke");
    check(same(&alice.session.doc, &bob.session.doc), "a second stroke converges");
    check(pixel(&bob.session.doc, layer, 10, 10) == [255, 0, 0, 255], "bob's stroke did not erase alice's");
    check(pixel(&bob.session.doc, layer, 20, 20) == [0, 255, 0, 255], "bob's stroke landed");

    bob.session.undo().expect("bob undoes");
    pump(&mut bob).expect("the inverse lands");
    alice.session.sync().expect("alice asks for the tail");
    pump(&mut alice).expect("alice reads the inverse");
    check(same(&alice.session.doc, &bob.session.doc), "undo converges");
    check(pixel(&bob.session.doc, layer, 20, 20) == [0, 0, 0, 0], "bob's stroke is undone");
    check(pixel(&bob.session.doc, layer, 10, 10) == [255, 0, 0, 255], "alice's stroke survives bob's undo");

    // Presence moves the panel, never the version.
    let head = relay.head();
    alice.session.publish_presence(Some(Presence { layer: Some(layer), cursor: Some((12.0, 34.0)) })).expect("alice publishes presence");
    pump(&mut alice).expect("alice's presence lands");
    check(relay.head() == head, "presence does not spend a version");

    // A cut after the frame loop handed the bytes over is ambiguous; rejoin replays the tail.
    alice.session.submit("paint.stroke", stroke(&alice.session.doc, layer, 300, 300, RED)).expect("alice queues a stroke");
    check(alice.session.poll_outgoing().is_some(), "the frame loop takes the bytes");
    alice.session.on_close();
    let refusal = pump(&mut alice).expect_err("the cut is reported");
    check(refusal.code == RefusalCode::Offline, "a cut is Offline");
    check(refusal.detail.contains("may be sequenced"), "the cut is reported as ambiguous");
    check(relay.head() == head, "the ambiguous frame happened not to reach the relay");
    let mut socket = BrowserSocket::new();
    socket.on_open();
    alice.session.reopen(socket).expect("the reopened link rejoins");
    pump(&mut alice).expect("the rejoin completes");
    check(alice.session.can_undo(), "the rejoin kept alice's undo step");
    bob.session.sync().expect("bob asks for the tail");
    pump(&mut bob).expect("bob reads the rejoin's tail");
    check(same(&alice.session.doc, &bob.session.doc), "the replicas converge after the cut");
    check(pixel(&alice.session.doc, layer, 300, 300) == [0, 0, 0, 0], "the ambiguous stroke left no trace");

    // The surviving step still undoes as a new operation.
    alice.session.undo().expect("alice undoes her stroke");
    pump(&mut alice).expect("the inverse lands");
    bob.session.sync().expect("bob asks for the tail");
    pump(&mut bob).expect("bob reads the inverse");
    check(same(&alice.session.doc, &bob.session.doc), "the undo converges");
    check(pixel(&alice.session.doc, layer, 10, 10) == [0, 0, 0, 0], "alice's stroke is undone");

    // The browser has no console worth trusting; a normal return is the pass signal.
}
