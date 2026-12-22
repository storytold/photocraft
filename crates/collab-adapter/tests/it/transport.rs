//! Conformance cases for the wire: the tile payload, the session over a socket, two clients and
//! the participants panel.

use photocraft_collab_adapter::{
    Actor, ClientMsg, DocSession, Edit, LayerIdIssuer, Loopback, MockRelay, Participant, ParticipantsPanel, Presence, PresenceEntry, RefusalCode, RelayService,
    Role, Session, Wire, WireChanges, WireEdit, WireError, WireSession, apply, diff,
};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerId};
use photocraft_geom::{Rect, Size};

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];

fn base() -> Document {
    let mut doc = Document::new("wire", Size::new(600, 600), ColorMode::Rgb, SampleType::U8);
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

/// The tile payload survives the envelope: a stroke is a zstd frame, not a document.
#[test]
fn a_stroke_round_trips_through_the_wire() {
    let doc = base();
    let layer = doc.layers[0].id;
    let edit = Edit::new("paint.stroke", stroke(&doc, layer, 10, 10, RED));
    let wire_edit = WireEdit::from_edit(&edit).expect("the stroke is encodable");
    let message = ClientMsg::Submit { id: 7, base: 0, edit: wire_edit };

    let bytes = photocraft_collab_adapter::wire::encode(&message).expect("the envelope encodes");
    let ClientMsg::Submit { id, base, edit } = photocraft_collab_adapter::wire::decode::<ClientMsg>(&bytes).expect("the envelope decodes") else {
        panic!("a submit came back");
    };
    assert_eq!((id, base), (7, 0));
    let edit = edit.into_edit().expect("the payload decodes");

    let mut replica = doc.clone();
    apply(&mut replica, &edit.changes).expect("the decoded tiles apply");
    let mut expected = doc.clone();
    paint(&mut expected, layer, 10, 10, RED);
    assert!(same(&replica, &expected));
}

/// A structural delta needs the shared document codec; this wire refuses it instead of dropping
/// the structure and letting the replicas diverge.
#[test]
fn a_structural_delta_is_refused_by_the_wire() {
    let doc = base();
    let mut issuer = LayerIdIssuer::for_replica(1);
    let mut fresh = Layer::raster("Fresh", doc.pixel_format());
    fresh.id = issuer.allocate().expect("the slice has room");
    let mut after = doc.clone();
    after.insert_above(None, fresh);
    let change = diff(&doc, &after).expect("the creation reads");
    assert!(matches!(WireChanges::from_change_set(&change), Err(WireError::Unsupported(_))));
}

/// Two replicas on two sockets, through the real envelope and the relay service, converge; a
/// reconnect replays and per-actor undo stays honest.
#[test]
fn two_browsers_converge_through_the_wire() {
    let relay = MockRelay::new(base());
    let starting_document = relay.document().expect("the relay holds a document");
    let (client_a, server_a) = Loopback::pair();
    let (client_b, server_b) = Loopback::pair();
    let thread_a = RelayService::new(relay.clone(), "alice").spawn(Box::new(server_a));
    let thread_b = RelayService::new(relay.clone(), "bob").spawn(Box::new(server_b));

    let mut alice = DocSession::join_from(starting_document.clone(), "alice", Actor(1), Role::Owner, 200, Box::new(WireSession::new(Box::new(client_a))), 0)
        .expect("alice joins over the wire");
    let mut bob = DocSession::join_from(starting_document, "bob", Actor(2), Role::Editor, 200, Box::new(WireSession::new(Box::new(client_b))), 0)
        .expect("bob joins over the wire");
    let layer = alice.doc.layers[0].id;

    alice.submit("paint.stroke", stroke(&alice.doc, layer, 10, 10, RED)).expect("alice paints");
    assert_eq!(relay.head(), 1);
    bob.sync().expect("bob reads alice's stroke");
    assert!(same(&alice.doc, &bob.doc));
    assert!(same(&relay.document().expect("a document"), &alice.doc));
    let untouched = pixel(&bob.doc, layer, 100, 100);

    bob.submit("paint.stroke", stroke(&bob.doc, layer, 100, 100, GREEN)).expect("bob paints");
    alice.sync().expect("alice reads bob's stroke");
    assert!(same(&alice.doc, &bob.doc));
    assert_eq!(pixel(&bob.doc, layer, 10, 10), [255, 0, 0, 255]);
    assert_eq!(pixel(&bob.doc, layer, 100, 100), [0, 255, 0, 255]);

    // Presence is not journalled: it moves the panel, not the version.
    alice.publish_presence(Some(Presence { layer: Some(layer), cursor: Some((12.0, 34.0)) })).expect("alice publishes presence");
    assert_eq!(relay.head(), 2, "presence did not spend a version");
    bob.publish_presence(None).expect("bob has a row too");
    bob.presence_updates().expect("bob reads the presence feed");
    let mut panel = ParticipantsPanel::new("bob");
    assert_eq!(panel.merge(bob.presence()), 2, "both peers have a row");
    let rows = panel.rows();
    assert_eq!(rows.iter().map(|row| row.peer.as_str()).collect::<Vec<_>>(), vec!["alice", "bob"]);
    assert_eq!(rows[0].role, Role::Owner);
    assert_eq!(rows[0].layer, Some(layer));
    assert_eq!(rows[0].cursor, Some((12.0, 34.0)));
    assert!(rows[1].is_self);

    // Bob's undo is a new operation and leaves alice's pixels alone.
    bob.undo().expect("bob undoes his stroke");
    alice.sync().expect("alice reads the inverse");
    assert_eq!(relay.head(), 3);
    assert!(same(&alice.doc, &bob.doc));
    assert_eq!(pixel(&bob.doc, layer, 100, 100), untouched);
    assert_eq!(pixel(&bob.doc, layer, 10, 10), [255, 0, 0, 255]);

    drop(alice);
    drop(bob);
    thread_a.join().expect("alice's service stops");
    thread_b.join().expect("bob's service stops");
}

/// A join without a version would need the relay's document, which this wire does not carry.
#[test]
fn a_join_from_the_document_is_refused() {
    let relay = MockRelay::new(base());
    let (client, server) = Loopback::pair();
    let thread = RelayService::new(relay, "fresh").spawn(Box::new(server));
    let mut session = WireSession::new(Box::new(client));
    let refused = session.join(Role::Editor, None).expect_err("no document codec yet");
    assert_eq!(refused.code, RefusalCode::Unsupported);
    drop(session);
    thread.join().expect("the service stops");
}

/// The panel keeps one row per peer, refuses a stale clock and marks the local row.
#[test]
fn the_panel_is_latest_wins_per_peer() {
    let mut panel = ParticipantsPanel::new("alice");
    let bob = PresenceEntry { peer: "bob".to_owned(), role: Role::Editor, at: Some(Presence { layer: Some(LayerId(4)), cursor: None }), clock: 1 };
    let alice = PresenceEntry { peer: "alice".to_owned(), role: Role::Owner, at: None, clock: 2 };
    assert_eq!(panel.merge([bob.clone(), alice]), 2);

    let rows: Vec<Participant> = panel.rows();
    assert_eq!(rows[0].peer, "alice");
    assert!(rows[0].is_self);
    assert!(rows[0].is_idle());
    assert_eq!(rows[1].layer, Some(LayerId(4)));

    // The same entry (a duplicated frame) is not a change; a newer one replaces it.
    assert_eq!(panel.merge([bob.clone()]), 0);
    let newer = PresenceEntry { clock: 3, at: Some(Presence { layer: None, cursor: Some((1.0, 2.0)) }), ..bob };
    assert_eq!(panel.merge([newer]), 1);
    assert_eq!(panel.self_row().expect("alice has a row").role, Role::Owner);
    assert!(panel.remove("bob"));
    assert!(!panel.remove("bob"));
}

/// The wasm data plane queues outgoing frames and refuses to pretend a closed socket sent one.
#[test]
fn the_browser_socket_is_a_queue_not_a_pretence() {
    let mut socket = photocraft_collab_adapter::ws::browser::BrowserSocket::new();
    assert_eq!(socket.send(b"frame"), Err(WireError::Closed));
    socket.on_open();
    socket.send(b"frame").expect("an open socket queues");
    assert_eq!(socket.poll_outgoing(), Some(b"frame".to_vec()));
    assert_eq!(socket.poll_outgoing(), None);
    socket.on_message(b"answer");
    assert_eq!(socket.recv(), Ok(b"answer".to_vec()));
    socket.on_close();
    assert_eq!(socket.recv(), Err(WireError::Closed));
    assert!(socket.poll_outgoing().is_none());
}
