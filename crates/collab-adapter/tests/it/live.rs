//! Conformance cases for the live-session seam: relay ordering, roles, reconnect, undo after a
//! reconnect and the commit callback.

use std::sync::{Arc, Mutex};

use photocraft_collab_adapter::{
    Actor, ChangeSet, CommitReceipt, CommitSink, DocSession, Edit, MockRelay, PropertyDelta, RefusalCode, Role, Session, StructuralDelta, diff, is_server_id,
};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerId};
use photocraft_geom::{Rect, Size, TileCoord};

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

fn base() -> Document {
    let mut doc = Document::new("live", Size::new(600, 600), ColorMode::Rgb, SampleType::U8);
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

/// The delta of one dab, as the engine hook would produce it.
fn stroke(doc: &Document, layer: LayerId, x: i32, y: i32, rgba: [f32; 4]) -> ChangeSet {
    let mut after = doc.clone();
    paint(&mut after, layer, x, y, rgba);
    diff(doc, &after).expect("the dab reads")
}

fn pixel(doc: &Document, layer: LayerId, x: i32, y: i32) -> [u8; 4] {
    let surface = doc.layer(layer).and_then(|l| l.surface()).expect("a raster surface");
    let bytes = surface.tile(TileCoord::new(0, 0)).expect("the tile exists").bytes().to_vec();
    let at = (y as usize * 256 + x as usize) * 4;
    [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]
}

fn same(a: &Document, b: &Document) -> bool {
    diff(a, b).expect("the documents are readable").is_empty()
}

fn attach(relay: &MockRelay, peer: &str, actor: u64, role: Role) -> DocSession {
    DocSession::attach(peer, Actor(actor), role, 200, Box::new(relay.connect(peer))).expect("the relay accepts the join")
}

/// A replica applies only what the relay sequenced, and the relay's document is the same bytes.
#[test]
fn a_second_replica_applies_what_the_relay_sequenced() {
    let relay = MockRelay::new(base());
    let mut alice = attach(&relay, "alice", 1, Role::Owner);
    let mut bob = attach(&relay, "bob", 2, Role::Editor);
    let layer = alice.doc.layers[0].id;

    let set = stroke(&alice.doc, layer, 10, 10, RED);
    alice.submit("paint.stroke", set).expect("the owner paints");

    assert_eq!(relay.head(), 1, "the relay sequenced the dab");
    assert_eq!(bob.version(), 0, "nothing reached bob before he synced");
    assert_eq!(bob.sync().expect("bob syncs"), 1);
    assert_eq!(bob.version(), 1);
    assert!(same(&alice.doc, &bob.doc), "the replica and the relay hold the same bytes");
    assert!(same(&relay.document().expect("a document"), &bob.doc));
    assert_eq!(pixel(&bob.doc, layer, 10, 10), [255, 0, 0, 255]);
    assert!(alice.can_undo(), "the author's step is undoable");
}

/// A viewer is refused by the adapter and again by the relay.
#[test]
fn a_viewer_is_refused_before_the_edit_leaves_the_process_and_by_the_relay() {
    let relay = MockRelay::new(base());
    let mut viewer = attach(&relay, "viewer", 3, Role::Viewer);
    let layer = viewer.doc.layers[0].id;
    let set = stroke(&viewer.doc, layer, 10, 10, RED);

    let refused = viewer.submit("paint.stroke", set.clone()).expect_err("a viewer does not write");
    assert_eq!(refused.code, RefusalCode::ReadOnly);
    assert_eq!(relay.head(), 0, "nothing was sequenced");

    // The adapter is not the only gate: the relay holds the role too.
    let mut raw = relay.connect("raw");
    raw.join(Role::Viewer, None).expect("the viewer joins");
    let refused = raw.submit(Edit::edit("paint.stroke", set), 0).expect_err("the relay refuses a viewer");
    assert_eq!(refused.code, RefusalCode::ReadOnly);
    assert_eq!(relay.head(), 0);
}

/// A reconnect replays only the operations the replica missed.
#[test]
fn a_reconnect_replays_what_the_peer_missed() {
    let relay = MockRelay::new(base());
    let mut alice = attach(&relay, "alice", 1, Role::Editor);
    let mut bob = attach(&relay, "bob", 2, Role::Editor);
    let layer = alice.doc.layers[0].id;

    alice.submit("paint.stroke", stroke(&alice.doc, layer, 10, 10, RED)).expect("alice paints");
    bob.sync().expect("bob sees the first dab");

    alice.submit("paint.stroke", stroke(&alice.doc, layer, 100, 100, GREEN)).expect("alice paints again");
    // Bob stops receiving; his transport is replaced as if the socket had been reopened.
    let missed = relay.head() - bob.version();
    let replica = bob.replica();
    bob.reconnect(Box::new(relay.connect("bob"))).expect("bob rejoins from his version");

    assert_eq!(missed, 1);
    assert_eq!(bob.version(), relay.head(), "the replay brought bob current");
    assert!(same(&alice.doc, &bob.doc));
    assert_eq!(bob.replica(), replica, "bob keeps his replica number across the reconnect");
}

/// The point of per-actor undo: after a reconnect, undoing bob's dab leaves alice's pixels alone.
#[test]
fn undo_after_a_reconnect_touches_only_the_actors_pixels() {
    let relay = MockRelay::new(base());
    let mut alice = attach(&relay, "alice", 1, Role::Owner);
    let mut bob = attach(&relay, "bob", 2, Role::Editor);
    let layer = alice.doc.layers[0].id;
    let untouched = pixel(&alice.doc, layer, 500, 500);

    alice.submit("paint.stroke", stroke(&alice.doc, layer, 10, 10, RED)).expect("alice paints red");
    bob.sync().expect("bob sees red");
    bob.submit("paint.stroke", stroke(&bob.doc, layer, 100, 100, GREEN)).expect("bob paints green");
    alice.sync().expect("alice sees green");

    // Alice paints again while bob is away, then bob rejoins and sees it.
    alice.submit("paint.stroke", stroke(&alice.doc, layer, 200, 200, BLUE)).expect("alice paints blue");
    let behind = relay.head() - bob.version();
    bob.reconnect(Box::new(relay.connect("bob"))).expect("bob rejoins");
    assert!(behind > 0);
    assert!(same(&alice.doc, &bob.doc), "bob replayed alice's dab");

    bob.undo().expect("bob undoes his own dab");
    assert_eq!(relay.head(), 4, "the inverse is a new operation");
    assert!(same(&bob.doc, &relay.document().expect("a document")));
    assert_eq!(pixel(&bob.doc, layer, 100, 100), untouched, "bob's dab is gone");
    assert_eq!(pixel(&bob.doc, layer, 10, 10), [255, 0, 0, 255], "alice's red is untouched");
    assert_eq!(pixel(&bob.doc, layer, 200, 200), [0, 0, 255, 255], "alice's blue is untouched");
    assert!(!bob.can_undo(), "bob had one step and undid it");
    assert!(bob.can_redo());

    alice.sync().expect("alice converges");
    assert_eq!(pixel(&alice.doc, layer, 100, 100), untouched);
    assert_eq!(pixel(&alice.doc, layer, 10, 10), [255, 0, 0, 255]);
    assert_eq!(pixel(&alice.doc, layer, 500, 500), untouched);
    assert!(alice.can_undo(), "alice still has her own steps");
}

/// Redo replays the step the author undid, not the inverse of the inverse.
#[test]
fn redo_after_a_reconnect_restores_the_step() {
    let relay = MockRelay::new(base());
    let mut bob = attach(&relay, "bob", 2, Role::Editor);
    let layer = bob.doc.layers[0].id;
    let untouched = pixel(&bob.doc, layer, 500, 500);

    bob.submit("paint.stroke", stroke(&bob.doc, layer, 100, 100, GREEN)).expect("bob paints");
    bob.reconnect(Box::new(relay.connect("bob"))).expect("bob rejoins with nothing missed");
    bob.undo().expect("bob undoes");
    assert_eq!(pixel(&bob.doc, layer, 100, 100), untouched);

    bob.redo().expect("bob redoes");
    assert_eq!(relay.head(), 3, "redo is a third operation");
    assert_eq!(pixel(&bob.doc, layer, 100, 100), [0, 255, 0, 255]);
    assert!(bob.can_undo());
    assert!(!bob.can_redo());
    assert!(same(&bob.doc, &relay.document().expect("a document")));
}

/// A structural edit built on a version behind another change is refused before it is sequenced;
/// the author syncs and rebuilds it.
#[test]
fn a_stale_layer_field_is_refused_and_nothing_is_sequenced() {
    let relay = MockRelay::new(base());
    let mut alice = attach(&relay, "alice", 1, Role::Editor);
    let mut bob = attach(&relay, "bob", 2, Role::Editor);
    let layer = alice.doc.layers[0].id;

    let rename = |before: &str, after: &str| ChangeSet {
        properties: vec![PropertyDelta::Name { layer, before: before.to_owned(), after: after.to_owned() }],
        ..Default::default()
    };
    alice.submit("layer.rename", rename("Paint", "Alice's")).expect("alice renames");
    assert_eq!(relay.head(), 1);

    // Bob's replica still says "Paint": the delta he built is stale, and a field is not a patch.
    let refused = bob.submit("layer.rename", rename("Paint", "Bob's")).expect_err("a stale field is refused");
    assert_eq!(refused.code, RefusalCode::Stale);
    assert_eq!(relay.head(), 1, "the stale edit spent no sequence number");

    bob.sync().expect("bob catches up");
    bob.submit("layer.rename", rename("Alice's", "Bob's")).expect("the rebuilt delta applies");
    assert_eq!(relay.head(), 2);
    alice.sync().expect("alice sees the rename");
    assert_eq!(alice.doc.layer(layer).expect("a layer").name, "Bob's");
}

/// A tile patch merges per pixel, so a stroke built on an older version still lands and neither
/// stroke loses pixels.
#[test]
fn a_stale_stroke_merges_instead_of_being_refused() {
    let relay = MockRelay::new(base());
    let mut alice = attach(&relay, "alice", 1, Role::Editor);
    let mut bob = attach(&relay, "bob", 2, Role::Editor);
    let layer = alice.doc.layers[0].id;

    alice.submit("paint.stroke", stroke(&alice.doc, layer, 10, 10, RED)).expect("alice paints");
    // Bob has not synced: his patch is built on version 0, and it still merges.
    let set = stroke(&bob.doc, layer, 100, 100, GREEN);
    bob.submit("paint.stroke", set).expect("a patch is not stale");
    assert_eq!(relay.head(), 2);

    alice.sync().expect("alice sees bob's dab");
    bob.sync().expect("bob sees alice's dab");
    assert_eq!(pixel(&alice.doc, layer, 10, 10), [255, 0, 0, 255]);
    assert_eq!(pixel(&alice.doc, layer, 100, 100), [0, 255, 0, 255]);
    assert!(same(&alice.doc, &bob.doc));
}

/// Two replicas mint layer ids from disjoint slices, and a created layer replays idempotently.
#[test]
fn a_created_layer_takes_its_id_from_the_replicas_slice() {
    let relay = MockRelay::new(base());
    let mut alice = attach(&relay, "alice", 1, Role::Editor);
    let mut bob = attach(&relay, "bob", 2, Role::Editor);

    let alice_id = alice.next_layer_id().expect("alice's slice has ids");
    let bob_id = bob.next_layer_id().expect("bob's slice has ids");
    assert!(is_server_id(alice_id) && is_server_id(bob_id));
    assert_ne!(alice_id, bob_id, "two replicas cannot mint the same id");

    let mut layer = Layer::raster("Live", alice.doc.pixel_format());
    layer.id = alice_id;
    let above = alice.doc.layers.last().expect("a layer").id;
    let set = ChangeSet {
        structure: vec![StructuralDelta::Create { layer: Box::new(layer), parent: None, above: Some(above) }],
        ..Default::default()
    };
    alice.submit("layer.create", set).expect("the relay creates the layer");
    bob.sync().expect("bob applies the creation");

    assert_eq!(bob.doc.layer(alice_id).expect("the new layer").name, "Live");
    assert!(same(&alice.doc, &bob.doc));
    let next = alice.next_layer_id().expect("the slice is not spent");
    assert_ne!(next, alice_id, "a replayed id is not handed out twice");
}

/// A sink the commit test inspects after the relay called it.
struct RecordingSink {
    seen: Arc<Mutex<Vec<(u64, usize, u64)>>>,
}

impl CommitSink for RecordingSink {
    fn commit(&mut self, doc: &Document, version: u64) -> Result<CommitReceipt, String> {
        let bytes = 42 + doc.layers.len() as u64;
        self.seen.lock().map_err(|_| "poisoned".to_owned())?.push((version, doc.layers.len(), bytes));
        Ok(CommitReceipt { version, bytes })
    }
}

/// The commit callback receives the relay's document — both actors' pixels — and only the owner
/// may ask for it.
#[test]
fn a_commit_hands_the_authoritative_document_to_the_sink() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let relay = MockRelay::with_commit(base(), Box::new(RecordingSink { seen: Arc::clone(&seen) }));
    let mut alice = attach(&relay, "alice", 1, Role::Owner);
    let mut bob = attach(&relay, "bob", 2, Role::Editor);
    let layer = alice.doc.layers[0].id;

    alice.submit("paint.stroke", stroke(&alice.doc, layer, 10, 10, RED)).expect("alice paints");
    bob.sync().expect("bob sees red");
    bob.submit("paint.stroke", stroke(&bob.doc, layer, 100, 100, GREEN)).expect("bob paints");
    alice.sync().expect("alice sees green");

    let mut owner = relay.connect("alice");
    owner.join(Role::Owner, None).expect("the owner joins");
    let receipt = owner.commit().expect("the owner commits");
    assert_eq!(receipt.version, 2);
    assert_eq!(receipt.bytes, 44, "the sink saw two layers and reported its size");
    assert_eq!(relay.last_commit(), Some(receipt));
    assert_eq!(relay.head(), 2, "a commit is not an operation");
    assert_eq!(relay.journal_len(), 2, "a commit does not change the journal");
    assert_eq!(seen.lock().expect("the sink").as_slice(), [(2u64, 2usize, 44u64)]);

    let mut viewer = relay.connect("carol");
    viewer.join(Role::Viewer, None).expect("the viewer joins");
    assert_eq!(viewer.commit().expect_err("a viewer does not commit").code, RefusalCode::NotOwner);
    assert_eq!(seen.lock().expect("the sink").len(), 1, "the sink was not called for the viewer");
}

/// A journal that cannot serve the replica's point makes it resync from the document, and the
/// actor's undo stack still works afterwards.
#[test]
fn a_compacted_journal_makes_the_replica_resync_without_losing_its_undo() {
    let relay = MockRelay::new(base());
    let mut alice = attach(&relay, "alice", 1, Role::Editor);
    let mut bob = attach(&relay, "bob", 2, Role::Editor);
    let layer = alice.doc.layers[0].id;

    bob.submit("paint.stroke", stroke(&bob.doc, layer, 100, 100, GREEN)).expect("bob paints");
    alice.sync().expect("alice sees green");
    alice.submit("paint.stroke", stroke(&alice.doc, layer, 10, 10, RED)).expect("alice paints");
    assert_eq!(bob.version(), 1);

    // The relay drops everything through version 2; bob, at version 1, cannot be served its tail.
    relay.compact(2);
    bob.reconnect(Box::new(relay.connect("bob"))).expect("bob resyncs from the document");
    assert_eq!(bob.version(), 2, "the document brought bob current");
    assert_eq!(pixel(&bob.doc, layer, 10, 10), [255, 0, 0, 255]);
    assert!(bob.can_undo(), "the resync kept the actor's history");

    bob.undo().expect("bob undoes his step after the resync");
    assert_eq!(pixel(&bob.doc, layer, 100, 100), pixel(&bob.doc, layer, 500, 500));
    assert_eq!(pixel(&bob.doc, layer, 10, 10), [255, 0, 0, 255]);
}
