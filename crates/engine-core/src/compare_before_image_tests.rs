//! #28251: the "before" of a compare view is the document as opened, carried along with every canvas change, so an
//! unedited pixel sits at the same place in it and in the current image. The expected squares are the reference
//! application's measured ones, at a tenth of the size.

use std::sync::Arc;

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Color, Document, Effects, Fill, FillCache, Layer, LayerContent, LayerMask, PixelFormat, Size, VectorMask};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
/// The red square of [`picture`].
const SQUARE: Rect = Rect { x0: 10, y0: 15, x1: 30, y1: 35 };

/// 80 x 60 with a white Background that has a red square.
fn picture() -> Document {
    let mut doc = Document::with_background("picture", Size::new(80, 60), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    doc.layers[0].surface_mut().unwrap().fill_rect(SQUARE, &RED);
    doc
}

/// [`picture`] open, with a green square painted after it was opened.
fn painted() -> Session {
    let mut s = crate::session();
    s.add_document(picture(), None);
    paint(&mut s);
    s
}

fn paint(s: &mut Session) {
    s.edit("Paint", |doc, _| {
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(40, 40, 50, 50), &GREEN);
        Ok(())
    })
    .unwrap();
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, p.clone()).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn before(s: &Session) -> Arc<Document> {
    s.before_image().unwrap()
}

/// The bounds of the pixels of the composite closest to `colour`, a pure red or green.
fn bounds(doc: &Document, colour: [f32; 4]) -> Rect {
    let flat = photocraft_compose::flatten(doc);
    let w = doc.size.width as usize;
    let mut out = Rect::EMPTY;
    for (i, _) in flat.px.iter().enumerate().filter(|(_, p)| p.iter().zip(colour).all(|(a, b)| (a - b).abs() < 0.5)) {
        let at = Rect::from_xywh((i % w) as i32, (i / w) as i32, 1, 1);
        out = if out.is_empty() { at } else { out.union(&at) };
    }
    out
}

/// Both images have the red square at the same place on a canvas of the same size; the green one is only in the
/// current image. Returns where the square is.
fn aligned(s: &Session, what: &str) -> Rect {
    let (now, was) = (&s.active().unwrap().doc, before(s));
    assert_eq!(was.size, now.size, "{what}");
    let at = bounds(&was, RED);
    assert!(!at.is_empty(), "{what}: no square in before");
    assert_eq!(at, bounds(now, RED), "{what}");
    assert!(bounds(&was, GREEN).is_empty(), "{what}: an edit shows in before");
    at
}

fn alpha(doc: &Document, x: i32, y: i32) -> f32 {
    photocraft_compose::render(doc, Rect::from_xywh(x, y, 1, 1)).px[0][3]
}

/// Every canvas command with where it leaves the square ([`None`]: only that both images agree).
fn changes() -> Vec<(&'static str, Value, Option<Rect>)> {
    vec![
        ("image.imageRotation.90cw", json!({}), Some(Rect::new(25, 10, 45, 30))),
        ("image.imageRotation.90ccw", json!({}), Some(Rect::new(15, 50, 35, 70))),
        ("image.imageRotation.180", json!({}), Some(Rect::new(50, 25, 70, 45))),
        ("image.imageRotation.flipCanvasHorizontal", json!({}), Some(Rect::new(50, 15, 70, 35))),
        ("image.imageRotation.flipCanvasVertical", json!({}), Some(Rect::new(10, 25, 30, 45))),
        ("image.rotation.arbitrary", json!({"angle": 20}), None),
        ("image.rotation.arbitrary", json!({"angle": 90}), Some(Rect::new(25, 10, 45, 30))),
        ("image.imageSize", json!({"width": 160, "height": 120, "resample": "nearest"}), Some(Rect::new(20, 30, 60, 70))),
        ("image.imageSize", json!({"width": 57}), None),
        ("image.crop", json!({"x": 5, "y": 5, "width": 70, "height": 50}), Some(Rect::new(5, 10, 25, 30))),
        ("image.crop", json!({"x": -5, "y": 5, "width": 70, "height": 50, "deleteCroppedPixels": false}), Some(Rect::new(15, 10, 35, 30))),
        ("image.crop", json!({"x": 5, "y": 5, "width": 60, "height": 50, "angle": 12}), None),
        (
            "image.crop",
            json!({"x": 5, "y": 5, "width": 60, "height": 50, "targetWidth": 120, "targetHeight": 100, "resample": "nearest"}),
            Some(Rect::new(10, 20, 50, 60)),
        ),
        ("image.canvasSize", json!({"width": 100, "height": 70}), Some(Rect::new(20, 20, 40, 40))),
        ("image.canvasSize", json!({"width": 60, "height": 50, "anchor": "topLeft"}), Some(SQUARE)),
        ("image.perspectiveCrop", json!({"corners": [[5, 5], [70, 8], [75, 55], [2, 50]], "width": 70, "height": 50}), None),
    ]
}

#[test]
fn every_canvas_change_keeps_before_aligned_through_undo_and_redo() {
    for (id, p, expected) in changes() {
        let what = format!("{id} {p}");
        let mut s = painted();
        run(&mut s, id, p);
        let at = aligned(&s, &what);
        if let Some(expected) = expected {
            assert_eq!(at, expected, "{what}");
        }
        assert!(s.undo());
        assert_eq!(aligned(&s, &format!("{what}, undone")), SQUARE);
        assert!(s.redo());
        assert_eq!(aligned(&s, &format!("{what}, redone")), at);
        // A second change starts from the first one's canvas.
        run(&mut s, "image.imageRotation.90cw", json!({}));
        aligned(&s, &format!("{what}, then turned"));
    }
}

/// The app runs these two on a worker, and Image Size can take noise out of what it enlarges: "before" gets both, too.
#[test]
fn a_canvas_change_in_the_background_with_noise_reduction_reaches_before() {
    let mut doc = picture();
    let grain = doc.layers[0].surface_mut().unwrap();
    for (x, y) in (0..60).flat_map(|y| (0..80).map(move |x| (x, y))).filter(|(x, y)| (x * 7 + y * 13) % 5 < 2) {
        grain.fill_rect(Rect::from_xywh(x, y, 1, 1), &[0.8, 0.85, 0.8, 1.0]);
    }
    let mut s = crate::session();
    s.add_document(doc, None);
    for (id, p) in [
        ("image.imageSize", json!({"width": 160, "height": 120, "resample": "preserveDetails", "noise": 100})),
        ("image.rotation.arbitrary", json!({"angle": 20})),
    ] {
        let crate::jobs::Started::Job(job) = s.start(id, p).unwrap() else { panic!("{id} ran inline") };
        s.wait_job(job).unwrap();
        let (now, was) = (&s.active().unwrap().doc, before(&s));
        assert_eq!(was.size, now.size, "{id}");
        // Around the middle, away from the edge the Background blends in its own way.
        let middle = Rect::from_xywh(now.size.width as i32 / 2 - 20, now.size.height as i32 / 2 - 20, 40, 40);
        let (a, b) = (photocraft_compose::render(&was, middle), photocraft_compose::render(now, middle));
        assert!(a.px.iter().flatten().zip(b.px.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.02), "{id}: before was made in another way");
    }
}

/// Trim's result depends on the current pixels, not on those of "before".
#[test]
fn trim_cuts_before_to_the_current_image() {
    let mut s = crate::session();
    let mut doc = Document::new("picture", Size::new(80, 60), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("square", PixelFormat::RGBA8);
    layer.surface_mut().unwrap().fill_rect(SQUARE, &RED);
    doc.layers.push(layer);
    s.add_document(doc, None);
    paint(&mut s);
    run(&mut s, "image.trim", json!({}));
    assert_eq!(before(&s).size, Size::new(40, 35));
    assert_eq!(aligned(&s, "trim"), Rect::new(0, 0, 20, 20));
}

#[test]
fn area_added_by_canvas_size_is_transparent_in_before_only() {
    let mut s = painted();
    run(&mut s, "image.canvasSize", json!({"width": 100, "height": 70}));
    assert_eq!((alpha(&before(&s), 2, 2), alpha(&s.active().unwrap().doc, 2, 2)), (0.0, 1.0));
    assert_eq!(alpha(&before(&s), 15, 10), 1.0, "the opened canvas keeps its white");
    // What a smaller canvas cut off the Background does not come back with a larger one, as in the current image.
    let mut s = painted();
    run(&mut s, "image.canvasSize", json!({"width": 20, "height": 60, "anchor": "topLeft"}));
    run(&mut s, "image.canvasSize", json!({"width": 80, "height": 60, "anchor": "topLeft"}));
    assert_eq!(aligned(&s, "smaller, then larger"), Rect::new(10, 15, 20, 35));
    assert_eq!(alpha(&before(&s), 25, 20), 0.0);
}

/// A flat file's Background can come without an alpha channel, whose empty area would read as opaque.
#[test]
fn a_background_without_alpha_gets_transparent_new_area_too() {
    let mut doc = picture();
    let surf = doc.layers[0].surface_mut().unwrap();
    *surf = surf.convert(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    let mut s = crate::session();
    s.add_document(doc, None);
    run(&mut s, "image.canvasSize", json!({"width": 100, "height": 70}));
    assert_eq!((alpha(&before(&s), 2, 2), alpha(&before(&s), 15, 10)), (0.0, 1.0));
    aligned(&s, "canvas size");
}

#[test]
fn before_needs_no_snapshot_and_no_early_history_state() {
    let mut s = crate::session();
    s.edit_prefs(|p| {
        p.history_options.automatically_create_first_snapshot = false;
        p.performance.history_states = 2;
    });
    s.add_document(picture(), None);
    run(&mut s, "image.imageRotation.90cw", json!({}));
    for _ in 0..4 {
        paint(&mut s);
    }
    assert!(s.active().unwrap().snapshots().is_empty());
    let states = s.active().unwrap().history.entries().len();
    aligned(&s, "history dropped");
    assert_eq!(s.active().unwrap().history.entries().len(), states, "asking for before is no step");
}

/// A snapshot brings its own canvas back, and before follows it; the chosen history source has no say.
#[test]
fn before_follows_the_canvas_of_a_chosen_snapshot_but_not_the_history_source() {
    let mut s = painted();
    run(&mut s, "image.imageRotation.90cw", json!({}));
    let turned = run(&mut s, "history.newSnapshot", json!({}))["snapshot"].clone();
    run(&mut s, "history.setSource", json!({"snapshot": turned.clone()}));
    assert_eq!(aligned(&s, "other source"), Rect::new(25, 10, 45, 30));
    run(&mut s, "history.selectSnapshot", json!({"snapshot": 0}));
    assert_eq!(aligned(&s, "the opening snapshot"), SQUARE);
    run(&mut s, "history.selectSnapshot", json!({"snapshot": turned}));
    assert_eq!(aligned(&s, "the turned snapshot"), Rect::new(25, 10, 45, 30));
}

#[test]
fn saving_leaves_before_and_the_file_holds_none() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("picture.pcraft").to_string_lossy().into_owned();
    let mut s = painted();
    run(&mut s, "image.imageRotation.90cw", json!({}));
    let bytes = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    s.saved_to(path);
    let turned = aligned(&s, "saved");
    // Revert goes back to the canvas the file was saved with.
    run(&mut s, "image.canvasSize", json!({"width": 100, "height": 100}));
    run(&mut s, "file.revert", json!({}));
    assert_eq!(aligned(&s, "reverted"), turned);
    // Opened again, before is the file: the painted square is in it.
    s.add_document(photocraft_format::load_from_bytes(&bytes).unwrap(), None);
    let was = before(&s);
    assert!(!bounds(&was, GREEN).is_empty());
}

/// The turn keeps the canvas size, so nothing but the saved canvas state tells the two files apart.
#[test]
fn a_copy_over_the_own_file_changes_the_canvas_revert_goes_back_to() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut s = painted();
    let bytes = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
    std::fs::write(path("own.pcraft"), &bytes).unwrap();
    s.saved_to(path("own.pcraft"));
    let opened = aligned(&s, "saved");
    run(&mut s, "image.imageRotation.180", json!({}));
    let turned = aligned(&s, "turned");
    run(&mut s, "file.saveACopy", json!({"path": path("other.pcraft")}));
    run(&mut s, "file.revert", json!({}));
    assert_eq!(aligned(&s, "a copy elsewhere changes nothing"), opened);
    run(&mut s, "image.imageRotation.180", json!({}));
    run(&mut s, "file.saveACopy", json!({"path": path("own.pcraft"), "overwrite": true}));
    assert!(s.active().unwrap().is_dirty(), "a copy does not count as saving");
    run(&mut s, "file.revert", json!({}));
    assert_eq!(aligned(&s, "the copy over the own file"), turned);
}

#[test]
fn before_shares_the_unchanged_tiles() {
    let mut s = crate::session();
    s.add_document(Document::with_background("wide", Size::new(1200, 40), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
    let bytes = s.active().unwrap().memory_bytes();
    paint(&mut s);
    let (now, was) = (s.active().unwrap().doc.clone(), before(&s));
    let tiles = |d: &Document| d.layers[0].surface().unwrap().tiles().map(|(c, t)| (*c, t.clone())).collect::<std::collections::HashMap<_, _>>();
    let (now, was) = (tiles(&now), tiles(&was));
    assert_eq!(now.iter().filter(|(c, t)| !Arc::ptr_eq(t, &was[c])).count(), 1, "only the painted tile is held twice");
    assert!(s.active().unwrap().memory_bytes() > bytes, "and counted");
}

#[test]
fn the_commands_describe_and_open_before() {
    let mut s = painted();
    run(&mut s, "image.imageRotation.90cw", json!({}));
    let r = run(&mut s, "document.before", json!({"x": 30, "y": 15}));
    assert_eq!((&r["width"], &r["height"], &r["pixel"]), (&json!(60), &json!(80), &json!(RED)));
    assert!(s.execute("document.before", json!({"x": 30})).is_err(), "half a point");
    let source = s.active().unwrap().doc.id;
    run(&mut s, "document.openBefore", json!({}));
    let copy = s.active().unwrap();
    assert_ne!(copy.doc.id, source);
    assert_eq!(bounds(&copy.doc, RED), Rect::new(25, 10, 45, 30));
    assert!(copy.is_dirty(), "never saved");
    // The copy is a document of its own: its before starts as it was made.
    assert_eq!(aligned(&s, "the copy"), Rect::new(25, 10, 45, 30));
    assert!(crate::session().execute("document.before", json!({})).is_err(), "no document");
}

/// A refused canvas change, and one taken back with its compound step, leave before where it was.
#[test]
fn a_failed_change_does_not_move_before() {
    let mut s = painted();
    assert!(s.execute("image.crop", json!({"x": i32::MIN, "y": 0, "width": 10, "height": 10})).is_err());
    let failed: crate::Result<()> = crate::analysis_cmds::compound(&mut s, "Both", |s| {
        s.execute("image.imageRotation.90cw", json!({}))?;
        Err(crate::EngineError::Other("no".into()))
    });
    assert!(failed.is_err());
    assert_eq!(aligned(&s, "failed"), SQUARE);
    run(&mut s, "image.imageRotation.180", json!({}));
    assert_eq!(aligned(&s, "after the failure"), Rect::new(50, 25, 70, 45));
}

/// An artboard added past the canvas origin moves everything over to make room; before moves along.
#[test]
fn before_moves_with_the_canvas_an_artboard_shifts() {
    let mut s = crate::session();
    let mut doc = Document::new("picture", Size::new(80, 60), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("square", PixelFormat::RGBA8);
    layer.surface_mut().unwrap().fill_rect(SQUARE, &RED);
    doc.layers.push(layer);
    s.add_document(doc, None);
    let board = run(&mut s, "layer.new.artboardFromLayers", json!({}))["layer"].clone();
    run(&mut s, "layer.artboard.addBeside", json!({"layer": board, "side": "left"}));
    let at = aligned(&s, "a board on the left");
    assert!(at.x0 > SQUARE.x0, "the canvas grew on the left: {at:?}");
    assert!(s.undo());
    assert_eq!(aligned(&s, "undone"), SQUARE);
}

/// Bitmap's Output resolution resamples the image, so it changes the canvas like Image Size.
#[test]
fn before_takes_the_size_of_a_bitmap_conversion() {
    let mut s = crate::session();
    s.add_document(picture(), None);
    let dpi = s.active().unwrap().doc.resolution_dpi;
    run(&mut s, "image.mode.grayscale", json!({}));
    run(&mut s, "image.mode.bitmap", json!({"method": "threshold", "resolution": dpi * 2.0}));
    let was = before(&s);
    assert_eq!((was.size, was.resolution_dpi), (s.active().unwrap().doc.size, dpi * 2.0));
    assert_eq!(bounds(&was, RED), Rect::new(20, 30, 60, 70));
}

/// A canvas change that moves no pixel copies none, so a large solid Background stays one shared tile.
#[test]
fn a_change_without_moved_pixels_keeps_the_tiles_shared() {
    for p in [json!({"resolution": 300}), json!({"resolution": 300, "resample": "none"})] {
        let mut s = crate::session();
        s.add_document(Document::with_background("wide", Size::new(1200, 1200), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
        run(&mut s, "image.imageSize", p);
        let (now, was) = (s.active().unwrap().doc.clone(), before(&s));
        assert_eq!(was.resolution_dpi, 300.0);
        let now: std::collections::HashMap<_, _> = now.layers[0].surface().unwrap().tiles().collect();
        assert!(was.layers[0].surface().unwrap().tiles().any(|(c, t)| Arc::ptr_eq(t, now[c])));
    }
}

/// A turned crop turns only the frame's pixels, and so does "before": the whole canvas would be past the pixel limit.
#[test]
fn a_small_turned_crop_of_a_huge_canvas_has_a_before() {
    let mut s = crate::session();
    let mut doc = Document::with_background("huge", Size::new(60_000, 60_000), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    doc.layers[0].surface_mut().unwrap().fill_rect(SQUARE, &RED);
    s.add_document(doc, None);
    run(&mut s, "image.crop", json!({"x": 0, "y": 0, "width": 60, "height": 50, "angle": 12}));
    aligned(&s, "turned crop");
}

/// The same for Perspective Crop, whose "before" is drawn as one picture.
#[test]
fn a_small_perspective_crop_of_a_huge_canvas_has_a_before() {
    let mut doc = Document::new("huge", Size::new(60_000, 60_000), ColorMode::Rgb, SampleType::U8);
    let mut surface = Surface::new(PixelFormat::RGBA8);
    surface.fill_rect(SQUARE, &RED);
    doc.layers.push(Layer::new("Pixels", LayerContent::Raster(surface)));
    let mut s = crate::session();
    s.add_document(doc, None);
    run(&mut s, "image.perspectiveCrop", json!({"corners": [[5, 5], [70, 8], [75, 55], [2, 50]], "width": 70, "height": 50}));
    aligned(&s, "perspective crop");
}

/// A fill layer has no edge of its own; in "before" it ends where the opened canvas did.
#[test]
fn a_fill_layer_leaves_the_added_area_transparent() {
    let mut doc = picture();
    doc.layers.push(Layer::new("Fill", LayerContent::Fill(Fill::Solid(Color::WHITE))));
    let mut s = crate::session();
    s.add_document(doc, None);
    run(&mut s, "image.canvasSize", json!({"width": 100, "height": 60, "anchor": "topLeft"}));
    let was = before(&s);
    assert_eq!((alpha(&was, 90, 10), alpha(&was, 79, 59)), (0.0, 1.0));
    run(&mut s, "image.imageRotation.90cw", json!({}));
    let was = before(&s);
    assert_eq!((alpha(&was, 10, 90), alpha(&was, 10, 10)), (0.0, 1.0));
}

/// What a layer shows past the opened canvas is not part of the picture as opened, whichever masks it has, and nothing
/// inside the canvas changes for it: a shadow thrown into it from outside stays.
#[test]
fn what_reaches_past_the_canvas_does_not_show_in_the_added_area() {
    let shadow = json!({"distance": 30, "size": 4, "angle": 0, "useGlobalLight": false, "opacity": 100});
    let shadow = Effects { items: vec![crate::layer_style::effect_from_params("dropShadow", &shadow).unwrap()], enabled: true, ..Effects::default() };
    let mut to_the_right = shadow.clone();
    if let Some(photocraft_doc::Effect::DropShadow(shadow)) = to_the_right.items.first_mut() {
        shadow.angle = 180.0;
    }
    let raster = |at: Rect| {
        let mut surface = Surface::new(PixelFormat::RGBA8);
        surface.fill_rect(at, &GREEN);
        Layer::new("Pixels", LayerContent::Raster(surface))
    };
    let fill = || Layer::new("Fill", LayerContent::Fill(Fill::Solid(Color::WHITE)));
    let path = || Some(VectorMask::new(photocraft_vector::shapes::rect(40.0, 10.0, 60.0, 30.0)));
    let pixels = || {
        let mut mask = LayerMask::reveal_all();
        mask.surface.fill_rect(Rect::new(0, 0, 50, 60), &[0.5]);
        Some(mask)
    };
    let outside = Rect::new(82, 20, 98, 40);
    let across = Rect::new(30, 20, 98, 40);
    let cases = [
        ("a shadow from outside", Layer { effects: shadow.clone(), ..raster(outside) }),
        ("pixels across the edge", raster(across)),
        ("a vector mask", Layer { vector_mask: path(), ..raster(across) }),
        ("a vector mask and a shadow", Layer { vector_mask: path(), effects: shadow.clone(), ..raster(across) }),
        ("both masks", Layer { vector_mask: path(), mask: pixels(), ..raster(across) }),
        ("a fill with a shadow", Layer { effects: to_the_right.clone(), ..fill() }),
        ("a fill with a pixel mask and a shadow", Layer { mask: pixels(), effects: to_the_right, ..fill() }),
        ("a fill with a vector mask", Layer { vector_mask: path(), ..fill() }),
        ("a fill with both masks", Layer { vector_mask: path(), mask: pixels(), ..fill() }),
    ];
    for (what, layer) in cases {
        let mut doc = Document::new("page", Size::new(80, 60), ColorMode::Rgb, SampleType::U8);
        doc.layers.push(layer);
        let opened = photocraft_compose::flatten(&doc);
        assert!(opened.px.iter().any(|p| p[3] > 0.2), "{what}: the opened image shows it");
        let mut s = crate::session();
        s.add_document(doc, None);
        run(&mut s, "image.canvasSize", json!({"width": 100, "height": 60, "anchor": "topLeft"}));
        let was = photocraft_compose::flatten(&before(&s));
        for (i, pixel) in was.px.iter().enumerate() {
            let (x, y) = (i % 100, i / 100);
            if x >= 80 {
                assert_eq!(pixel[3], 0.0, "{what}: {x},{y} was added");
            } else {
                let from = opened.px[y * 80 + x];
                assert!((pixel[3] - from[3]).abs() < 0.01 && (pixel[1] - from[1]).abs() < 0.01, "{what}: {x},{y} is {pixel:?}, opened as {from:?}");
            }
        }
    }
}

/// A file's own pixels of a fill layer stay in "before" while the canvas does not grow, as in the current image.
#[test]
fn a_smaller_canvas_keeps_the_stored_pixels_of_a_fill() {
    let mut doc = picture();
    let fill = Fill::Solid(Color::WHITE);
    let mut layer = Layer::new("Fill", LayerContent::Fill(fill.clone()));
    let mut surface = Surface::new(PixelFormat::RGBA8);
    surface.fill_rect(doc.bounds(), &GREEN);
    layer.fill_cache = Some(FillCache { fill, surface });
    doc.layers.push(layer);
    let mut s = crate::session();
    s.add_document(doc, None);
    run(&mut s, "image.canvasSize", json!({"width": 60, "height": 50, "anchor": "topLeft"}));
    for doc in [&*before(&s), &*s.active().unwrap().doc] {
        assert_eq!(bounds(doc, GREEN), doc.bounds());
    }
}

/// 80 x 60 without a Background, the green layer `over` on top of a white one.
fn layered(over: impl FnOnce(&mut Layer)) -> Session {
    let mut doc = Document::new("layered", Size::new(80, 60), ColorMode::Rgb, SampleType::U8);
    let mut white = Layer::raster("white", PixelFormat::RGBA8);
    white.surface_mut().unwrap().fill_rect(doc.bounds(), &[1.0; 4]);
    let mut layer = Layer::raster("over", PixelFormat::RGBA8);
    layer.surface_mut().unwrap().fill_rect(Rect::new(70, 10, 95, 30), &GREEN);
    over(&mut layer);
    doc.layers.push(white);
    doc.layers.push(layer);
    let mut s = crate::session();
    s.add_document(doc, None);
    s
}

/// The ways a canvas gets 20 pixels wider on the right.
fn wider() -> [(&'static str, Value); 2] {
    [("image.canvasSize", json!({"width": 100, "height": 60, "anchor": "topLeft"})), ("image.crop", json!({"x": 0, "y": 0, "width": 100, "height": 60}))]
}

/// What a layer holds past the opened canvas was not in the opened image.
#[test]
fn before_shows_nothing_from_outside_the_opened_canvas() {
    for (id, p) in wider() {
        let mut s = layered(|_| {});
        run(&mut s, id, p.clone());
        assert_eq!(bounds(&s.active().unwrap().doc, GREEN), Rect::new(70, 10, 95, 30), "{id}: the current image shows it");
        assert_eq!(bounds(&before(&s), GREEN), Rect::new(70, 10, 80, 30), "{id}");
        assert_eq!(alpha(&before(&s), 90, 20), 0.0, "{id}");

        // A fill with a mask of its own that reaches past the canvas.
        let mut s = layered(|l| {
            l.content = LayerContent::Fill(Fill::Solid(Color::rgba(0.0, 1.0, 0.0, 1.0)));
            l.vector_mask = Some(photocraft_doc::VectorMask::new(photocraft_vector::shapes::rect(70.0, 10.0, 25.0, 20.0)));
        });
        run(&mut s, id, p);
        assert_eq!(bounds(&before(&s), GREEN), Rect::new(70, 10, 80, 30), "{id}: masked fill");
        // A canvas change that starts from the image last made keeps the edge.
        run(&mut s, "image.imageRotation.flipCanvasHorizontal", json!({}));
        run(&mut s, "image.canvasSize", json!({"width": 120, "height": 60}));
        assert_eq!(bounds(&before(&s), GREEN), Rect::new(30, 10, 40, 30), "{id}: then flipped and wider");
    }
}

/// Pixels outside the canvas still count for what they show inside it, here a shadow.
#[test]
fn a_shadow_from_outside_the_canvas_stays_in_before() {
    let mut s = layered(|l| {
        let surface = l.surface_mut().unwrap();
        *surface = Surface::new(PixelFormat::RGBA8);
        surface.fill_rect(Rect::new(85, 10, 95, 30), &GREEN);
        let mut shadow = photocraft_doc::Effect::default_drop_shadow();
        if let photocraft_doc::Effect::DropShadow(s) = &mut shadow {
            // The light on the right throws it into the canvas.
            (s.angle, s.use_global_light, s.distance, s.size) = (0.0, false, 20.0, 0.0);
        }
        l.effects.items = vec![shadow];
    });
    let at = Rect::from_xywh(70, 20, 1, 1);
    let opened = photocraft_compose::render(&s.active().unwrap().doc, at).px[0];
    assert!(opened[0] < 0.9, "the shadow is in the opened image: {opened:?}");
    run(&mut s, "image.canvasSize", json!({"width": 100, "height": 60, "anchor": "topLeft"}));
    let was = photocraft_compose::render(&before(&s), at).px[0];
    assert!(was.iter().zip(opened).all(|(a, b)| (a - b).abs() < 0.01), "{was:?} is not {opened:?}");
}

/// A larger canvas draws a fill again in the current image, but "before" keeps the pixels the file stored for it, also
/// where a smaller canvas hid them for a while.
#[test]
fn a_larger_canvas_keeps_the_stored_pixels_of_a_fill_in_before() {
    let smaller = json!({"x": 0, "y": 0, "width": 40, "height": 60});
    for (id, p) in wider() {
        for cut in [false, true] {
            let mut s = layered(|l| {
                let fill = Fill::Solid(Color::WHITE);
                let mut surface = Surface::new(PixelFormat::RGBA8);
                surface.fill_rect(Rect::new(0, 0, 80, 60), &GREEN);
                l.content = LayerContent::Fill(fill.clone());
                l.fill_cache = Some(FillCache { fill, surface });
            });
            if cut {
                run(&mut s, "image.crop", smaller.clone());
            }
            run(&mut s, id, p.clone());
            let (was, now) = (before(&s), &s.active().unwrap().doc);
            assert_eq!(bounds(&was, GREEN), Rect::new(0, 0, 80, 60), "{id}, cut {cut}");
            assert_eq!((alpha(&was, 90, 20), alpha(now, 90, 20)), (0.0, 1.0), "{id}, cut {cut}: the added area");
        }
    }
}

/// A turn by any angle draws a fill again from its settings, but "before" turns the pixels the file stored for it.
#[test]
fn a_turn_by_any_angle_keeps_the_stored_pixels_of_a_fill_in_before() {
    let mut s = layered(|l| {
        let fill = Fill::Solid(Color::WHITE);
        let mut surface = Surface::new(PixelFormat::RGBA8);
        surface.fill_rect(Rect::new(0, 0, 80, 60), &GREEN);
        l.content = LayerContent::Fill(fill.clone());
        l.fill_cache = Some(FillCache { fill, surface });
    });
    run(&mut s, "image.rotation.arbitrary", json!({"angle": 20}));
    let was = before(&s);
    let middle = Rect::from_xywh(was.size.width as i32 / 2, was.size.height as i32 / 2, 1, 1);
    assert_eq!(photocraft_compose::render(&was, middle).px[0], GREEN);
    assert_eq!(alpha(&was, 0, 0), 0.0, "the added corner");
}

/// A new size that changes the proportions draws a pattern again, but "before" resizes the pixels the file stored for it.
#[test]
fn a_new_size_keeps_the_stored_pixels_of_a_pattern_in_before() {
    for (id, p) in [
        ("image.imageSize", json!({"width": 160, "height": 60, "resample": "nearest"})),
        ("image.crop", json!({"x": 0, "y": 0, "width": 80, "height": 60, "targetWidth": 160, "targetHeight": 60, "resample": "nearest"})),
    ] {
        let mut s = layered(|l| {
            let fill = Fill::Pattern { name: "Checker".into(), id: "checker".into(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) };
            let mut surface = Surface::new(PixelFormat::RGBA8);
            surface.fill_rect(Rect::new(0, 0, 80, 60), &GREEN);
            l.content = LayerContent::Fill(fill.clone());
            l.fill_cache = Some(FillCache { fill, surface });
        });
        run(&mut s, id, p);
        assert_eq!(bounds(&before(&s), GREEN), Rect::new(0, 0, 160, 60), "{id}");
    }
}

/// A gradient that is not aligned with its layer spans the canvas: a larger one must not stretch it in "before".
#[test]
fn a_larger_canvas_does_not_stretch_an_unaligned_gradient_in_before() {
    let mut fill = Fill::gradient(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], 0.0, 1.0, photocraft_doc::GradientStyle::Linear, false);
    if let Fill::Gradient { align, .. } = &mut fill {
        *align = false;
    }
    for (id, p) in wider() {
        let mut s = layered(|l| l.content = LayerContent::Fill(fill.clone()));
        let at = Rect::from_xywh(40, 30, 1, 1);
        let opened = photocraft_compose::render(&before(&s), at).px[0];
        run(&mut s, id, p);
        let (was, now) = [&*before(&s), &*s.active().unwrap().doc].map(|doc| photocraft_compose::render(doc, at).px[0]).into();
        assert!(was.iter().zip(opened).all(|(a, b)| (a - b).abs() < 0.01), "{id}: {was:?} is not {opened:?}");
        assert!((now[0] - opened[0]).abs() > 0.05, "{id}: the current one is laid out again");
    }
}

/// The before image last made can be made again, so it takes no undo state out of a full history and goes itself.
#[test]
fn making_before_costs_no_undo_state() {
    let mut s = painted();
    run(&mut s, "image.imageRotation.90cw", json!({}));
    paint(&mut s);
    let st = s.active_mut().unwrap();
    let full = st.memory_bytes();
    st.history.max_bytes = full;
    assert_eq!(st.trim_history(), 0, "the states fit");
    st.before_image().unwrap();
    assert!(st.memory_bytes() > full, "before has pixels of its own");
    assert_eq!(st.trim_history(), 0);
    assert_eq!(st.memory_bytes(), full, "the image went, no state did");
}

/// Making the opened image reads no linked file the session may not open. The comparison asks for it outside a command,
/// where nothing else checks the file.
#[test]
fn before_reads_no_linked_file_the_session_may_not_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("linked.png").to_string_lossy().into_owned();
    let linked = Document::with_background("linked", Size::new(80, 60), ColorMode::Rgb, SampleType::U8, Color::rgba(1.0, 0.0, 0.0, 1.0));
    std::fs::write(&path, photocraft_io::export(&linked, "png", &Default::default()).unwrap().bytes).unwrap();
    let mut s = crate::session();
    s.add_document(Document::new("page", Size::new(80, 60), ColorMode::Rgb, SampleType::U8), None);
    run(&mut s, "file.placeLinked", json!({"path": path}));
    let mut doc = (*s.active().unwrap().doc).clone();
    for layer in doc.layers.iter_mut() {
        if let LayerContent::Smart(smart) = &mut layer.content {
            smart.cache = None;
        }
    }
    s.add_document(doc, None);
    s.authorize = Some(|id, _| if id == "layer.smartObjects.updateModifiedContent" { Err(crate::EngineError::Other("refused".into())) } else { Ok(()) });
    run(&mut s, "image.imageSize", json!({"width": 160, "height": 120}));
    assert!(bounds(&before(&s), RED).is_empty());
}

/// Reading "before" is no edit: a moved selection stays afloat in the document it belongs to.
#[test]
fn reading_before_leaves_a_floating_selection_afloat() {
    let mut s = painted();
    run(&mut s, "select.rect", json!({"x": 10, "y": 15, "width": 20, "height": 20}));
    run(&mut s, "select.float", json!({"dx": 15, "dy": 0}));
    let (index, steps) = (s.active_index(), s.active().unwrap().history.past_len());
    run(&mut s, "document.before", json!({"x": 12, "y": 17}));
    run(&mut s, "document.openBefore", json!({}));
    let st = &s.documents()[index.unwrap()];
    assert!(st.floating.is_some());
    assert_eq!(st.history.past_len(), steps);
}

/// Purge Undo reports only what it gave back: the opened document's pixels stay for "before".
#[test]
fn purge_undo_does_not_count_the_pixels_before_keeps() {
    let mut s = painted();
    run(&mut s, "history.deleteSnapshot", json!({"snapshot": 0}));
    assert_eq!(run(&mut s, "edit.purge.undo", json!({}))["bytes"], 0);
    assert_eq!(aligned(&s, "purged"), SQUARE);
}

/// The Crop tool fits a canvas-sized artboard to its frame, so its white must not come back with a larger canvas.
#[test]
fn a_crop_cuts_the_canvas_artboard_of_before() {
    let mut s = crate::session();
    s.add_document(Document::new("board", Size::new(80, 60), ColorMode::Rgb, SampleType::U8), None);
    run(&mut s, "layer.new.artboard", json!({"rect": [0, 0, 80, 60]}));
    let doc = (*s.active().unwrap().doc).clone();
    s.add_document(doc, None);
    run(&mut s, "image.crop", json!({"x": 0, "y": 0, "width": 40, "height": 40}));
    run(&mut s, "image.canvasSize", json!({"width": 80, "height": 60, "anchor": "topLeft"}));
    let now = s.active().unwrap().doc.clone();
    for doc in [&*before(&s), &*now] {
        assert_eq!((alpha(doc, 20, 20), alpha(doc, 60, 20)), (1.0, 0.0));
    }
}

/// The file a smart object links to can change after the document was opened; "before" shows it as it was.
#[test]
fn a_changed_linked_file_leaves_before_as_opened() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("linked.png").to_string_lossy().into_owned();
    let write = |colour: Color| {
        let doc = Document::with_background("linked", Size::new(80, 60), ColorMode::Rgb, SampleType::U8, colour);
        std::fs::write(&path, photocraft_io::export(&doc, "png", &Default::default()).unwrap().bytes).unwrap();
    };
    write(Color::rgba(1.0, 0.0, 0.0, 1.0));
    let mut s = crate::session();
    s.add_document(Document::new("page", Size::new(80, 60), ColorMode::Rgb, SampleType::U8), None);
    run(&mut s, "file.placeLinked", json!({"path": path}));
    let doc = (*s.active().unwrap().doc).clone();
    s.add_document(doc, None);
    write(Color::rgba(0.0, 1.0, 0.0, 1.0));
    run(&mut s, "image.imageSize", json!({"width": 160, "height": 120}));
    assert_eq!(bounds(&s.active().unwrap().doc, GREEN), Rect::new(0, 0, 160, 120), "the document reads the file again");
    assert_eq!(bounds(&before(&s), RED), Rect::new(0, 0, 160, 120));
}

/// A late font redraws the opened document's own type layers, not those it only shares an id with.
#[test]
fn a_late_font_redraws_before_only_where_it_was_picked() {
    let mut s = crate::session();
    s.add_document(Document::new("page", Size::new(200, 100), ColorMode::Rgb, SampleType::U8), None);
    let id = photocraft_doc::LayerId(run(&mut s, "type.create", json!({"text": "Hello", "size": 24}))["layer"].as_u64().unwrap());
    let mut doc = (*s.active().unwrap().doc).clone();
    let Some(LayerContent::Text(t)) = doc.layer_mut(id).map(|l| &mut l.content) else { panic!("no type layer") };
    t.cache = None;
    s.add_document(doc, None);
    run(&mut s, "layer.new.layer", json!({}));
    run(&mut s, "history.deleteSnapshot", json!({"snapshot": 0}));
    let doc = s.active().unwrap().doc.id;
    let drawn = |s: &Session| matches!(&before(s).layer(id).unwrap().content, LayerContent::Text(t) if t.cache.is_some());
    s.refresh_type_layers(&[crate::TypeLayerRef { doc, layer: id, first_snapshot: false }]);
    assert!(!drawn(&s));
    s.refresh_type_layers(&[crate::TypeLayerRef { doc, layer: id, first_snapshot: true }]);
    assert!(drawn(&s));
}

/// A layer picked in the opened document is redrawn in the open one too when Undo has made them one again.
#[test]
fn a_late_font_redraws_the_open_document_that_is_the_opened_one_again() {
    let mut s = crate::session();
    s.add_document(Document::new("page", Size::new(200, 100), ColorMode::Rgb, SampleType::U8), None);
    let id = photocraft_doc::LayerId(run(&mut s, "type.create", json!({"text": "Hello", "size": 24}))["layer"].as_u64().unwrap());
    let mut doc = (*s.active().unwrap().doc).clone();
    let Some(LayerContent::Text(t)) = doc.layer_mut(id).map(|l| &mut l.content) else { panic!("no type layer") };
    t.cache = None;
    s.add_document(doc, None);
    run(&mut s, "history.deleteSnapshot", json!({"snapshot": 0}));
    run(&mut s, "layer.new.layer", json!({}));
    let picked = [crate::TypeLayerRef { doc: s.active().unwrap().doc.id, layer: id, first_snapshot: true }];
    assert!(s.undo());
    s.refresh_type_layers(&picked);
    let st = s.active().unwrap();
    assert!(matches!(&st.doc.layer(id).unwrap().content, LayerContent::Text(t) if t.cache.is_some()));
    assert!(Arc::ptr_eq(st.opened_document(), &st.doc));
}
