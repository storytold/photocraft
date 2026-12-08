//! Conformance for the frame-loop client: the same session over the browser's callback plane.
//!
//! There are no threads here. Each step moves the frames the client's frame loop would hand to
//! `WebSocket::send` into a poll-driven [`RelayService`](photocraft_collab_adapter::RelayService)
//! and pushes the answer back through `on_message`, exactly as the `web-sys` callbacks would. The
//! bytes, the correlation ids and the relay are the ones the native client uses.

use photocraft_collab_adapter::{
    Actor, BrowserClient, BrowserEvent, BrowserSession, BrowserSocket, MockRelay, ParticipantsPanel, Presence, Refusal, RefusalCode, RelayService, Request,
    Role, ServerMsg, WireEdit, apply, diff, wire,
};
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

/// One browser peer: its frame-loop session and the relay service answering its frames.
struct Peer {
    session: BrowserSession,
    service: RelayService,
}

fn peer(relay: &MockRelay, starting: &Document, name: &str, actor: Actor, role: Role) -> Peer {
    let mut socket = BrowserSocket::new();
    socket.on_open();
    let service = RelayService::new(relay.clone(), name);
    // Both browsers opened the same file: the layer ids the relay holds are the ones the
    // replica's deltas name.
    let session = BrowserSession::join_from(starting.clone(), name, actor, role, 200, socket, 0).expect("the join frame queues on an open socket");
    Peer { session, service }
}

/// Run the frame loop: hand outgoing frames to the relay, deliver answers, apply one step at a
/// time, until no request is in flight and nothing is queued.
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

fn synced(events: &[BrowserEvent]) -> bool {
    events.iter().any(|event| matches!(event, BrowserEvent::Synced { .. }))
}

/// Two browser peers converge through the frame loop: a stroke spends one version, the other
/// side reads it, presence moves the panel, and per-actor undo is a new operation.
#[test]
fn two_browser_peers_converge_in_a_frame_loop() {
    let starting = base();
    let relay = MockRelay::new(starting.clone());
    let mut alice = peer(&relay, &starting, "alice", Actor(1), Role::Owner);
    let mut bob = peer(&relay, &starting, "bob", Actor(2), Role::Editor);

    let events = pump(&mut alice).expect("alice joins");
    assert!(events.iter().any(|event| matches!(event, BrowserEvent::Joined { version: 0, .. })));
    pump(&mut bob).expect("bob joins");
    assert_eq!(alice.session.version(), 0);

    let layer = alice.session.doc.layers[0].id;
    let first = stroke(&alice.session.doc, layer, 10, 10, RED);
    let request = alice.session.submit("paint.stroke", first.clone()).expect("the submit queues").expect("not an empty delta");
    assert_eq!(relay.head(), 0, "nothing is sequenced before the relay answers");
    assert_eq!(pixel(&alice.session.doc, layer, 10, 10), [0, 0, 0, 0], "mechanism B: the replica does not paint ahead");
    assert!(request > 0);

    let events = pump(&mut alice).expect("alice paints");
    assert!(synced(&events));
    assert_eq!(relay.head(), 1);
    assert!(same(&alice.session.doc, &relay.document().expect("a document")));

    let untouched = pixel(&bob.session.doc, layer, 100, 100);
    assert!(bob.session.sync().expect("the sync queues") > 0);
    let events = pump(&mut bob).expect("bob reads alice's stroke");
    assert!(synced(&events));
    assert!(same(&alice.session.doc, &bob.session.doc));
    assert_eq!(pixel(&bob.session.doc, layer, 10, 10), [255, 0, 0, 255]);

    bob.session.submit("paint.stroke", stroke(&bob.session.doc, layer, 100, 100, GREEN)).expect("bob paints");
    pump(&mut bob).expect("bob's stroke lands");
    alice.session.sync().expect("alice asks for the tail");
    pump(&mut alice).expect("alice reads bob's stroke");
    assert!(same(&alice.session.doc, &bob.session.doc));
    assert_eq!(pixel(&bob.session.doc, layer, 100, 100), [0, 255, 0, 255]);

    // Presence is not journalled and moves the panel, not the version.
    let head = relay.head();
    alice.session.publish_presence(Some(Presence { layer: Some(layer), cursor: Some((12.0, 34.0)) })).expect("alice publishes");
    pump(&mut alice).expect("alice's presence lands");
    bob.session.publish_presence(None).expect("bob has a row too");
    pump(&mut bob).expect("bob reads the feed");
    assert_eq!(relay.head(), head, "presence did not spend a version");
    let mut panel = ParticipantsPanel::new("bob");
    assert!(panel.merge(bob.session.presence()) > 0);
    let rows = panel.rows();
    assert_eq!(rows.iter().map(|row| row.peer.as_str()).collect::<Vec<_>>(), vec!["alice", "bob"]);
    assert_eq!(rows[0].role, Role::Owner);
    assert_eq!(rows[0].layer, Some(layer));
    assert!(rows[1].is_self);

    // Undo is a new operation and leaves the other actor's pixels alone.
    bob.session.undo().expect("bob undoes his stroke");
    pump(&mut bob).expect("bob's inverse lands");
    alice.session.sync().expect("alice asks for the tail");
    pump(&mut alice).expect("alice reads the inverse");
    assert!(same(&alice.session.doc, &bob.session.doc));
    assert_eq!(pixel(&bob.session.doc, layer, 100, 100), untouched);
    assert_eq!(pixel(&bob.session.doc, layer, 10, 10), [255, 0, 0, 255]);
    assert_eq!(bob.session.version(), relay.head());
}

/// A close before the frame loop takes the request's bytes is unambiguous: resend after reopen.
#[test]
fn a_cut_before_the_frame_was_handed_over_says_resend() {
    let starting = base();
    let relay = MockRelay::new(starting.clone());
    let mut alice = peer(&relay, &starting, "alice", Actor(1), Role::Owner);
    pump(&mut alice).expect("alice joins");
    let layer = alice.session.doc.layers[0].id;
    pump(&mut alice).expect("nothing else is pending");

    alice.session.submit("paint.stroke", stroke(&alice.session.doc, layer, 10, 10, RED)).expect("the submit queues");
    alice.session.on_close();
    let refusal = pump(&mut alice).expect_err("the cut is reported");
    assert_eq!(refusal.code, RefusalCode::Offline);
    assert!(refusal.detail.contains("before request"), "the request provably did not cross: {}", refusal.detail);
    assert_eq!(relay.head(), 0, "the frame never reached the relay");

    let mut socket = BrowserSocket::new();
    socket.on_open();
    alice.session.reopen(socket).expect("the reopened link rejoins");
    pump(&mut alice).expect("the rejoin completes");
    assert_eq!(alice.session.version(), 0);

    // The same delta can be sent again, because the relay never saw it.
    alice.session.submit("paint.stroke", stroke(&alice.session.doc, layer, 10, 10, RED)).expect("the resend queues");
    assert!(synced(&pump(&mut alice).expect("the resend lands")));
    assert_eq!(relay.head(), 1);
}

/// A close after the frame loop handed the request to the browser is ambiguous: rejoin and sync,
/// and do not restore an undo step the relay may have sequenced.
#[test]
fn a_cut_after_handing_the_frame_over_rejoins_instead_of_resending() {
    let starting = base();
    let relay = MockRelay::new(starting.clone());
    let mut alice = peer(&relay, &starting, "alice", Actor(1), Role::Owner);
    let mut bob = peer(&relay, &starting, "bob", Actor(2), Role::Editor);
    pump(&mut alice).expect("alice joins");
    pump(&mut bob).expect("bob joins");
    let layer = alice.session.doc.layers[0].id;

    alice.session.submit("paint.stroke", stroke(&alice.session.doc, layer, 10, 10, RED)).expect("alice paints");
    pump(&mut alice).expect("head 1");
    bob.session.sync().expect("bob asks");
    pump(&mut bob).expect("bob reads head 1");
    bob.session.submit("paint.stroke", stroke(&bob.session.doc, layer, 100, 100, GREEN)).expect("bob paints");
    pump(&mut bob).expect("head 2");

    // Alice hands a third request to the browser, then the socket dies before the relay sees it.
    alice.session.submit("paint.stroke", stroke(&alice.session.doc, layer, 50, 50, RED)).expect("the submit queues");
    let handover = alice.session.poll_outgoing().expect("the frame loop takes the bytes");
    assert!(!handover.is_empty());
    alice.session.on_close();
    let refusal = pump(&mut alice).expect_err("the cut is reported");
    assert_eq!(refusal.code, RefusalCode::Offline);
    assert!(refusal.detail.contains("may be sequenced"), "the request may have crossed: {}", refusal.detail);
    assert_eq!(relay.head(), 2, "this frame happened not to reach the relay");

    // The rejoin replays bob's stroke; alice's ambiguous stroke is not applied twice.
    let mut socket = BrowserSocket::new();
    socket.on_open();
    alice.session.reopen(socket).expect("the reopened link rejoins");
    let events = pump(&mut alice).expect("the rejoin replays the tail");
    assert!(events.iter().any(|event| matches!(event, BrowserEvent::Joined { replayed: 1, .. })));
    assert_eq!(alice.session.version(), 2);
    assert!(same(&alice.session.doc, &bob.session.doc));
    assert_eq!(pixel(&alice.session.doc, layer, 100, 100), [0, 255, 0, 255]);

    // Alice's ambiguous request never reached the relay, so the document has no trace of it; the
    // undo step for her first stroke survives the rejoin.
    assert_eq!(pixel(&alice.session.doc, layer, 50, 50), [0, 0, 0, 0]);
    assert!(alice.session.can_undo(), "a replayed tail must not spend this actor's undo step");
    alice.session.undo().expect("alice undoes her stroke");
    pump(&mut alice).expect("the inverse lands");
    assert_eq!(relay.head(), 3);
    assert_eq!(pixel(&alice.session.doc, layer, 10, 10), [0, 0, 0, 0]);
    assert_eq!(pixel(&alice.session.doc, layer, 100, 100), [0, 255, 0, 255]);
}

/// A refusal the relay provably never saw returns the undo step to its stack.
#[test]
fn a_refused_undo_returns_its_step() {
    let starting = base();
    let relay = MockRelay::new(starting.clone());
    let mut alice = peer(&relay, &starting, "alice", Actor(1), Role::Owner);
    pump(&mut alice).expect("alice joins");
    let layer = alice.session.doc.layers[0].id;
    alice.session.submit("paint.stroke", stroke(&alice.session.doc, layer, 10, 10, RED)).expect("alice paints");
    pump(&mut alice).expect("head 1");
    assert!(alice.session.can_undo());

    alice.session.undo().expect("the undo queues");
    alice.session.on_close();
    let refusal = pump(&mut alice).expect_err("the cut is reported");
    assert_eq!(refusal.code, RefusalCode::Offline);
    assert!(!refusal.detail.contains("may be sequenced"));
    assert!(alice.session.can_undo(), "a request that never left returns its step");
    assert!(!alice.session.can_redo());
}

/// A structural delta still needs the shared document codec; the browser wire refuses it before
/// it spends a sequence number.
#[test]
fn a_structural_submit_is_refused_before_it_leaves() {
    let starting = base();
    let relay = MockRelay::new(starting.clone());
    let mut alice = peer(&relay, &starting, "alice", Actor(1), Role::Owner);
    pump(&mut alice).expect("alice joins");
    let mut issuer = photocraft_collab_adapter::LayerIdIssuer::for_replica(1);
    let mut fresh = Layer::raster("Fresh", alice.session.doc.pixel_format());
    fresh.id = issuer.allocate().expect("the slice has room");
    let mut after = alice.session.doc.clone();
    after.insert_above(None, fresh);
    let change = diff(&alice.session.doc, &after).expect("the creation reads");
    let refusal = alice.session.submit("layer.add", change).expect_err("the structural delta is refused");
    assert_eq!(refusal.code, RefusalCode::Unsupported);
    assert!(alice.session.is_idle());
    assert_eq!(alice.session.pending_outgoing(), 0, "no frame was queued");
    assert_eq!(relay.head(), 0);
}

/// A viewer is refused locally, before the request is encoded.
#[test]
fn a_viewer_cannot_submit_or_undo() {
    let starting = base();
    let relay = MockRelay::new(starting.clone());
    let mut viewer = peer(&relay, &starting, "viewer", Actor(7), Role::Viewer);
    pump(&mut viewer).expect("the viewer joins");
    let layer = viewer.session.doc.layers[0].id;
    let refusal = viewer.session.submit("paint.stroke", stroke(&viewer.session.doc, layer, 10, 10, RED)).expect_err("a viewer does not paint");
    assert_eq!(refusal.code, RefusalCode::ReadOnly);
    let refusal = viewer.session.undo().expect_err("a viewer does not undo");
    assert_eq!(refusal.code, RefusalCode::ReadOnly);
    assert_eq!(viewer.session.pending_outgoing(), 0);
}

/// An answer that does not belong to the request in flight is a protocol error, not a silent
/// merge; the request is no longer pending afterwards.
#[test]
fn a_wrong_answer_id_is_refused() {
    let relay = MockRelay::new(base());
    let mut service = RelayService::new(relay, "alice");
    let mut socket = BrowserSocket::new();
    socket.on_open();
    let mut client = BrowserClient::new(socket);
    let id = client.send(Request::Join { role: Role::Owner, since: Some(0) }).expect("the join queues");
    let frame = client.poll_outgoing().expect("the frame loop takes the join");
    let answer = service.answer(&frame).expect("the relay answers");
    let joined: ServerMsg = wire::decode(&answer).expect("the answer decodes");
    assert_eq!(joined.id(), id);

    let wrong = wire::encode(&ServerMsg::refused(id + 1000, Refusal::new(RefusalCode::BadRequest, "not yours"))).expect("the wrong answer encodes");
    client.on_message(&wrong);
    let refusal = client.poll().expect_err("the correlation check refuses it");
    assert_eq!(refusal.code, RefusalCode::BadRequest);
    assert!(refusal.detail.contains("does not belong"));
    assert!(!client.is_busy());
}

/// A malformed frame is answered with id 0 and closes the connection.
#[test]
fn a_malformed_frame_is_answered_once_and_closes() {
    let relay = MockRelay::new(base());
    let mut service = RelayService::new(relay, "alice");
    let answer = service.answer(b"not a wire frame").expect("the relay answers before closing");
    let refused: ServerMsg = wire::decode(&answer).expect("the refusal decodes");
    assert_eq!(refused.id(), 0);
    assert_eq!(refused.refusal().map(|refusal| refusal.code), Some(RefusalCode::BadRequest));
    assert!(service.answer(b"{}").is_none());
}

/// A join the wire cannot serve — no document codec — surfaces as a resync refusal the caller
/// must answer by reopening the file.
#[test]
fn a_join_ahead_of_the_relay_is_refused() {
    let starting = base();
    let relay = MockRelay::new(starting.clone());
    let mut socket = BrowserSocket::new();
    socket.on_open();
    let mut alice = BrowserSession::join_from(starting, "alice", Actor(1), Role::Owner, 200, socket, 5).expect("the join queues");
    let mut service = RelayService::new(relay, "alice");
    while let Some(frame) = alice.poll_outgoing() {
        if let Some(answer) = service.answer(&frame) {
            alice.on_message(&answer);
        }
    }
    let refusal = alice.step().expect_err("the relay refuses the version ahead of it");
    assert_eq!(refusal.code, RefusalCode::Resync);
}

/// The wire edit round-trips through the browser's own encoder (not the native client's path).
#[test]
fn a_stroke_round_trips_through_the_browser_envelope() {
    let doc = base();
    let layer = doc.layers[0].id;
    let edit = photocraft_collab_adapter::Edit::new("paint.stroke", stroke(&doc, layer, 10, 10, RED));
    let wire_edit = WireEdit::from_edit(&edit).expect("the stroke encodes");
    let bytes = wire::encode(&photocraft_collab_adapter::ClientMsg::Submit { id: 1, base: 0, edit: wire_edit }).expect("the envelope encodes");
    let decoded: photocraft_collab_adapter::ClientMsg = wire::decode(&bytes).expect("the envelope decodes");
    let photocraft_collab_adapter::ClientMsg::Submit { edit, .. } = decoded else {
        panic!("a submit came back");
    };
    let mut replica = doc.clone();
    apply(&mut replica, &edit.into_edit().expect("the payload decodes").changes).expect("the tiles apply");
    let mut expected = doc.clone();
    paint(&mut expected, layer, 10, 10, RED);
    assert!(same(&replica, &expected));
}
