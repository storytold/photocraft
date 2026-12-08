//! The commit callback writes the relay's authoritative document as `.pcraft` and reads it back.
//!
//! The adapter (L2) cannot depend on `photocraft-format` (L3), so the encoder lives here, where
//! the format crate already is. This is the wiring the sync server uses: the relay hands the
//! document it sequenced to a [`CommitSink`], the sink serialises it, and every pixel of both
//! actors is in the file.

use std::sync::{Arc, Mutex};

use photocraft_collab_adapter::{Actor, CommitReceipt, CommitSink, DocSession, MockRelay, Role, Session, diff};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_geom::{Rect, Size};

/// Serialise the document the relay committed, keeping the bytes for the round-trip check.
struct PcraftSink {
    saved: Arc<Mutex<Option<Vec<u8>>>>,
}

impl CommitSink for PcraftSink {
    fn commit(&mut self, doc: &Document, version: u64) -> Result<CommitReceipt, String> {
        let bytes = photocraft_format::save_to_bytes(doc, &photocraft_format::SaveOptions::default()).map_err(|error| error.to_string())?;
        let size = bytes.len() as u64;
        *self.saved.lock().map_err(|_| "the test sink was poisoned".to_owned())? = Some(bytes);
        Ok(CommitReceipt { version, bytes: size })
    }
}

fn base() -> Document {
    let mut doc = Document::new("commit", Size::new(600, 600), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::raster("Paint", doc.pixel_format()));
    doc
}

fn paint(doc: &mut Document, x: i32, y: i32, rgba: [f32; 4]) {
    let layer = doc.layers[0].id;
    let surface = doc.layer_mut(layer).expect("a layer").surface_mut().expect("a raster surface");
    let px = photocraft_raster::from_rgba(&surface.format(), rgba);
    surface.fill_rect(Rect::from_xywh(x, y, 8, 8), &px);
}

#[test]
fn the_commit_callback_saves_the_relay_document_as_pcraft() {
    let saved = Arc::new(Mutex::new(None));
    let relay = MockRelay::with_commit(base(), Box::new(PcraftSink { saved: Arc::clone(&saved) }));
    let mut alice = DocSession::attach("alice", Actor(1), Role::Owner, 200, Box::new(relay.connect("alice"))).expect("alice joins");
    let mut bob = DocSession::attach("bob", Actor(2), Role::Editor, 200, Box::new(relay.connect("bob"))).expect("bob joins");
    let layer = alice.doc.layers[0].id;

    let mut after = alice.doc.clone();
    paint(&mut after, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    let red = diff(&alice.doc, &after).expect("the dab reads");
    alice.submit("paint.stroke", red).expect("alice paints");
    bob.sync().expect("bob sees red");

    let mut after = bob.doc.clone();
    paint(&mut after, 100, 100, [0.0, 1.0, 0.0, 1.0]);
    let green = diff(&bob.doc, &after).expect("the dab reads");
    bob.submit("paint.stroke", green).expect("bob paints");
    alice.sync().expect("alice sees green");

    let mut owner = relay.connect("alice");
    owner.join(Role::Owner, None).expect("the owner joins");
    let receipt = owner.commit().expect("the callback serialises the relay document");
    assert_eq!(receipt.version, 2);
    let bytes = saved.lock().expect("the sink").take().expect("the sink wrote the file");
    assert_eq!(receipt.bytes, bytes.len() as u64);
    assert!(photocraft_format::is_pcraft(&bytes));

    // The file holds both actors' pixels: it was written from the relay's document, not from a
    // replica that had missed an operation.
    let opened =
        photocraft_format::load_from_bytes_with(&bytes, &photocraft_format::LoadOptions { preserve_ids: true, ..Default::default() }).expect("the file opens");
    assert!(diff(&alice.doc, &opened).expect("the file is readable").is_empty(), ".pcraft round-trips the authoritative document");
    assert_eq!(opened.layers.len(), 1);
    assert_eq!(opened.layers[0].id, layer);
}

/// The server-side snapshot writes the relay's authoritative document as `.pcraft`, and the bytes
/// the relay names as its compaction point reopen as that same document.
struct PcraftSnapshot {
    saved: Arc<Mutex<Option<Vec<u8>>>>,
}

impl photocraft_collab_adapter::SnapshotSink for PcraftSnapshot {
    fn snapshot(&mut self, doc: &Document, _version: u64) -> Result<Vec<u8>, String> {
        let bytes = photocraft_format::save_to_bytes(doc, &photocraft_format::SaveOptions::default()).map_err(|error| error.to_string())?;
        *self.saved.lock().map_err(|_| "the test sink was poisoned".to_owned())? = Some(bytes.clone());
        Ok(bytes)
    }
}

fn pixel(doc: &Document, layer: photocraft_doc::LayerId, x: i32, y: i32) -> [u8; 4] {
    let surface = doc.layer(layer).and_then(|l| l.surface()).expect("a raster surface");
    surface.rgba(x, y).map(|channel| (channel * 255.0).round() as u8)
}

#[test]
fn the_server_snapshot_round_trips_the_relay_document_as_pcraft_and_compacts() {
    let saved = Arc::new(Mutex::new(None));
    let relay = MockRelay::with_snapshot(base(), Box::new(PcraftSnapshot { saved: Arc::clone(&saved) }));
    let mut alice = DocSession::attach("alice", Actor(1), Role::Owner, 200, Box::new(relay.connect("alice"))).expect("alice joins");
    let mut bob = DocSession::attach("bob", Actor(2), Role::Editor, 200, Box::new(relay.connect("bob"))).expect("bob joins");
    let layer = alice.doc.layers[0].id;

    bob.submit("paint.stroke", {
        let mut after = bob.doc.clone();
        paint(&mut after, 100, 100, [0.0, 1.0, 0.0, 1.0]);
        diff(&bob.doc, &after).expect("the dab reads")
    })
    .expect("bob paints green");
    alice.sync().expect("alice sees green");
    let mut after = alice.doc.clone();
    paint(&mut after, 10, 10, [1.0, 0.0, 0.0, 1.0]);
    alice.submit("paint.stroke", diff(&alice.doc, &after).expect("the dab reads")).expect("alice paints red");
    assert_eq!(bob.version(), 1, "bob has not seen alice's red");

    let snapshot = relay.snapshot().expect("the server snapshots the document");
    assert_eq!(snapshot.version, 2);
    assert_eq!(relay.head(), 2, "a snapshot is not an operation");
    assert_eq!(relay.journal_len(), 0, "the journal behind the snapshot is dropped");
    assert_eq!(relay.snapshot_version(), Some(2));

    let bytes = saved.lock().expect("the sink").take().expect("the sink stored the image");
    assert!(photocraft_format::is_pcraft(&bytes));
    let reopened = photocraft_format::load_from_bytes_with(&bytes, &photocraft_format::LoadOptions { preserve_ids: true, ..Default::default() })
        .expect("the snapshot opens as a .pcraft document");
    assert!(diff(&reopened, &relay.document().expect("a document")).expect("both documents read").is_empty());
    assert_eq!(pixel(&reopened, layer, 10, 10), [255, 0, 0, 255], "alice's red is in the snapshot");
    assert_eq!(pixel(&reopened, layer, 100, 100), [0, 255, 0, 255], "bob's green is in the snapshot");

    // Bob is behind the compaction point: the document, not a dropped tail, brings him current.
    bob.reconnect(Box::new(relay.connect("bob"))).expect("bob resyncs from the document");
    assert_eq!(bob.version(), 2);
    assert_eq!(pixel(&bob.doc, layer, 10, 10), [255, 0, 0, 255]);
    assert!(bob.can_undo(), "the resync kept bob's history");
    assert!(diff(&bob.doc, &reopened).expect("both documents read").is_empty());
}
