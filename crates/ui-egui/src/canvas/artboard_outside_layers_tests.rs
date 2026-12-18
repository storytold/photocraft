use craft::behavior::CanvasView;
use craft::behavior::kurbo::Point;
use craft::ui::canvas::Pasteboard;
use egui::{Rect, pos2};
use photocraft_color::Color;
use photocraft_doc::{Affine, Fill, SmartObject, SmartSource};
use photocraft_engine::Session;
use photocraft_geom::Rect as PixelRect;
use photocraft_raster::Surface;

use super::*;

fn in_pasteboard(doc: &Document, point: Point) -> bool {
    let screen = Rect::from_min_max(pos2(-40.0, -40.0), pos2(440.0, 340.0));
    let view = CanvasView::new(screen, Point::new(200.0, 150.0), 1.0);
    let pages: Vec<_> = doc.artboards().into_iter().map(|(_, _, board)| PageFrame::new(doc_rect(board.rect))).collect();
    let point = view.to_screen(point);
    Pasteboard::quads(&view, &pages, &uncovered(doc)).iter().any(|quad| Rect::from_points(quad).contains(point))
}

fn fill_square(session: &mut Session, x: i32, y: i32, color: &str) {
    session.execute("select.rect", json!({"x": x, "y": y, "width": 100, "height": 100})).unwrap();
    session.execute("edit.fill", json!({"color": color})).unwrap();
    session.execute("select.deselect", json!({})).unwrap();
}

#[test]
fn layer_from_background_stays_visible_around_the_artboard() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let background = session.active().unwrap().doc.background().unwrap().id;
    fill_square(&mut session, 50, 50, "#ff0000");
    session.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    fill_square(&mut session, 200, 100, "#0000ff");
    session.execute("layer.new.artboardFromLayers", json!({})).unwrap();
    let around = Point::new(100.0, 100.0);
    let on_board = Point::new(250.0, 150.0);
    let outside = Point::new(420.0, 320.0);
    assert!(!in_pasteboard(&session.active().unwrap().doc, around), "the original Background is visible");

    session.execute("layer.new.layerFromBackground", json!({})).unwrap();
    let doc = &session.active().unwrap().doc;
    assert_ne!(doc.layers[0].id, background, "the converted layer is a different layer");
    assert_eq!(doc.layers[0].name, "Layer 0");
    assert!(doc.background().is_none());
    assert!(!in_pasteboard(doc, around), "the converted pixel layer remains visible around the board");
    assert!(!in_pasteboard(doc, on_board));
    assert!(in_pasteboard(doc, outside));
    assert_eq!(photocraft_compose::render(doc, PixelRect::new(100, 100, 101, 101)).px[0], [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(photocraft_compose::render(doc, PixelRect::new(250, 150, 251, 151)).px[0], [0.0, 0.0, 1.0, 1.0]);

    let converted = session.active().unwrap().doc.layers[0].id;
    session.execute("layer.setProps", json!({"layer": converted.0, "visible": false})).unwrap();
    assert!(in_pasteboard(&session.active().unwrap().doc, around), "hiding the layer restores the pasteboard");
}

#[test]
fn a_canvas_wide_fill_keeps_the_pasteboard_over_canvas_wide_pixels() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    session.execute("layer.new.artboard", json!({"rect": [200, 100, 200, 200]})).unwrap();
    let mut doc = (*session.active().unwrap().doc).clone();
    let mut pixels = Layer::raster("Pixels", doc.pixel_format());
    pixels.surface_mut().unwrap().fill_rect(doc.bounds(), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(pixels);
    let around = Point::new(100.0, 100.0);
    assert!(!in_pasteboard(&doc, around), "bounded pixels alone open the canvas");

    let fill = Layer::new("Fill", LayerContent::Fill(Fill::Solid(Color::rgb(0.0, 1.0, 0.0))));
    doc.layers.push(fill);
    assert!(in_pasteboard(&doc, around), "the canvas-wide fill keeps the pasteboard");
    assert!(!in_pasteboard(&doc, Point::new(250.0, 150.0)), "the board remains visible");

    doc.layers.last_mut().unwrap().visible = false;
    assert!(!in_pasteboard(&doc, around), "a hidden fill leaves the raster visible");
}

#[test]
fn an_adjustment_layer_leaves_the_view_as_it_is() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    session.execute("layer.new.artboard", json!({"rect": [200, 100, 200, 200]})).unwrap();
    let mut doc = (*session.active().unwrap().doc).clone();
    doc.layers.push(Layer::new("Invert", LayerContent::Adjustment(photocraft_doc::Adjustment::Invert)));
    let around = Point::new(100.0, 100.0);
    assert!(!in_pasteboard(&doc, around), "the Background stays open under the adjustment");

    doc.background_mut().unwrap().visible = false;
    assert!(in_pasteboard(&doc, around), "the adjustment alone does not open the canvas");
}

#[test]
fn grouped_full_canvas_pixels_and_smart_objects_open_the_canvas() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    session.execute("layer.new.artboard", json!({"rect": [200, 100, 200, 200]})).unwrap();
    let base_doc = (*session.active().unwrap().doc).clone();
    assert_eq!(base_doc.bounds(), PixelRect::new(0, 0, 400, 300));
    let around = Point::new(100.0, 100.0);

    let mut pixels = Layer::raster("Pixels", base_doc.pixel_format());
    pixels.surface_mut().unwrap().fill_rect(base_doc.bounds(), &[1.0, 0.0, 0.0, 1.0]);

    let mut grouped = base_doc.clone();
    grouped.layers.push(Layer::group("Grouped Pixels", vec![pixels.clone()]));
    assert!(!in_pasteboard(&grouped, around), "full-canvas pixels inside an ordinary group open the canvas");

    let mut nested = base_doc.clone();
    nested.layers.push(Layer::group("Outer", vec![Layer::group("Inner", vec![pixels])]));
    assert!(!in_pasteboard(&nested, around), "nested ordinary groups preserve canvas-wide pixel visibility");

    let mut top = Layer::raster("Top", base_doc.pixel_format());
    top.surface_mut().unwrap().fill_rect(PixelRect::new(0, 0, 400, 150), &[1.0, 0.0, 0.0, 1.0]);
    let mut bottom = Layer::raster("Bottom", base_doc.pixel_format());
    bottom.surface_mut().unwrap().fill_rect(PixelRect::new(0, 150, 400, 300), &[0.0, 0.0, 1.0, 1.0]);
    let mut tiled_group = base_doc.clone();
    tiled_group.layers.push(Layer::group("Combined", vec![top, bottom]));
    assert!(!in_pasteboard(&tiled_group, around), "group children together spanning the canvas open the canvas");

    let mut q1 = Layer::raster("TopLeft", base_doc.pixel_format());
    q1.surface_mut().unwrap().fill_rect(PixelRect::new(0, 0, 200, 150), &[1.0, 0.0, 0.0, 1.0]);
    let mut q4 = Layer::raster("BottomRight", base_doc.pixel_format());
    q4.surface_mut().unwrap().fill_rect(PixelRect::new(200, 150, 400, 300), &[0.0, 0.0, 1.0, 1.0]);
    let mut diagonal_group = base_doc.clone();
    diagonal_group.layers.push(Layer::group("Diagonal", vec![q1, q4]));
    assert!(!in_pasteboard(&diagonal_group, around), "painted top-left quadrant stays uncovered");
    assert!(in_pasteboard(&diagonal_group, Point::new(300.0, 75.0)), "empty top-right quadrant stays pasteboard");
    assert!(in_pasteboard(&diagonal_group, Point::new(100.0, 225.0)), "empty bottom-left quadrant stays pasteboard");

    let mut cache = Surface::new(base_doc.pixel_format());
    cache.fill_rect(base_doc.bounds(), &[0.2, 0.6, 0.9, 1.0]);
    let smart = SmartObject::new(SmartSource::Embedded { file_name: "backdrop.png".into(), bytes: Arc::new(Vec::new()) }, Affine::IDENTITY, Some(cache));
    let mut smart_doc = base_doc;
    smart_doc.layers.push(Layer::new("Backdrop", LayerContent::Smart(smart)));
    assert!(!in_pasteboard(&smart_doc, around), "a canvas-wide smart object opens the canvas");
}

#[test]
fn stacking_order_decides_between_fill_and_full_canvas_pixels() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    session.execute("layer.new.artboard", json!({"rect": [200, 100, 200, 200]})).unwrap();
    let base_doc = (*session.active().unwrap().doc).clone();
    let around = Point::new(100.0, 100.0);

    let fill = Layer::new("Fill", LayerContent::Fill(Fill::Solid(Color::rgb(0.0, 1.0, 0.0))));
    let mut pixels = Layer::raster("Pixels", base_doc.pixel_format());
    pixels.surface_mut().unwrap().fill_rect(base_doc.bounds(), &[1.0, 0.0, 0.0, 1.0]);

    let mut pixels_above_fill = base_doc.clone();
    pixels_above_fill.layers.push(fill.clone());
    pixels_above_fill.layers.push(pixels.clone());
    assert!(!in_pasteboard(&pixels_above_fill, around), "opaque full-canvas pixels above a fill stay visible");

    let mut group_above_fill = base_doc.clone();
    group_above_fill.layers.push(fill.clone());
    group_above_fill.layers.push(Layer::group("Pixels", vec![pixels.clone()]));
    assert!(!in_pasteboard(&group_above_fill, around), "grouped pixels above a fill stay visible");

    let mut in_group_pixels_on_top = base_doc.clone();
    in_group_pixels_on_top.layers.push(Layer::group("Stacked", vec![fill.clone(), pixels.clone()]));
    assert!(!in_pasteboard(&in_group_pixels_on_top, around), "pixels above a fill inside a group open the canvas");

    let mut in_group_fill_on_top = base_doc;
    in_group_fill_on_top.layers.push(Layer::group("Stacked", vec![pixels, fill]));
    assert!(in_pasteboard(&in_group_fill_on_top, around), "a fill above pixels inside a group keeps the pasteboard");
}

#[test]
fn nested_and_grouped_loose_pixels_stay_uncovered_under_closing_fill() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    session.execute("layer.new.artboard", json!({"rect": [200, 100, 200, 200]})).unwrap();
    let base_doc = (*session.active().unwrap().doc).clone();

    let fill = Layer::new("Fill", LayerContent::Fill(Fill::Solid(Color::rgb(0.0, 1.0, 0.0))));
    let mut small = Layer::raster("Small", base_doc.pixel_format());
    small.surface_mut().unwrap().fill_rect(PixelRect::new(20, 20, 120, 120), &[1.0, 0.0, 0.0, 1.0]);
    let inside_small = Point::new(70.0, 70.0);
    let empty_canvas = Point::new(160.0, 220.0);

    // 1. Loose raster followed by a canvas-wide Fill in the same group keeps the loose region open.
    let mut loose_then_fill = base_doc.clone();
    loose_then_fill.layers.push(Layer::group("Grouped", vec![small.clone(), fill.clone()]));
    assert!(!in_pasteboard(&loose_then_fill, inside_small), "loose raster under fill in group stays uncovered");
    assert!(in_pasteboard(&loose_then_fill, empty_canvas), "fill still keeps uncovered area pasteboard");

    // 2. Inner group returning Some(false) preserves bounded child regions in an outer group.
    let mut nested = base_doc.clone();
    let inner = Layer::group("Inner", vec![fill.clone(), small]);
    nested.layers.push(Layer::group("Outer", vec![inner]));
    assert!(!in_pasteboard(&nested, inside_small), "nested group retains inner child fallback region");
    assert!(in_pasteboard(&nested, empty_canvas), "nested group fill keeps rest of canvas pasteboard");

    // 3. Full-canvas pixels below a diagonal group and a closing fill above preserve the group's quadrants.
    let mut full = Layer::raster("Full", base_doc.pixel_format());
    full.surface_mut().unwrap().fill_rect(base_doc.bounds(), &[0.2, 0.4, 0.8, 1.0]);
    let mut q1 = Layer::raster("TopLeft", base_doc.pixel_format());
    q1.surface_mut().unwrap().fill_rect(PixelRect::new(0, 0, 200, 150), &[1.0, 0.0, 0.0, 1.0]);
    let mut q4 = Layer::raster("BottomRight", base_doc.pixel_format());
    q4.surface_mut().unwrap().fill_rect(PixelRect::new(200, 150, 400, 300), &[0.0, 1.0, 0.0, 1.0]);
    let mut sandwiched = base_doc.clone();
    sandwiched.layers.push(full);
    sandwiched.layers.push(Layer::group("Diagonal", vec![q1.clone(), q4.clone()]));
    sandwiched.layers.push(fill.clone());
    assert!(!in_pasteboard(&sandwiched, Point::new(100.0, 75.0)), "group quadrant remains uncovered under closing fill");
    assert!(in_pasteboard(&sandwiched, Point::new(100.0, 225.0)), "empty quadrant remains pasteboard under closing fill");

    // 4. Split tiles spanning the full canvas do not export as loose fallback regions under a closing fill.
    let mut left = Layer::raster("Left", base_doc.pixel_format());
    left.surface_mut().unwrap().fill_rect(PixelRect::new(0, 0, 200, 300), &[1.0, 0.0, 0.0, 1.0]);
    let mut right = Layer::raster("Right", base_doc.pixel_format());
    right.surface_mut().unwrap().fill_rect(PixelRect::new(200, 0, 400, 300), &[0.0, 0.0, 1.0, 1.0]);
    let mut tiled_under_fill = base_doc.clone();
    tiled_under_fill.layers.push(Layer::group("Halves", vec![left.clone(), right.clone()]));
    tiled_under_fill.layers.push(fill.clone());
    assert!(in_pasteboard(&tiled_under_fill, Point::new(100.0, 150.0)), "canvas-wide tiled group keeps pasteboard under closing fill");

    let mut tiled_with_fill_inside = base_doc.clone();
    tiled_with_fill_inside.layers.push(Layer::group("HalvesClosed", vec![left, right, fill.clone()]));
    assert!(in_pasteboard(&tiled_with_fill_inside, Point::new(100.0, 150.0)), "canvas-wide tiled group closed by sibling fill keeps pasteboard");

    // 5. Nested incomplete group tiles combine with outer sibling tiles to close under a Fill,
    // while leaving a single incomplete group's quadrants uncovered when gaps remain.
    let mut q2 = Layer::raster("TopRight", base_doc.pixel_format());
    q2.surface_mut().unwrap().fill_rect(PixelRect::new(200, 0, 400, 150), &[0.0, 0.0, 1.0, 1.0]);
    let mut q3 = Layer::raster("BottomLeft", base_doc.pixel_format());
    q3.surface_mut().unwrap().fill_rect(PixelRect::new(0, 150, 200, 300), &[1.0, 1.0, 0.0, 1.0]);
    let diag_inner = Layer::group("InnerDiag", vec![q1, q4]);

    let mut nested_incomplete_only = base_doc.clone();
    nested_incomplete_only.layers.push(Layer::group("OuterIncomplete", vec![diag_inner.clone()]));
    assert!(!in_pasteboard(&nested_incomplete_only, Point::new(100.0, 75.0)), "incomplete nested diagonal retains filled quadrant");
    assert!(in_pasteboard(&nested_incomplete_only, Point::new(300.0, 75.0)), "incomplete nested diagonal keeps empty quadrant pasteboard");

    let mut nested_completed_under_fill = base_doc;
    nested_completed_under_fill.layers.push(Layer::group("OuterComplete", vec![diag_inner, q2, q3]));
    nested_completed_under_fill.layers.push(fill);
    assert!(
        in_pasteboard(&nested_completed_under_fill, Point::new(100.0, 75.0)),
        "nested plus sibling quadrants completing canvas keep pasteboard under closing fill"
    );
}

#[test]
fn partially_bounded_nested_group_does_not_cover_its_gaps() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    session.execute("layer.new.artboard", json!({"rect": [200, 100, 200, 200]})).unwrap();
    let mut doc = (*session.active().unwrap().doc).clone();
    let mut top_left = Layer::raster("Top Left", doc.pixel_format());
    top_left.surface_mut().unwrap().fill_rect(PixelRect::new(0, 0, 100, 150), &[1.0, 0.0, 0.0, 1.0]);
    let mut bottom_right = Layer::raster("Bottom Right", doc.pixel_format());
    bottom_right.surface_mut().unwrap().fill_rect(PixelRect::new(100, 150, 200, 300), &[1.0, 0.0, 0.0, 1.0]);
    let mut right = Layer::raster("Right", doc.pixel_format());
    right.surface_mut().unwrap().fill_rect(PixelRect::new(200, 0, 400, 300), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(Layer::group("Outer", vec![Layer::group("Partial", vec![top_left, bottom_right]), right]));
    assert!(!in_pasteboard(&doc, Point::new(50.0, 75.0)));
    assert!(in_pasteboard(&doc, Point::new(150.0, 75.0)), "a nested group's bounding box must not count as filled");
}

#[test]
fn full_canvas_pixels_discard_hidden_loose_regions_before_closing_fill() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    session.execute("layer.new.artboard", json!({"rect": [200, 100, 200, 200]})).unwrap();
    let mut doc = (*session.active().unwrap().doc).clone();
    let mut loose = Layer::raster("Loose", doc.pixel_format());
    loose.surface_mut().unwrap().fill_rect(PixelRect::new(20, 20, 120, 120), &[1.0, 0.0, 0.0, 1.0]);
    let mut full = Layer::raster("Full", doc.pixel_format());
    full.surface_mut().unwrap().fill_rect(doc.bounds(), &[0.0, 0.0, 1.0, 1.0]);
    let fill = Layer::new("Fill", LayerContent::Fill(Fill::Solid(Color::rgb(0.0, 1.0, 0.0))));
    doc.layers.push(Layer::group("Stacked", vec![loose, full, fill]));
    assert!(in_pasteboard(&doc, Point::new(70.0, 70.0)), "loose pixels hidden by full-canvas pixels must not reopen the pasteboard");
}
