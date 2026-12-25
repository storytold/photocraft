//! Exporting one layer composites it into a document of its own, outside the checked export
//! pipeline: tiles that can't be read from the scratch disk refuse the export and keep the file,
//! rather than leave blank pixels in it.
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerMask};
use photocraft_engine::Session;
use photocraft_engine::layer_menu_cmds::{is_empty_layer, layer_document};
use photocraft_geom::{Size, TileCoord};
use photocraft_raster::{Surface, spill};
use serde_json::json;
use std::io::{Seek, SeekFrom, Write};

/// Fills tile `i` of `layer` with a pattern of its own.
fn paint(layer: &mut Layer, i: i32) {
    paint_surface(layer.surface_mut().unwrap(), i);
}

fn paint_surface(surface: &mut Surface, i: i32) {
    let mut bytes = surface.tile_mut(TileCoord::new(i, 0)).bytes_mut();
    for (j, b) in bytes.iter_mut().enumerate() {
        *b = (j as u32).wrapping_mul(17).wrapping_add(i as u32 * 43) as u8;
    }
}

/// A layer whose tiles 0 to 3 are on the scratch disk and can't be read back.
fn unreadable(scratch: &std::path::Path) -> Layer {
    spill::configure_for_tests(scratch, 1).unwrap();
    let mut layer = Layer::raster("Unreadable", PixelFormat::RGBA8);
    (0..4).for_each(|i| paint(&mut layer, i));
    lose_all();
    layer
}

/// Moves every tile there is to the scratch disk, and damages it.
fn lose_all() {
    spill::evict_all_for_tests();
    assert_eq!(spill::stats().resident_bytes, 0);
    // Damage only this test's scratch file.
    let mut file = spill::scratch_handle_for_tests().unwrap();
    let len = file.metadata().unwrap().len();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; usize::try_from(len).unwrap()]).unwrap();
    file.sync_all().unwrap();
}

fn document(layers: Vec<Layer>) -> Document {
    let mut doc = Document::new("Scratch layer", Size::new(1280, 256), ColorMode::Rgb, SampleType::U8);
    doc.layers = layers.into();
    doc
}

#[test]
fn a_layer_with_unreadable_scratch_tiles_is_not_exported() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    // With one tile that can be read the picture would lack the others; without any the layer
    // would look empty.
    for one_readable in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let mut pixels = unreadable(&root.path().join("scratch"));
        let id = pixels.id;
        if one_readable {
            paint(&mut pixels, 4);
        }
        let mut session = Session::new();
        session.add_document(document(vec![pixels]), None);
        let path = root.path().join("layer.png");
        std::fs::write(&path, b"the old file").unwrap();
        // The first fails to read the tiles; for the second they are already known to be unreadable.
        for attempt in 1..=2 {
            let r = session.execute("layer.quickExportAsPng", json!({"layer": id.0, "path": path.to_str().unwrap()}));
            assert!(r.as_ref().is_err_and(|e| !is_empty_layer(e)), "one readable: {one_readable}, export {attempt}: {r:?}");
            assert_eq!(std::fs::read(&path).unwrap(), b"the old file");
        }
        drop(session);
        spill::configure(None, 0).unwrap();
    }
}

/// An export of several layers leaves out the empty ones: a layer that can't be read is not one of
/// them, and the layers beside it are exported.
#[test]
fn an_unreadable_layer_among_several_is_not_taken_for_an_empty_one() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let root = tempfile::tempdir().unwrap();
    let lost = unreadable(&root.path().join("scratch"));
    let readable = || {
        let mut layer = Layer::raster("Readable", PixelFormat::RGBA8);
        paint(&mut layer, 2);
        layer
    };
    let doc = document(vec![readable(), lost, Layer::raster("Empty", PixelFormat::RGBA8), readable()]);
    let results: Vec<_> = doc.layers.iter().map(|l| layer_document(&doc, l.id)).collect();
    let [first, lost, empty, last] = &results[..] else { panic!("four layers") };
    assert!(first.is_ok() && last.is_ok(), "{first:?} {last:?}");
    assert!(empty.as_ref().is_err_and(is_empty_layer), "{empty:?}");
    assert!(lost.as_ref().is_err_and(|e| !is_empty_layer(e)), "{lost:?}");
    drop((results, doc));
    spill::configure(None, 0).unwrap();
}

/// The usual case: the layer was drawn before, so what is known of its tiles hides that they can't
/// be read any more, until its pixels are composited.
#[test]
fn a_layer_exported_before_its_tiles_were_lost_is_refused() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let root = tempfile::tempdir().unwrap();
    spill::configure_for_tests(&root.path().join("scratch"), 1).unwrap();
    let mut layer = Layer::raster("Pixels", PixelFormat::RGBA8);
    (0..4).for_each(|i| paint(&mut layer, i));
    let doc = document(vec![layer]);
    let id = doc.layers[0].id;
    drop(layer_document(&doc, id).unwrap());
    lose_all();
    for attempt in 1..=2 {
        let r = layer_document(&doc, id);
        assert!(r.as_ref().is_err_and(|e| !is_empty_layer(e)), "export {attempt}: {r:?}");
    }
    drop(doc);
    spill::configure(None, 0).unwrap();
}

/// A mask that hides all but its own pixels limits what is exported: one that can't be read does
/// not make the layer empty.
#[test]
fn a_layer_with_an_unreadable_mask_is_not_taken_for_an_empty_one() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let root = tempfile::tempdir().unwrap();
    spill::configure_for_tests(&root.path().join("scratch"), 1).unwrap();
    let mut mask = LayerMask::hide_all();
    (0..2).for_each(|i| paint_surface(&mut mask.surface, i));
    lose_all();
    let mut layer = Layer::raster("Pixels", PixelFormat::RGBA8);
    (0..4).for_each(|i| paint(&mut layer, i));
    layer.mask = Some(mask);
    let doc = document(vec![layer]);
    let r = layer_document(&doc, doc.layers[0].id);
    assert!(r.as_ref().is_err_and(|e| !is_empty_layer(e)), "{r:?}");
    drop((r, doc));
    spill::configure(None, 0).unwrap();
}
