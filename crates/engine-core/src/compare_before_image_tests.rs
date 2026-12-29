//! #28251: the "before" of a compare view is the document as opened, carried along with every canvas change, so an
//! unedited pixel sits at the same place in it and in the current image. The expected squares are the reference
//! application's measured ones, at a tenth of the size.

use std::sync::Arc;

use photocraft_algo::resample::Resample;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{
    Affine, Artboard, Color, Document, Effects, Fill, FillCache, FilterLayer, GradientStyle, Group, Knockout, Layer, LayerContent, LayerMask, PixelFormat,
    ShapeLayer, ShapeStroke, Size, SmartObject, SmartSource, StrokeAlign, TextLayer, VectorMask,
};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::ActionsExt;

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

/// A canvas change that runs in the background takes "before" along when it lands, and no edit of another document made
/// meanwhile does. Noise Image Size takes out of the current image goes from "before" too.
#[test]
fn a_canvas_change_in_the_background_moves_before_of_its_own_document() {
    for (id, p) in [
        ("image.imageSize", json!({"width": 40})),
        ("image.imageSize", json!({"width": 160, "resample": "preserveDetails", "noise": 60})),
        ("image.rotation.arbitrary", json!({"angle": 7})),
    ] {
        let open = || {
            let mut s = crate::session();
            s.add_document(picture(), None);
            s
        };
        let mut inline = open();
        run(&mut inline, id, p.clone());
        let mut s = open();
        let crate::jobs::Started::Job(job) = s.start(id, p.clone()).unwrap() else { panic!("{id} {p}: ran inline") };
        s.add_document(picture(), None);
        paint(&mut s);
        let other = before(&s);
        s.wait_job(job).unwrap();
        assert_eq!((other.size, before(&s).size), (Size::new(80, 60), Size::new(80, 60)), "{id} {p}: the other document stays");
        run(&mut s, "document.activate", json!({"document": 0}));
        let (now, was) = (s.active().unwrap().doc.clone(), before(&s));
        assert_eq!(was.size, now.size, "{id} {p}");
        let (now, was, straight) = (photocraft_compose::flatten(&now), photocraft_compose::flatten(&was), photocraft_compose::flatten(&before(&inline)));
        assert_eq!(was.px, straight.px, "{id} {p}: as without a job");
        if id == "image.imageSize" {
            assert!(was.px.iter().flatten().zip(now.px.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.01), "{p}: nothing was edited");
        }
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

/// What a copy over the own file holds is the document as it was written, whatever edit came after it.
#[test]
fn a_copy_over_the_own_file_records_the_canvas_that_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let own = dir.path().join("own.pcraft").to_string_lossy().into_owned();
    let mut s = painted();
    std::fs::write(&own, photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap()).unwrap();
    s.saved_to(own.clone());
    run(&mut s, "image.imageRotation.180", json!({}));
    let turned = aligned(&s, "turned");
    let written = s.active().unwrap().doc.canvas_state;
    run(&mut s, "file.saveACopy", json!({"path": own, "overwrite": true}));
    // The document is turned back after the file was written.
    run(&mut s, "image.imageRotation.180", json!({}));
    s.active_mut().unwrap().copied_to(&own, written);
    run(&mut s, "file.revert", json!({}));
    assert_eq!(aligned(&s, "the copy that was written"), turned);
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
    assert_eq!(now.iter().filter(|(c, t)| !Arc::ptr_eq(t, &was[*c])).count(), 1, "only the painted tile is held twice");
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

/// An action played as one history state keeps a turn that leaves the pixels as they were: the blank canvas is turned.
#[test]
fn an_action_in_one_history_state_turns_before_on_a_blank_canvas() {
    let mut s = crate::session();
    s.add_document(picture(), None);
    s.edit("Fill", |doc, _| {
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 80, 60), &[1.0; 4]);
        Ok(())
    })
    .unwrap();
    let turn = crate::actions_cmds::ActionStep::new("image.imageRotation.180", json!({}));
    s.actions_mut().list.push(crate::actions_cmds::Action::new("Turn", vec![turn])).unwrap();
    assert!(s.prefs().actions.create_single_history_state);
    run(&mut s, "actions.play", json!({"action": "Turn"}));
    assert_eq!(bounds(&before(&s), RED), Rect::new(50, 25, 70, 45));
    assert!(s.undo());
    assert_eq!(bounds(&before(&s), RED), SQUARE);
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

/// Bitmap takes whole pixels to its output resolution instead of smoothing them: "before" follows the conversion.
#[test]
fn a_bitmap_conversion_resamples_before_as_it_does_the_document() {
    let page = || {
        let mut doc = picture();
        let mut square = Surface::new(PixelFormat::RGBA8);
        square.fill_rect(Rect::new(51, 11, 71, 31), &GREEN);
        doc.layers.push(Layer::new("Square", LayerContent::Raster(square)));
        doc
    };
    let mut s = crate::session();
    s.add_document(page(), None);
    let dpi = s.active().unwrap().doc.resolution_dpi;
    run(&mut s, "image.mode.grayscale", json!({}));
    run(&mut s, "image.mode.bitmap", json!({"method": "threshold", "resolution": dpi * 0.5}));
    let was = before(&s);
    let resampled = |filter: Resample| {
        let mut doc = page();
        let Size { width, height } = was.size;
        crate::image_cmds::resample_doc(&mut doc, "image.mode.bitmap", width, height, filter).unwrap();
        photocraft_compose::flatten(&doc)
    };
    let shown = photocraft_compose::flatten(&was);
    assert!(shown.px == resampled(Resample::Nearest).px);
    assert!(shown.px != resampled(Resample::Bicubic).px, "the two differ at the layer's edge");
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

/// Past the render limit a fill too large to draw as pixels refuses "before": left to lay itself out, its gradient would
/// move with the canvas.
#[test]
fn a_gradient_too_large_to_draw_refuses_before() {
    let mut doc = Document::new("huge", Size::new(60_000, 60_000), ColorMode::Rgb, SampleType::U8);
    let mut fill = Fill::gradient(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], 0.0, 1.0, GradientStyle::Linear, false);
    if let Fill::Gradient { align, .. } = &mut fill {
        *align = false;
    }
    doc.layers.push(Layer::new("Gradient", LayerContent::Fill(fill)));
    let mut s = crate::session();
    s.add_document(doc, None);
    run(&mut s, "image.canvasSize", json!({"width": 60_100, "height": 60_000, "anchor": "topLeft"}));
    let refused = s.execute("document.before", json!({})).unwrap_err().to_string();
    assert!(refused.contains("too large to draw"), "{refused}");
}

/// A crop that only hid pixels leaves them in the opened image; a Perspective Crop whose corners reach back over them
/// shows them again, in "before" too.
#[test]
fn a_perspective_crop_reads_the_pixels_an_earlier_crop_only_hid() {
    let mut s = painted();
    run(&mut s, "image.crop", json!({"x": 20, "y": 5, "width": 60, "height": 50, "deleteCroppedPixels": false}));
    run(&mut s, "image.perspectiveCrop", json!({"corners": [[-20, 5], [50, 5], [50, 45], [-20, 45]], "width": 70, "height": 40}));
    aligned(&s, "perspective crop over hidden pixels");
}

/// A crop to a rectangle keeps a rectangle shape as a shape, drawn again for the new canvas: what an earlier crop hid of it
/// shows, in "before" too.
#[test]
fn a_perspective_crop_reads_the_part_of_a_shape_an_earlier_crop_hid() {
    let mut s = crate::session();
    s.add_document(Document::new("page", Size::new(80, 60), ColorMode::Rgb, SampleType::U8), None);
    run(&mut s, "shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 30], "fill": "#00ff00"}));
    let doc = (*s.active().unwrap().doc).clone();
    let mut s = crate::session();
    s.add_document(doc, None);
    run(&mut s, "image.crop", json!({"x": 20, "y": 5, "width": 60, "height": 50, "deleteCroppedPixels": false}));
    run(&mut s, "image.perspectiveCrop", json!({"corners": [[-20, 5], [50, 5], [50, 45], [-20, 45]], "width": 70, "height": 40}));
    let (now, was) = (photocraft_compose::flatten(&s.active().unwrap().doc), photocraft_compose::flatten(&before(&s)));
    assert!(now.px.iter().any(|p| p[3] > 0.5), "the current image shows the shape");
    assert_eq!(now.px.len(), was.px.len());
    for (i, (a, b)) in now.px.iter().zip(&was.px).enumerate() {
        assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02), "{},{}: {a:?} against {b:?}", i % 70, i / 70);
    }
}

/// A turned crop drops the guides, and so does its "before"; a rotation turns them, and so does its "before".
#[test]
fn before_has_the_guides_the_current_image_has() {
    for (id, p, kept) in
        [("image.crop", json!({"x": 5, "y": 5, "width": 60, "height": 50, "angle": 12}), false), ("image.rotation.arbitrary", json!({"angle": 20}), true)]
    {
        let mut doc = picture();
        doc.guides.vertical.push(20.0);
        doc.guides.horizontal.push(30.0);
        let mut s = crate::session();
        s.add_document(doc, None);
        run(&mut s, id, p);
        let now = s.active().unwrap().doc.guides.clone();
        assert_eq!(now.vertical.is_empty() && now.horizontal.is_empty(), !kept, "{id}");
        assert_eq!(before(&s).guides, now, "{id}");
    }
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
    let pixels_of = |at: Rect| {
        let mut surface = Surface::new(PixelFormat::RGBA8);
        surface.fill_rect(at, &GREEN);
        surface
    };
    let raster = |at: Rect| Layer::new("Pixels", LayerContent::Raster(pixels_of(at)));
    let fill = || Layer::new("Fill", LayerContent::Fill(Fill::Solid(Color::WHITE)));
    let path = || Some(VectorMask::new(photocraft_vector::shapes::rect(40.0, 10.0, 60.0, 30.0)));
    // Across the right edge of the canvas.
    let wide = || Some(VectorMask::new(photocraft_vector::shapes::rect(40.0, 10.0, 70.0, 30.0)));
    let soft = || Some(VectorMask { feather: 4.0, ..VectorMask::new(photocraft_vector::shapes::rect(40.0, 10.0, 70.0, 30.0)) });
    let pixels = || {
        let mut mask = LayerMask::reveal_all();
        mask.surface.fill_rect(Rect::new(0, 0, 50, 60), &[0.5]);
        Some(mask)
    };
    let half = || pixels().map(|mask| LayerMask { density: 0.5, ..mask });
    let feathered = || pixels().map(|mask| LayerMask { feather: 6.0, ..mask });
    // Its vector mask hides its effects instead of shaping them.
    let hiding = |mut layer: Layer| {
        layer.advanced.vector_mask_hides_effects = true;
        layer
    };
    let outside = Rect::new(82, 20, 98, 40);
    let across = Rect::new(30, 20, 98, 40);
    let shape = Layer::new(
        "Shape",
        LayerContent::Shape(ShapeLayer {
            path: photocraft_vector::shapes::rect(60.0, 10.0, 60.0, 30.0),
            fill: Some(Fill::Solid(Color::rgba(0.0, 1.0, 0.0, 1.0))),
            ..ShapeLayer::default()
        }),
    );
    let text = Layer::new("Type", LayerContent::Text(TextLayer { cache: Some(pixels_of(across)), ..TextLayer::default() }));
    let smart = Layer::new(
        "Smart",
        LayerContent::Smart(SmartObject::new(
            SmartSource::Embedded { file_name: "inside.png".into(), bytes: Arc::new(Vec::new()) },
            Affine::IDENTITY,
            Some(pixels_of(across)),
        )),
    );
    let group = |effects: Effects| {
        let children = vec![raster(Rect::new(30, 20, 70, 40))];
        let group = Group { children, expanded: true, artboard: None, frame_stroke: None };
        Layer { effects, ..Layer::new("Group", LayerContent::Group(group)) }
    };
    let board = || {
        let group = Group {
            children: vec![raster(Rect::new(30, 20, 50, 40))],
            expanded: true,
            artboard: Some(Artboard::new(Rect::new(0, 0, 100, 60))),
            frame_stroke: None,
        };
        Layer::new("Board", LayerContent::Group(group))
    };
    let cases = [
        ("a shadow from outside", Layer { effects: shadow.clone(), ..raster(outside) }),
        ("pixels across the edge", raster(across)),
        ("a shape across the edge", shape),
        ("type across the edge", text),
        ("a smart object across the edge", smart),
        ("a group with a shadow", group(to_the_right.clone())),
        ("an artboard past the canvas", board()),
        ("a vector mask", Layer { vector_mask: path(), ..raster(across) }),
        ("a vector mask and a shadow", Layer { vector_mask: path(), effects: shadow.clone(), ..raster(across) }),
        ("both masks", Layer { vector_mask: path(), mask: pixels(), ..raster(across) }),
        ("both masks and a shadow thrown out", Layer { vector_mask: path(), mask: pixels(), effects: to_the_right.clone(), ..raster(across) }),
        ("both masks and a shadow from outside", Layer { vector_mask: wide(), mask: pixels(), effects: shadow.clone(), ..raster(outside) }),
        ("a soft vector mask and a half dense pixel mask", Layer { vector_mask: soft(), mask: half(), ..raster(across) }),
        (
            "a soft vector mask, a half dense pixel mask and a shadow thrown out",
            Layer { vector_mask: soft(), mask: half(), effects: to_the_right.clone(), ..raster(across) },
        ),
        ("a feathered pixel mask and a soft vector mask", Layer { vector_mask: soft(), mask: feathered(), ..raster(across) }),
        ("a fill with a shadow", Layer { effects: to_the_right.clone(), ..fill() }),
        ("a fill with a pixel mask and a shadow", Layer { mask: pixels(), effects: to_the_right.clone(), ..fill() }),
        (
            "a soft vector mask that hides a shadow thrown out, and a pixel mask",
            hiding(Layer { vector_mask: soft(), mask: pixels(), effects: to_the_right.clone(), ..raster(across) }),
        ),
        (
            "a soft vector mask that hides a shadow from outside, and a pixel mask",
            hiding(Layer { vector_mask: soft(), mask: pixels(), effects: shadow.clone(), ..raster(outside) }),
        ),
        ("a fill with a vector mask", Layer { vector_mask: path(), ..fill() }),
        ("a fill with both masks", Layer { vector_mask: path(), mask: pixels(), ..fill() }),
        ("a fill with a vector mask across the edge and a half dense pixel mask", Layer { vector_mask: wide(), mask: half(), ..fill() }),
        ("a fill with a vector mask across the edge and a feathered pixel mask", Layer { vector_mask: wide(), mask: feathered(), ..fill() }),
        ("a fill with both masks and a shadow", Layer { vector_mask: wide(), mask: pixels(), effects: to_the_right, ..fill() }),
    ];
    for (what, layer) in cases {
        let mut doc = Document::new("page", Size::new(80, 60), ColorMode::Rgb, SampleType::U8);
        doc.layers.push(layer);
        crate::canvas_geom::refresh(&mut doc, crate::canvas_geom::Refresh::Shapes);
        added_area_stays_transparent(what, doc, 0);
    }
}

/// A document can be added with a selection: it is not part of its picture.
#[test]
fn the_opened_selection_is_not_in_the_opened_before() {
    let mut s = painted();
    run(&mut s, "select.all", json!({}));
    let selected = s.active().unwrap().doc.as_ref().clone();
    assert!(selected.selection.is_some());
    s.add_document(selected, None);
    run(&mut s, "document.openBefore", json!({}));
    assert!(s.active().unwrap().doc.selection.is_none());
}

/// A layer that knocks out to the Background still does in "before", where that is a layer with transparent area and the
/// knockout layer itself, whose masks can't take the canvas edge, is in a group.
#[test]
fn a_knockout_still_shows_the_background_in_before() {
    let shadow = json!({"distance": 30, "size": 4, "angle": 0, "useGlobalLight": false, "opacity": 100});
    let shadow = Effects { items: vec![crate::layer_style::effect_from_params("dropShadow", &shadow).unwrap()], enabled: true, ..Effects::default() };
    let hole = Rect::new(20, 20, 60, 40);
    for knockout in [Knockout::Shallow, Knockout::Deep] {
        let mut doc = Document::with_background("page", Size::new(80, 60), ColorMode::Rgb, SampleType::U8, Color::rgba(1.0, 0.0, 0.0, 1.0));
        let pixels = |at: Rect| {
            let mut layer = Layer::raster("Pixels", PixelFormat::RGBA8);
            layer.surface_mut().unwrap().fill_rect(at, &GREEN);
            layer
        };
        doc.layers.push(pixels(doc.bounds()));
        let mut top = Layer {
            vector_mask: Some(VectorMask { feather: 2.0, ..VectorMask::new(photocraft_vector::shapes::rect(10.0, 10.0, 60.0, 40.0)) }),
            mask: Some(LayerMask::reveal_all()),
            effects: shadow.clone(),
            fill_opacity: 0.0,
            ..pixels(hole)
        };
        top.advanced.vector_mask_hides_effects = true;
        top.advanced.knockout = knockout;
        doc.layers.push(top);
        let centre = |doc: &Document| photocraft_compose::render(doc, Rect::from_xywh(40, 30, 1, 1)).px[0];
        let red = |p: [f32; 4]| p[0] > 0.9 && p[1] < 0.1;
        assert!(red(centre(&doc)), "{knockout:?}: the opened image shows the Background through both layers");
        let mut s = crate::session();
        s.add_document(doc, None);
        // The second change starts from what the first one made.
        for width in [100, 120] {
            run(&mut s, "image.canvasSize", json!({"width": width, "height": 60, "anchor": "topLeft"}));
            let was = before(&s);
            assert!(red(centre(&was)), "{knockout:?}, {width} wide: {:?}", centre(&was));
            assert_eq!(alpha(&was, 90, 30), 0.0, "{knockout:?}, {width} wide: the added area");
            run(&mut s, "document.openBefore", json!({}));
            let copy = s.active().unwrap().doc.clone();
            assert!(red(centre(&copy)), "{knockout:?}, {width} wide, opened: {:?}", centre(&copy));
            assert_eq!(alpha(&copy, 90, 30), 0.0, "{knockout:?}, {width} wide, opened: the added area");
            run(&mut s, "document.activate", json!({"document": 0}));
        }
        // It merges the layers.
        run(&mut s, "image.perspectiveCrop", json!({"corners": [[2, 2], [78, 0], [80, 60], [0, 58]], "width": 80, "height": 60}));
        let was = before(&s);
        assert!(red(centre(&was)), "{knockout:?}, after a Perspective Crop: {:?}", centre(&was));
    }
}

/// A layer whose masks can't take the canvas edge blends in "before" with what it blends with in the opened image: the base
/// it is clipped to, the layers clipped to it, and what is beneath its group where it knocks out to that.
#[test]
fn a_layer_no_mask_of_which_takes_the_canvas_edge_blends_as_opened() {
    let shadow = json!({"distance": 30, "size": 4, "angle": 180, "useGlobalLight": false, "opacity": 100});
    let shadow = Effects { items: vec![crate::layer_style::effect_from_params("dropShadow", &shadow).unwrap()], enabled: true, ..Effects::default() };
    let pixels = |at: Rect, colour: [f32; 4]| {
        let mut layer = Layer::raster("Pixels", PixelFormat::RGBA8);
        layer.surface_mut().unwrap().fill_rect(at, &colour);
        layer
    };
    let wide = Rect::new(5, 5, 98, 55);
    // Its soft vector mask hides its shadow, and its pixel mask shapes it.
    let soft = |colour: [f32; 4]| {
        let mut layer = Layer {
            vector_mask: Some(VectorMask { feather: 4.0, ..VectorMask::new(photocraft_vector::shapes::rect(20.0, 10.0, 90.0, 40.0)) }),
            mask: Some(LayerMask::reveal_all()),
            effects: shadow.clone(),
            ..pixels(Rect::new(20, 20, 65, 40), colour)
        };
        layer.advanced.vector_mask_hides_effects = true;
        layer
    };
    let clipped = |layer: Layer| Layer { clipped: true, blend: photocraft_color::BlendMode::Multiply, ..layer };
    let mut hole = Layer { fill_opacity: 0.0, ..soft(GREEN) };
    hole.advanced.knockout = Knockout::Shallow;
    let cases = [
        ("clipped to a base", vec![pixels(wide, GREEN), clipped(soft(RED))]),
        ("a base with a layer clipped to it", vec![soft(GREEN), clipped(pixels(wide, RED))]),
        ("a knockout in a group", vec![pixels(wide, RED), Layer::group("Group", vec![pixels(wide, GREEN), hole])]),
    ];
    for (what, layers) in cases {
        let mut doc = Document::new("page", Size::new(80, 60), ColorMode::Rgb, SampleType::U8);
        doc.layers.extend(layers);
        added_area_stays_transparent(what, doc, 0);
    }
}

/// Makes the canvas of `doc`, 80 x 60, 100 wide: its "before" shows nothing in the added area and what the opened image
/// showed in the rest, but for the `inset` columns at its right edge: a filter takes what lies beyond an edge from the
/// canvas, which is a different one. A CMYK document keeps its inks too.
fn added_area_stays_transparent(what: &str, doc: Document, inset: usize) {
    let opened = photocraft_compose::flatten(&doc);
    assert!(opened.px.iter().any(|p| p[3] > 0.2), "{what}: the opened image shows it");
    let inks = |doc: &Document| {
        let area = Rect::new(0, 0, 80, 60);
        let mut samples = Vec::new();
        photocraft_compose::composite_to_surface(doc, area, doc.pixel_format(), None).read_region_into(area, &mut samples);
        samples
    };
    let opened_inks = (doc.mode == ColorMode::Cmyk).then(|| inks(&doc));
    let mut s = crate::session();
    s.add_document(doc, None);
    run(&mut s, "image.canvasSize", json!({"width": 100, "height": 60, "anchor": "topLeft"}));
    if let Some(opened) = opened_inks {
        for (i, (a, b)) in inks(&before(&s)).iter().zip(&opened).enumerate() {
            assert!((a - b).abs() < 0.01, "{what}: sample {i} is {a}, opened as {b}");
        }
    }
    let was = photocraft_compose::flatten(&before(&s));
    for (i, pixel) in was.px.iter().enumerate() {
        let (x, y) = (i % 100, i / 100);
        if x >= 80 {
            assert_eq!(pixel[3], 0.0, "{what}: {x},{y} was added");
        } else if x < 80 - inset {
            let from = opened.px[y * 80 + x];
            assert!(pixel.iter().zip(&from).all(|(a, b)| (a - b).abs() < 0.01), "{what}: {x},{y} is {pixel:?}, opened as {from:?}");
        }
    }
}

/// A filter layer filters what is beneath it over the whole canvas, and a frame's stroke is drawn over it, whatever masks
/// the frame has: neither is in the area a canvas change adds, in "before".
#[test]
fn a_filter_layer_and_a_frame_stroke_end_at_the_opened_canvas() {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    surface.fill_rect(Rect::new(50, 10, 80, 50), &GREEN);
    let pixels = || Layer::new("Pixels", LayerContent::Raster(surface.clone()));
    let blur = Layer::new("Blur", LayerContent::Filter(FilterLayer { command: "filter.blur.gaussianBlur".into(), params: json!({"radius": 2}) }));
    let stroke = ShapeStroke { width: 4.0, align: StrokeAlign::Outside, paint: Fill::Solid(Color::rgba(0.0, 0.0, 1.0, 1.0)), ..ShapeStroke::default() };
    let group = Group { children: vec![pixels()], expanded: true, artboard: None, frame_stroke: Some(stroke) };
    // The path of the frame crosses the right edge of the canvas.
    let frame = Layer {
        vector_mask: Some(VectorMask::new(photocraft_vector::shapes::rect(50.0, 10.0, 50.0, 40.0))),
        ..Layer::new("Frame", LayerContent::Group(group))
    };
    // The session installs the renderer of the filter layers; without it `flatten` draws the blur as nothing.
    let _session = crate::session();
    for (what, layers, inset) in [("a blur", vec![pixels(), blur], 10), ("a frame with a stroke", vec![frame], 0)] {
        let mut doc = Document::new("page", Size::new(80, 60), ColorMode::Rgb, SampleType::U8);
        doc.layers.extend(layers);
        // What the current image shows there, as nothing hides it: the case is one.
        let mut grown = doc.clone();
        grown.size = Size::new(100, 60);
        assert!(photocraft_compose::flatten(&grown).px.iter().enumerate().any(|(i, p)| i % 100 >= 80 && p[3] > 0.0), "{what}: the larger canvas shows it");
        added_area_stays_transparent(what, doc, inset);
    }
}

/// A gradient is laid out in the canvas, or in what its masks show of it: neither changes inside the opened canvas when
/// the canvas grows, and the area it gains stays empty.
#[test]
fn a_gradient_keeps_its_layout_when_the_canvas_grows() {
    let shadow = json!({"distance": 8, "size": 4, "angle": 180, "useGlobalLight": false, "opacity": 100});
    let shadow = Effects { items: vec![crate::layer_style::effect_from_params("dropShadow", &shadow).unwrap()], enabled: true, ..Effects::default() };
    // Black ink only, which a trip through RGB would turn into all four.
    let ink = |c: [f32; 4]| Color { mode: ColorMode::Cmyk, c, alpha: 1.0 };
    let gradient_of = |from: Color, to: Color, align: bool, dithered: bool| {
        let mut fill = Fill::gradient(vec![(0.0, from), (1.0, to)], 0.0, 1.0, GradientStyle::Linear, false);
        if let Fill::Gradient { align: a, dither, .. } = &mut fill {
            (*a, *dither) = (align, dithered);
        }
        Layer::new("Gradient", LayerContent::Fill(fill))
    };
    let gradient = |align: bool| gradient_of(Color::BLACK, Color::rgba(0.0, 1.0, 0.0, 1.0), align, false);
    // A hide-all mask that shows the middle of the canvas only.
    let painted = |density: f32, feather: f32| {
        let mut mask = LayerMask::hide_all();
        mask.surface.fill_rect(Rect::new(10, 10, 70, 50), &[1.0]);
        Some(LayerMask { density, feather, ..mask })
    };
    let across = || Some(VectorMask::new(photocraft_vector::shapes::rect(20.0, 5.0, 80.0, 50.0)));
    let cases = [
        ("a gradient", ColorMode::Rgb, gradient(true)),
        ("a gradient not aligned with the layer", ColorMode::Rgb, gradient(false)),
        ("a gradient with a feathered mask and a shadow", ColorMode::Rgb, Layer { mask: painted(1.0, 6.0), effects: shadow.clone(), ..gradient(true) }),
        ("a gradient with a half dense mask and a shadow", ColorMode::Rgb, Layer { mask: painted(0.5, 0.0), effects: shadow, ..gradient(true) }),
        ("a gradient with a feathered mask and a vector mask", ColorMode::Rgb, Layer { mask: painted(1.0, 6.0), vector_mask: across(), ..gradient(true) }),
        ("a gradient with a half dense mask and a vector mask", ColorMode::Rgb, Layer { mask: painted(0.5, 0.0), vector_mask: across(), ..gradient(true) }),
        ("a dithered gradient", ColorMode::Rgb, gradient_of(Color::BLACK, Color::rgb(0.0, 0.1, 0.0), true, true)),
        ("a CMYK gradient", ColorMode::Cmyk, gradient_of(ink([0.0, 0.0, 0.0, 1.0]), ink([0.0, 0.0, 0.0, 0.2]), true, false)),
    ];
    for (what, mode, layer) in cases {
        let mut doc = Document::new("page", Size::new(80, 60), mode, SampleType::U8);
        doc.layers.push(layer);
        added_area_stays_transparent(what, doc, 0);
    }
}

/// A gradient of a CMYK document mixes the inks of its stops, in "before" as in the opened image, also on a canvas so wide
/// that it is drawn in several columns, and with the document's own profile.
#[test]
fn a_cmyk_gradient_keeps_its_ink_mix_when_the_canvas_grows() {
    let ink = |c: [f32; 4]| Color { mode: ColorMode::Cmyk, c, alpha: 1.0 };
    let stops = vec![(0.0, ink([1.0, 0.0, 0.0, 0.0])), (1.0, ink([0.0, 0.0, 1.0, 0.0]))];
    let profile = craft_cms::Builtin::CoatedFogra39.profile().to_bytes();
    for (width, height, icc) in [(80, 60, None), (40_000, 2, None), (80, 60, Some(profile))] {
        let mut doc = Document::new("page", Size::new(width, height), ColorMode::Cmyk, SampleType::U8);
        doc.icc_profile = icc;
        doc.layers.push(Layer::new("Gradient", LayerContent::Fill(Fill::gradient(stops.clone(), 0.0, 1.0, GradientStyle::Linear, false))));
        let opened = photocraft_compose::flatten(&doc);
        let mut s = crate::session();
        s.add_document(doc, None);
        run(&mut s, "image.canvasSize", json!({"width": width + 20, "height": height, "anchor": "topLeft"}));
        let was = photocraft_compose::flatten(&before(&s));
        for x in 0..width as usize {
            let (from, to) = (opened.px[x], was.px[x]);
            assert!(from.iter().zip(to).all(|(a, b)| (a - b).abs() < 0.01), "{width} wide: column {x} is {to:?}, opened as {from:?}");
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

/// The opened image shows the pixels the file stored for a fill, so "before" does on any canvas.
#[test]
fn a_larger_canvas_keeps_the_stored_pixels_of_a_fill() {
    let mut doc = Document::new("page", Size::new(80, 60), ColorMode::Rgb, SampleType::U8);
    let fill = Fill::Solid(Color::WHITE);
    let mut layer = Layer::new("Fill", LayerContent::Fill(fill.clone()));
    let mut surface = Surface::new(PixelFormat::RGBA8);
    surface.fill_rect(doc.bounds(), &GREEN);
    layer.fill_cache = Some(FillCache { fill, surface });
    doc.layers.push(layer);
    let opened = doc.bounds();
    let mut s = crate::session();
    s.add_document(doc, None);
    run(&mut s, "image.canvasSize", json!({"width": 100, "height": 70, "anchor": "topLeft"}));
    let was = before(&s);
    assert_eq!((bounds(&was, GREEN), alpha(&was, 90, 10)), (opened, 0.0));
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

/// Once the history dropped the state of the opened image, only the kept copy holds its pixels: it is released instead of
/// costing the undo states that fit, and `document.before` says it is gone.
#[test]
fn the_opened_image_is_released_before_it_costs_an_undo_state() {
    let mut s = crate::session();
    s.add_document(Document::with_background("wide", Size::new(1200, 40), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
    // No first snapshot (History Options), which would hold the opened pixels too.
    s.active_mut().unwrap().snapshots_mut().clear();
    for colour in [RED, GREEN, [0.0, 0.0, 1.0, 1.0]] {
        s.edit("Fill", |doc, _| {
            let all = doc.bounds();
            doc.layers[0].surface_mut().unwrap().fill_rect(all, &colour);
            Ok(())
        })
        .unwrap();
    }
    let st = s.active_mut().unwrap();
    let full = st.memory_bytes();
    // The current picture and three states, each with a picture of its own; the opened image is the first state's.
    assert_eq!(st.trim_history(), 0, "no limit yet");
    assert!(st.before_image().is_ok());
    st.history.max_bytes = full / 4 * 3;
    assert_eq!(st.trim_history(), 1, "only the state of the opened image went");
    assert!(st.memory_bytes() <= st.history.max_bytes, "within the limit");
    assert!(st.before_image().is_err(), "the opened image is gone");
    assert!(s.execute("document.before", json!({})).is_err());
    assert!(s.execute("document.openBefore", json!({})).is_err());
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
    assert!(st.opened_document().is_some_and(|opened| Arc::ptr_eq(opened, &st.doc)));
}
