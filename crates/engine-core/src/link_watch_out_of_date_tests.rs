//! #18180: a linked file that changed while its document was closed makes the layer out of date on open; the layer
//! keeps the pixels the document stored until Update Modified Content or Update All Modified Content reads the file.

use std::path::{Path, PathBuf};

use photocraft_geom::Rect;
use serde_json::json;

use super::LinkWatchExt;
use crate::Session;

const RED: [f32; 3] = [1.0, 0.0, 0.0];
const BLUE: [f32; 3] = [0.0, 0.0, 1.0];

/// The bytes of a solid-colour 10×10 PNG.
fn png(color: &str) -> Vec<u8> {
    square_png(10, color)
}

fn square_png(side: u32, color: &str) -> Vec<u8> {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("x.png");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": side, "height": side, "background": color})).unwrap();
    s.execute("file.saveACopy", json!({"path": path.to_string_lossy(), "layers": false})).unwrap();
    std::fs::read(&path).unwrap()
}

/// Write `bytes` to `path` so its modification time moves even on coarse file systems.
fn save(path: &Path, bytes: &[u8]) {
    std::thread::sleep(std::time::Duration::from_millis(30));
    std::fs::write(path, bytes).unwrap();
}

struct Fixture {
    _directory: tempfile::TempDir,
    art: PathBuf,
    saved: PathBuf,
    s: Session,
    layer: u64,
    /// The linked path as the document stores it.
    stored: String,
}

/// A 40×40 document with a red PNG placed linked, saved as a native file and closed.
fn saved_and_closed() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let (art, saved) = (directory.path().join("art.png"), directory.path().join("doc.pcraft"));
    std::fs::write(&art, png("#ff0000")).unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    s.execute("file.placeLinked", json!({"path": art.to_string_lossy()})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap().0;
    let stored = super::linked_files(&s.active().unwrap().doc)[0].0.clone();
    s.execute("file.saveACopy", json!({"path": saved.to_string_lossy()})).unwrap();
    s.close(0);
    Fixture { _directory: directory, art, saved, s, layer, stored }
}

fn reopen(f: &mut Fixture) {
    let bytes = std::fs::read(&f.saved).unwrap();
    crate::file_cmds::open_bytes_as(&mut f.s, "doc.pcraft", &bytes, None, Some(f.saved.to_string_lossy().into_owned())).unwrap();
}

fn centre(s: &Session) -> [f32; 3] {
    let p = photocraft_compose::render(&s.active().unwrap().doc, Rect::new(20, 20, 21, 21)).px[0];
    [p[0], p[1], p[2]]
}

fn is(c: [f32; 3], rgb: [f32; 3]) -> bool {
    c.iter().zip(rgb).all(|(a, b)| (a - b).abs() < 0.02)
}

#[test]
fn a_file_changed_while_closed_is_out_of_date_on_open_and_keeps_the_stored_pixels() {
    let mut f = saved_and_closed();
    save(&f.art, &png("#0000ff"));
    reopen(&mut f);
    assert_eq!(f.s.out_of_date_links(), [f.stored.clone()].into(), "the file changed since the document recorded it");
    assert!(is(centre(&f.s), RED), "the layer keeps the pixels the document stored: {:?}", centre(&f.s));
    assert!(f.s.missing_links().is_empty(), "an out-of-date file is not missing");
    // The automatic look does not update it either.
    assert_eq!(f.s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": []}));
    assert!(is(centre(&f.s), RED));
    assert_eq!(f.s.out_of_date_links(), [f.stored.clone()].into());
}

#[test]
fn an_unchanged_file_is_not_out_of_date_on_open() {
    let mut f = saved_and_closed();
    reopen(&mut f);
    assert!(f.s.out_of_date_links().is_empty());
    f.s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
    assert!(f.s.out_of_date_links().is_empty());
}

#[test]
fn update_modified_content_reads_the_file_and_the_layer_leaves_out_of_date() {
    let mut f = saved_and_closed();
    save(&f.art, &png("#0000ff"));
    reopen(&mut f);
    assert!(!f.s.out_of_date_links().is_empty());
    f.s.execute("layer.smartObjects.updateModifiedContent", json!({"layer": f.layer})).unwrap();
    assert!(f.s.out_of_date_links().is_empty(), "the layer reads the file as it is now");
    assert!(is(centre(&f.s), BLUE), "{:?}", centre(&f.s));
    // Saved and opened again, the layer is current: the document recorded the file it read.
    f.s.execute("file.saveACopy", json!({"path": f.saved.to_string_lossy(), "overwrite": true})).unwrap();
    f.s.close(0);
    reopen(&mut f);
    assert!(f.s.out_of_date_links().is_empty());
    assert!(is(centre(&f.s), BLUE));
}

#[test]
fn update_all_modified_content_reads_the_file_and_the_layer_leaves_out_of_date() {
    let mut f = saved_and_closed();
    save(&f.art, &png("#0000ff"));
    reopen(&mut f);
    assert!(!f.s.out_of_date_links().is_empty());
    f.s.execute("layer.smartObjects.updateAllModifiedContent", json!({})).unwrap();
    assert!(f.s.out_of_date_links().is_empty());
    assert!(is(centre(&f.s), BLUE), "{:?}", centre(&f.s));
}

#[test]
fn a_file_changed_while_open_is_updated_by_itself_and_never_out_of_date() {
    let mut f = saved_and_closed();
    reopen(&mut f);
    f.s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
    save(&f.art, &png("#0000ff"));
    assert_eq!(f.s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": [f.layer]}));
    assert!(is(centre(&f.s), BLUE));
    assert!(f.s.out_of_date_links().is_empty());
}

#[test]
fn a_file_missing_on_open_is_missing_not_out_of_date() {
    let mut f = saved_and_closed();
    std::fs::remove_file(&f.art).unwrap();
    reopen(&mut f);
    f.s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
    assert!(f.s.out_of_date_links().is_empty());
    assert_eq!(f.s.missing_links(), [f.stored.clone()].into());
}

/// An open that finds a file out of date moves the revision the Layers panel rebuilds on; a look that changes nothing
/// keeps it.
#[test]
fn the_revision_moves_when_a_document_opens_out_of_date() {
    let mut f = saved_and_closed();
    let before = f.s.out_of_date_links_revision();
    save(&f.art, &png("#0000ff"));
    reopen(&mut f);
    let opened = f.s.out_of_date_links_revision();
    assert_ne!(opened, before);
    f.s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
    assert_eq!(f.s.out_of_date_links_revision(), opened, "nothing changed at the look");
}

/// #28338: a move by command draws the object anew after a change of the Image Interpolation preference, from the file as
/// it is now. The Move tool's own moves keep the stored pixels, and so the mark.
#[test]
fn a_move_that_draws_the_layer_anew_leaves_out_of_date_and_one_that_keeps_its_pixels_does_not() {
    let mut f = saved_and_closed();
    save(&f.art, &png("#0000ff"));
    reopen(&mut f);
    f.s.edit_prefs(|p| p.general.image_interpolation = crate::prefs::Interpolation::Nearest);
    f.s.execute("layer.translate", json!({"layer": f.layer, "dx": 1, "dy": 0, "nest": true})).unwrap();
    assert!(is(centre(&f.s), RED), "{:?}", centre(&f.s));
    assert_eq!(f.s.out_of_date_links(), [f.stored.clone()].into(), "the pixels are still the old file's");
    f.s.execute("layer.translate", json!({"layer": f.layer, "dx": 1, "dy": 0})).unwrap();
    assert!(is(centre(&f.s), BLUE), "{:?}", centre(&f.s));
    assert!(f.s.out_of_date_links().is_empty(), "the layer shows the file as it is now");
}

/// #28338: the recorded read is the file's, for all its layers, so a move that draws only one of them anew leaves the
/// file out of date for the other, which still shows the old pixels.
#[test]
fn a_move_that_draws_one_of_two_layers_of_a_file_leaves_it_out_of_date() {
    let mut f = saved_and_closed();
    save(&f.art, &png("#0000ff"));
    reopen(&mut f);
    f.s.execute("layer.duplicate", json!({})).unwrap();
    let copy = f.s.active().unwrap().active_layer.unwrap().0;
    f.s.edit_prefs(|p| p.general.image_interpolation = crate::prefs::Interpolation::Nearest);
    f.s.execute("layer.translate", json!({"layer": copy, "dx": 20, "dy": 0})).unwrap();
    assert!(is(centre(&f.s), RED), "the other layer keeps the old pixels: {:?}", centre(&f.s));
    assert_eq!(f.s.out_of_date_links(), [f.stored.clone()].into());
    // Both drawn anew by one move.
    f.s.edit_prefs(|p| p.general.image_interpolation = crate::prefs::Interpolation::Bilinear);
    f.s.execute("layer.select", json!({"layer": f.layer, "mode": "add"})).unwrap();
    f.s.execute("layer.translate", json!({"dx": 1, "dy": 0})).unwrap();
    assert!(is(centre(&f.s), BLUE), "{:?}", centre(&f.s));
    assert!(f.s.out_of_date_links().is_empty(), "every layer shows the file as it is now");
}

/// #28338: Set Layer Position is worked out from the stored pixels, and its move can draw others of another size.
#[test]
fn set_layer_position_lands_by_the_bounds_of_the_pixels_its_move_draws() {
    let mut f = saved_and_closed();
    save(&f.art, &square_png(20, "#0000ff"));
    reopen(&mut f);
    f.s.edit_prefs(|p| p.general.image_interpolation = crate::prefs::Interpolation::Nearest);
    let out = f.s.execute("layer.setPosition", json!({"layer": f.layer, "x": 35, "y": 35, "anchor": "bottomRight"})).unwrap();
    assert_eq!(out, json!({"bounds": [15, 15, 20, 20]}));
}

/// #28338: a move draws a file of another size than the layer was measured at, but only an update of the link centres the
/// layer on its old middle and stores the new size, so the file stays out of date for that to happen.
#[test]
fn a_move_that_draws_a_resized_file_leaves_it_out_of_date() {
    let mut f = saved_and_closed();
    save(&f.art, &square_png(20, "#0000ff"));
    reopen(&mut f);
    f.s.edit_prefs(|p| p.general.image_interpolation = crate::prefs::Interpolation::Nearest);
    f.s.execute("layer.translate", json!({"layer": f.layer, "dx": 1, "dy": 0})).unwrap();
    assert!(is(centre(&f.s), BLUE), "the move draws the file as it is now: {:?}", centre(&f.s));
    assert_eq!(f.s.out_of_date_links(), [f.stored.clone()].into(), "the file is not acknowledged before the layer follows its new size");
}
