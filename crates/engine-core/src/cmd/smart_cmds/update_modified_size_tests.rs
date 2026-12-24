use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use photocraft_doc::{ColorMode, Document, Layer, LayerContent, LayerId, SampleType, SmartObject, SmartSource};
use photocraft_geom::{Rect, Size};
use serde_json::json;

use crate::Session;

const UPDATE: &str = "layer.smartObjects.updateModifiedContent";
const UPDATE_ALL: &str = "layer.smartObjects.updateAllModifiedContent";
const WATCH: &str = "layer.smartObjects.updateChanged";
const BEFORE: Rect = Rect::new(150, 120, 250, 180);

/// A synthetic PNG with known canvas and opaque pixel bounds.
fn write_png(path: &Path, size: Size, opaque: Rect, color: [f32; 4]) {
    let mut source = Document::new("source", size, ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Pixels", source.pixel_format());
    layer.surface_mut().unwrap().fill_rect(opaque, &color);
    source.layers.push(layer);
    let png = photocraft_io::export(&source, "source.png", &Default::default()).unwrap();
    std::fs::write(path, png.bytes).unwrap();
}

fn place(path: &Path, scale: u32) -> (Session, LayerId) {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    let placed = session.execute("file.placeLinked", json!({"path": path, "center": [200, 150], "scale": scale})).unwrap();
    (session, LayerId(placed["layer"].as_u64().unwrap()))
}

fn smart(session: &Session, id: LayerId) -> &SmartObject {
    let LayerContent::Smart(smart) = &session.active().unwrap().doc.layer(id).unwrap().content else { panic!("expected a linked smart object") };
    smart
}

fn reopen(session: &Session) -> (Session, LayerId) {
    let document = &session.active().unwrap().doc;
    let bundle = photocraft_format::save_to_bytes(document, &Default::default()).unwrap();
    let reopened = photocraft_format::load_from_bytes(&bundle).unwrap();
    let mut session = crate::session();
    let id = reopened.layers.last().unwrap().id;
    session.add_document(reopened, None);
    (session, id)
}

fn check_changed_size(command: &str, size: Size, expected: Rect) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.png");
    write_png(&path, Size::new(100, 60), Rect::new(0, 0, 100, 60), [1.0, 0.0, 0.0, 1.0]);
    let (mut session, id) = place(&path, 100);
    assert_eq!(smart(&session, id).cache.as_ref().unwrap().content_bounds(), BEFORE);
    if command == WATCH {
        assert_eq!(session.execute(WATCH, json!({})).unwrap()["updated"], json!([]));
    }
    let steps = session.active().unwrap().history.past_len();
    write_png(&path, size, Rect::from_size(size), [0.0, 0.0, 1.0, 1.0]);
    // The watcher must see the file change on coarse timestamp file systems too.
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000)).unwrap();
    let result = session.execute(command, if command == UPDATE { json!({"layer": id.0}) } else { json!({}) }).unwrap();
    if command == UPDATE {
        assert_eq!(result["layer"], id.0);
    } else {
        assert_eq!(result["updated"], json!([id.0]));
    }

    let refreshed = smart(&session, id);
    // The document records the file it just read, so a save and reopen doesn't show it out of date (#18180).
    let SmartSource::Linked { path: linked } = &refreshed.source else { panic!("expected a linked source") };
    let read = (std::fs::metadata(&path).unwrap().len(), Duration::from_secs(1_000_000_000).as_nanos());
    assert_eq!(session.active().unwrap().doc.metadata.linked_stamps.get(linked), Some(&read), "{command}");
    let cache = refreshed.cache.as_ref().unwrap();
    assert_eq!(cache.content_bounds(), expected, "{command}");
    assert_eq!(cache.rgba(200, 150), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(session.active().unwrap().history.past_len(), steps + 1);
    assert!(session.undo());
    let restored = smart(&session, id).cache.as_ref().unwrap();
    assert_eq!(restored.content_bounds(), BEFORE);
    assert_eq!(restored.rgba(200, 150), [1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn update_modified_content_centres_a_smaller_source() {
    check_changed_size(UPDATE, Size::new(80, 80), Rect::new(160, 110, 240, 190));
}

#[test]
fn update_all_centres_an_oversize_source_without_fitting_to_the_document() {
    check_changed_size(UPDATE_ALL, Size::new(1000, 800), Rect::new(-300, -250, 700, 550));
}

#[test]
fn watcher_centres_a_changed_source() {
    check_changed_size(WATCH, Size::new(80, 80), Rect::new(160, 110, 240, 190));
}

#[test]
fn same_size_update_keeps_placement_when_the_visible_bounds_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.png");
    let size = Size::new(100, 60);
    write_png(&path, size, Rect::new(10, 10, 20, 20), [1.0, 0.0, 0.0, 1.0]);
    let (mut session, id) = place(&path, 100);
    let before = smart(&session, id).placement_json();
    write_png(&path, size, Rect::new(30, 20, 50, 30), [0.0, 0.0, 1.0, 1.0]);
    session.execute(UPDATE, json!({"layer": id.0})).unwrap();
    let refreshed = smart(&session, id);
    assert_eq!(refreshed.placement_json(), before);
    assert_eq!(refreshed.cache.as_ref().unwrap().content_bounds(), Rect::new(180, 140, 200, 150));
}

#[test]
fn a_scaled_object_keeps_its_existing_transform_when_the_source_size_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.png");
    write_png(&path, Size::new(100, 60), Rect::new(0, 0, 100, 60), [1.0, 0.0, 0.0, 1.0]);
    let (mut session, id) = place(&path, 50);
    let before = smart(&session, id).placement_json();
    write_png(&path, Size::new(80, 80), Rect::new(0, 0, 80, 80), [0.0, 0.0, 1.0, 1.0]);
    session.execute(UPDATE, json!({"layer": id.0})).unwrap();
    let refreshed = smart(&session, id);
    assert_eq!(refreshed.placement_json(), before);
    assert_eq!(refreshed.cache.as_ref().unwrap().rgba(200, 150), [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn saved_source_geometry_centres_an_odd_sized_replacement_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.png");
    let old = Size::new(100, 60);
    write_png(&path, old, Rect::new(10, 10, 20, 20), [1.0, 0.0, 0.0, 1.0]);
    let (session, _) = place(&path, 100);
    let (mut session, id) = reopen(&session);

    let odd = Size::new(81, 79);
    assert_eq!(smart(&session, id).source_size, Some(old));
    write_png(&path, odd, Rect::from_size(odd), [0.0, 0.0, 1.0, 1.0]);
    session.execute(UPDATE, json!({"layer": id.0})).unwrap();
    let refreshed = smart(&session, id);
    assert_eq!(refreshed.source_size, Some(odd));
    assert_eq!(refreshed.transform.m, [1.0, 0.0, 0.0, 1.0, 159.5, 110.5]);
    assert_eq!(refreshed.cache.as_ref().unwrap().rgba(200, 150), [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn missing_or_invalid_saved_size_keeps_the_origin_until_a_successful_update_seeds_the_size() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.png");
    let old = Size::new(100, 60);
    for saved in [None, Some(Size::new(0, 60)), Some(Size::new(u32::MAX, 60)), Some(Size::new(100, photocraft_format::MAX_CANVAS_SIDE + 1))] {
        write_png(&path, old, Rect::from_size(old), [1.0, 0.0, 0.0, 1.0]);
        let (mut session, id) = place(&path, 100);
        session
            .edit("Set saved source size", |doc, _| {
                super::smart_mut(doc, id)?.source_size = saved;
                Ok(())
            })
            .unwrap();
        let (mut session, id) = reopen(&session);
        assert_eq!(smart(&session, id).source_size, None, "{saved:?}");

        let first = Size::new(80, 80);
        write_png(&path, first, Rect::from_size(first), [0.0, 0.0, 1.0, 1.0]);
        session.execute(UPDATE, json!({"layer": id.0})).unwrap();
        assert_eq!(smart(&session, id).source_size, Some(first));
        assert_eq!(smart(&session, id).cache.as_ref().unwrap().content_bounds(), Rect::new(150, 120, 230, 200));

        let second = Size::new(60, 60);
        write_png(&path, second, Rect::from_size(second), [0.0, 1.0, 0.0, 1.0]);
        session.execute(UPDATE, json!({"layer": id.0})).unwrap();
        assert_eq!(smart(&session, id).cache.as_ref().unwrap().content_bounds(), Rect::new(160, 130, 220, 190));
    }
}

#[test]
fn an_unreadable_replacement_keeps_the_source_size_placement_and_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.png");
    let old = Size::new(100, 60);
    write_png(&path, old, Rect::from_size(old), [1.0, 0.0, 0.0, 1.0]);
    let (mut session, id) = place(&path, 100);
    let placed = smart(&session, id).clone();
    let steps = session.active().unwrap().history.past_len();
    std::fs::write(&path, b"incomplete file").unwrap();
    assert!(session.execute(UPDATE, json!({"layer": id.0})).is_err());
    assert_eq!(smart(&session, id), &placed);
    assert_eq!(session.active().unwrap().history.past_len(), steps);
}

#[test]
fn embed_linked_drops_the_link_size_it_no_longer_tracks() {
    // New Smart Object via Copy is disabled on a linked object, so Embed Linked is the way a
    // linked object becomes embedded; the link's recorded size must not outlive the link.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.png");
    let size = Size::new(100, 60);
    write_png(&path, size, Rect::from_size(size), [1.0, 0.0, 0.0, 1.0]);
    let (mut session, id) = place(&path, 100);
    assert_eq!(smart(&session, id).source_size, Some(size));
    session.execute("layer.smartObjects.convertToEmbedded", json!({"layer": id.0})).unwrap();
    let embedded = smart(&session, id);
    assert!(matches!(embedded.source, SmartSource::Embedded { .. }));
    assert_eq!(embedded.source_size, None);
}

#[test]
fn resetting_transform_records_the_size_it_rerendered_before_the_next_update() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.png");
    let original = Size::new(100, 60);
    write_png(&path, original, Rect::from_size(original), [1.0, 0.0, 0.0, 1.0]);
    let (mut session, id) = place(&path, 50);

    let changed = Size::new(80, 84);
    write_png(&path, changed, Rect::from_size(changed), [0.0, 0.0, 1.0, 1.0]);
    session.execute("layer.smartObjects.resetTransform", json!({"layer": id.0})).unwrap();
    let reset = smart(&session, id);
    assert_eq!(reset.source_size, Some(changed));
    let bounds = reset.cache.as_ref().unwrap().content_bounds();
    let transform = reset.transform;

    session.execute(UPDATE, json!({"layer": id.0})).unwrap();
    let updated = smart(&session, id);
    assert_eq!(updated.transform, transform);
    assert_eq!(updated.cache.as_ref().unwrap().content_bounds(), bounds);
}

#[test]
fn edited_link_without_stored_dimensions_keeps_its_opening_frame() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.png");
    write_png(&path, Size::new(100, 60), Rect::new(0, 0, 100, 60), [1.0, 0.0, 0.0, 1.0]);
    let (mut s, id) = place(&path, 100);
    s.edit("legacy link", |doc, _| {
        super::smart_mut(doc, id)?.source_size = None;
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.editContents", json!({"layer":id.0})).unwrap();
    std::fs::remove_file(path).unwrap();
    s.execute("image.imageSize", json!({"percent":200})).unwrap();
    for _ in 0..2 {
        s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
        let sm = super::smart(&s.documents()[0].doc, id).unwrap();
        assert_eq!(sm.cache.as_ref().unwrap().content_bounds(), BEFORE);
    }
}

/// A move that draws the object anew (another Image Interpolation preference) reads the file too, so it is no longer out of
/// date; a plain move reads nothing and leaves the record (#28338).
#[test]
fn a_move_that_redraws_records_the_file_it_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.png");
    let size = Size::new(100, 60);
    write_png(&path, size, Rect::from_size(size), [1.0, 0.0, 0.0, 1.0]);
    let (session, _) = place(&path, 100);
    write_png(&path, size, Rect::from_size(size), [0.0, 0.0, 1.0, 1.0]);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000)).unwrap();
    for (preference, redrawn) in [(crate::prefs::Interpolation::BicubicAutomatic, false), (crate::prefs::Interpolation::Nearest, true)] {
        let (mut session, id) = reopen(&session);
        session.edit_prefs(|p| p.general.image_interpolation = preference);
        let stamp = |session: &Session| session.active().unwrap().doc.metadata.linked_stamps.values().next().copied();
        let before = stamp(&session);
        session.execute("layer.translate", json!({"layer": id.0, "dx": 10, "dy": 0})).unwrap();
        let blue = smart(&session, id).cache.as_ref().unwrap().rgba(200, 150) == [0.0, 0.0, 1.0, 1.0];
        assert_eq!(blue, redrawn, "{preference:?}: shows the changed file");
        assert_eq!(stamp(&session) != before, redrawn, "{preference:?}: the record follows what is shown");
    }
}
