//! Canvas-wide pixels around artboards wherever they sit in the stack (#19313): inside an
//! ordinary group, as a smart object, and above or below a canvas-wide fill.

use craft::behavior::CanvasView;
use craft::behavior::kurbo::Point;
use craft::ui::canvas::Pasteboard;
use egui::{Rect, pos2};
use photocraft_color::Color;
use photocraft_doc::Fill;
use photocraft_engine::Session;

use super::*;

const AROUND: Point = Point::new(100.0, 100.0);
const ON_BOARD: Point = Point::new(250.0, 150.0);
const OUTSIDE: Point = Point::new(420.0, 320.0);

fn in_pasteboard(doc: &Document, point: Point) -> bool {
    let screen = Rect::from_min_max(pos2(-40.0, -40.0), pos2(440.0, 340.0));
    let view = CanvasView::new(screen, Point::new(200.0, 150.0), 1.0);
    let pages: Vec<_> = doc.artboards().into_iter().map(|(_, _, board)| PageFrame::new(doc_rect(board.rect))).collect();
    let point = view.to_screen(point);
    Pasteboard::quads(&view, &pages, &uncovered(doc)).iter().any(|quad| Rect::from_points(quad).contains(point))
}

/// A 400×300 transparent document with one 100×100 board at (200, 100).
fn board_doc() -> Document {
    board_doc_at(8)
}

fn board_doc_at(depth: u32) -> Document {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent", "depth": depth})).unwrap();
    session.execute("layer.new.artboard", json!({"rect": [200, 100, 100, 100]})).unwrap();
    let mut doc = (*session.active().unwrap().doc).clone();
    // The transparent document's own empty layer plays no part here.
    doc.layers.retain(is_artboard);
    doc
}

fn pixels(doc: &Document, rgba: [f32; 4]) -> Layer {
    let mut layer = Layer::raster("Pixels", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(doc.bounds(), &rgba);
    layer
}

fn fill() -> Layer {
    Layer::new("Fill", LayerContent::Fill(Fill::Solid(Color::rgb(0.0, 1.0, 0.0))))
}

#[test]
fn canvas_wide_pixels_in_an_ordinary_group_open_the_pasteboard() {
    let mut doc = board_doc();
    assert!(in_pasteboard(&doc, AROUND), "nothing outside the board yet");
    let red = pixels(&doc, [1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(Layer::group("Group", vec![Layer::group("Inner", vec![red])]));
    assert!(!in_pasteboard(&doc, AROUND), "grouped pixels show like a top-level pixel layer");
    assert!(!in_pasteboard(&doc, ON_BOARD));
    assert!(in_pasteboard(&doc, OUTSIDE), "the pasteboard past the canvas stays");

    doc.layers.last_mut().unwrap().visible = false;
    assert!(in_pasteboard(&doc, AROUND), "a hidden group leaves the pasteboard");
}

#[test]
fn a_canvas_wide_smart_object_opens_the_pasteboard() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    session.execute("select.all", json!({})).unwrap();
    session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    session.execute("select.deselect", json!({})).unwrap();
    session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    session.execute("layer.new.artboard", json!({"rect": [200, 100, 100, 100]})).unwrap();
    let doc = &session.active().unwrap().doc;
    assert!(doc.layers.iter().any(|l| matches!(l.content, LayerContent::Smart(_))));
    assert!(!in_pasteboard(doc, AROUND), "the smart object's pixels show around the board");
    assert!(!in_pasteboard(doc, ON_BOARD));
    assert!(in_pasteboard(doc, OUTSIDE));
}

#[test]
fn opaque_canvas_wide_pixels_above_a_fill_open_the_pasteboard() {
    let mut doc = board_doc();
    doc.layers.insert(0, fill());
    doc.layers.push(pixels(&doc, [1.0, 0.0, 0.0, 1.0]));
    assert!(!in_pasteboard(&doc, AROUND), "the opaque pixels hide the fill below them");
    assert!(!in_pasteboard(&doc, ON_BOARD));

    // The same pixels in a pass-through group hide it too.
    let mut grouped = board_doc();
    grouped.layers.insert(0, fill());
    let red = pixels(&grouped, [1.0, 0.0, 0.0, 1.0]);
    grouped.layers.push(Layer::group("Group", vec![red]));
    assert!(!in_pasteboard(&grouped, AROUND));

    // A fill above the pixels still keeps the pasteboard, also when both are grouped.
    let mut above = board_doc();
    let red = pixels(&above, [1.0, 0.0, 0.0, 1.0]);
    above.layers.push(red);
    above.layers.push(fill());
    assert!(in_pasteboard(&above, AROUND));
    let mut both = board_doc();
    let red = pixels(&both, [1.0, 0.0, 0.0, 1.0]);
    both.layers.push(Layer::group("Group", vec![red, fill()]));
    assert!(in_pasteboard(&both, AROUND), "the grouped fill covers the grouped pixels");
}

#[test]
fn pixels_that_let_a_fill_below_show_keep_the_pasteboard() {
    let base = || {
        let mut doc = board_doc();
        doc.layers.insert(0, fill());
        doc
    };

    let mut translucent = base();
    let mut red = pixels(&translucent, [1.0, 0.0, 0.0, 1.0]);
    red.opacity = 0.5;
    translucent.layers.push(red);
    assert!(in_pasteboard(&translucent, AROUND), "layer opacity lets the fill show");

    let mut thin = base();
    thin.layers.push(pixels(&thin, [1.0, 0.0, 0.0, 0.5]));
    assert!(in_pasteboard(&thin, AROUND), "partly transparent pixels let the fill show");

    let mut holed = base();
    let mut red = pixels(&holed, [1.0, 0.0, 0.0, 1.0]);
    red.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(10, 10, 20, 20), &[0.0; 4]);
    holed.layers.push(red);
    assert!(in_pasteboard(&holed, AROUND), "a hole in the pixels lets the fill show");

    let mut multiplied = base();
    let mut red = pixels(&multiplied, [1.0, 0.0, 0.0, 1.0]);
    red.blend = photocraft_color::BlendMode::Multiply;
    multiplied.layers.push(red);
    assert!(in_pasteboard(&multiplied, AROUND), "a Multiply layer shows the fill through its colour");

    let mut faded_group = base();
    let red = pixels(&faded_group, [1.0, 0.0, 0.0, 1.0]);
    let mut group = Layer::group("Group", vec![red]);
    group.opacity = 0.5;
    faded_group.layers.push(group);
    assert!(in_pasteboard(&faded_group, AROUND), "the group's opacity lets the fill show");
}

#[test]
fn opaque_pixels_hide_a_fill_below_at_every_depth() {
    for depth in [8, 16, 32] {
        let mut doc = board_doc_at(depth);
        doc.layers.insert(0, fill());
        doc.layers.push(pixels(&doc, [1.0, 0.0, 0.0, 1.0]));
        assert!(!in_pasteboard(&doc, AROUND), "{depth}-bit opaque pixels hide the fill");

        let mut thin = board_doc_at(depth);
        thin.layers.insert(0, fill());
        thin.layers.push(pixels(&thin, [1.0, 0.0, 0.0, 0.99]));
        assert!(in_pasteboard(&thin, AROUND), "{depth}-bit pixels at 99% alpha let the fill show");
    }
}

/// A fill that composites nothing (its group or itself at 0% opacity) doesn't cover the pixels
/// below it: they show around the board as the compositor draws them.
#[test]
fn a_fill_at_zero_opacity_leaves_the_pixels_below_it_open() {
    let mut grouped = board_doc();
    grouped.layers.push(pixels(&grouped, [1.0, 0.0, 0.0, 1.0]));
    let mut group = Layer::group("Group", vec![fill()]);
    group.opacity = 0.0;
    grouped.layers.push(group);
    assert!(!in_pasteboard(&grouped, AROUND), "a 0% group's fill hides nothing");
    assert!(!in_pasteboard(&grouped, ON_BOARD));

    let mut alone = board_doc();
    alone.layers.push(pixels(&alone, [1.0, 0.0, 0.0, 1.0]));
    let mut faded = fill();
    faded.opacity = 0.0;
    alone.layers.push(faded);
    assert!(!in_pasteboard(&alone, AROUND), "a 0% fill hides nothing");

    // At any opacity above 0 the fill still keeps the pasteboard.
    let mut faint = board_doc();
    faint.layers.push(pixels(&faint, [1.0, 0.0, 0.0, 1.0]));
    let mut group = Layer::group("Group", vec![fill()]);
    group.opacity = 0.01;
    faint.layers.push(group);
    assert!(in_pasteboard(&faint, AROUND), "a faint fill keeps the pasteboard");
}

/// Selecting another layer moves the document revision (and empties the per-revision pasteboard
/// query) but not the pixels: the opaque layer's whole tiles keep their cached opacity, so the
/// next pasteboard doesn't scan them again. One transparent pixel copies its tile, and that tile
/// alone is scanned and brings the pasteboard back.
#[test]
fn a_layer_selection_keeps_the_opacity_of_unchanged_tiles_cached() {
    let mut session = Session::new();
    // 600×600: four whole 256-pixel tiles inside the canvas and edge tiles the canvas cuts.
    session.execute("file.new", json!({"width": 600, "height": 600, "background": "transparent"})).unwrap();
    session.execute("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    // Opaque clouds: every tile holds its own pixels, as a photo's do.
    session.execute("filter.render.clouds", json!({"seed": 5})).unwrap();
    let pixels_id = session.active().unwrap().active_layer.unwrap();
    session.execute("layer.new.artboard", json!({"rect": [200, 100, 100, 100]})).unwrap();
    let st = session.active().unwrap();
    let fill_id = st.doc.layers.iter().find(|l| matches!(l.content, LayerContent::Fill(_))).unwrap().id;
    let tiles = |doc: &Document| -> Vec<(photocraft_geom::TileCoord, Arc<photocraft_raster::Tile>)> {
        let surface = doc.layer(pixels_id).unwrap().surface().unwrap();
        doc.bounds().tiles().filter(|c| doc.bounds().contains_rect(&c.rect())).map(|c| (c, surface.tile(c).unwrap().clone())).collect()
    };
    let format = st.doc.layer(pixels_id).unwrap().surface().unwrap().format();
    assert!(!in_pasteboard(&st.doc, AROUND), "the opaque pixels hide the fill below them");
    let first = tiles(&st.doc);
    assert_eq!(first.len(), 4);
    for (coord, tile) in &first {
        assert_eq!(opaque_tiles::cached(tile, &format), Some(true), "{coord:?} is cached after the first pasteboard");
    }

    for k in 0..4 {
        let revision = session.active().unwrap().revision;
        let id = if k % 2 == 0 { fill_id } else { pixels_id };
        session.execute("layer.select", json!({"layer": id.0})).unwrap();
        let st = session.active().unwrap();
        assert_ne!(st.revision, revision, "a layer selection moves the revision");
        let now = tiles(&st.doc);
        for ((coord, before), (_, after)) in first.iter().zip(&now) {
            assert!(Arc::ptr_eq(before, after), "{coord:?}: the selection leaves the tile alone");
            assert_eq!(opaque_tiles::cached(after, &format), Some(true), "{coord:?} stays cached");
        }
        assert!(!in_pasteboard(&st.doc, AROUND));
    }

    // One transparent pixel in the first tile: its tile is copied and scanned; the others stay.
    let mut doc = (*session.active().unwrap().doc).clone();
    doc.layer_mut(pixels_id).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(10, 10, 11, 11), &[0.0; 4]);
    assert!(in_pasteboard(&doc, AROUND), "the hole lets the fill show: the pasteboard is back");
    let holed = tiles(&doc);
    for ((coord, before), (_, after)) in first.iter().zip(&holed) {
        if coord.rect().contains(10, 10) {
            assert!(!Arc::ptr_eq(before, after), "the written tile is a new copy");
            assert_eq!(opaque_tiles::cached(after, &format), Some(false), "the holed tile is scanned");
            assert_eq!(opaque_tiles::cached(before, &format), Some(true), "the old tile keeps its entry");
        }
    }
}

/// A canvas-wide layer or group at 0% opacity composites nothing, so a visible Background still
/// shows around the board (#17309) as the compositor draws it.
#[test]
fn a_zero_opacity_canvas_wide_layer_leaves_the_background_open() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    session.execute("layer.new.artboard", json!({"rect": [200, 100, 100, 100]})).unwrap();
    let mut doc = (*session.active().unwrap().doc).clone();
    assert!(doc.background().is_some_and(|layer| layer.visible));
    assert!(!in_pasteboard(&doc, AROUND), "the Background shows around the board");

    let mut red = pixels(&doc, [1.0, 0.0, 0.0, 1.0]);
    red.opacity = 0.0;
    doc.layers.push(red);
    assert!(!in_pasteboard(&doc, AROUND), "a 0% pixel layer leaves the Background open");

    let mut group = Layer::group("Group", vec![fill()]);
    group.opacity = 0.0;
    doc.layers.push(group);
    assert!(!in_pasteboard(&doc, AROUND), "a 0% group leaves the Background open");
}
