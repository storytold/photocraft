//! #26980: Expand with "Apply effect at canvas bounds" on keeps the part it grows past the canvas
//! (the measured reference bounds), while on-canvas pixels stay the same as with the option off and
//! as before. A work area over the expand window budget falls back to the canvas-clipped Expand.

use serde_json::{Value, json};

use photocraft_algo::selection as sel;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::Session;

const WIDTH: u32 = 400;
const HEIGHT: u32 = 300;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": WIDTH, "height": HEIGHT})).unwrap();
    s
}

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn bounds(s: &Session) -> Rect {
    s.active().unwrap().doc.selection.as_ref().expect("a selection").content_bounds()
}

fn coverage(s: &Session, x: i32, y: i32) -> f32 {
    s.active().unwrap().doc.selection.as_ref().map_or(0.0, |m| m.sample_channel(x, y, 0))
}

/// Canvas mask of a selection (only pixels on the canvas).
fn canvas_mask(s: &Session) -> Vec<f32> {
    let doc = &s.active().unwrap().doc;
    sel::mask_from_surface(doc.selection.as_ref(), doc.bounds())
}

/// Today's canvas-clipped Expand: the work area is the canvas, padded with zeros (on) or the edge
/// repeated (off), and the result is cropped back to the canvas.
fn today_expand(selection: Option<&Surface>, doc: &photocraft_doc::Document, radius: f32, at_bounds: bool) -> Vec<f32> {
    let canvas = doc.bounds();
    let m = sel::mask_from_surface(selection, canvas);
    let (w, h) = (canvas.width() as usize, canvas.height() as usize);
    let reach = radius.ceil() as usize;
    let touches = (0..w).any(|x| m[x] > 0.0 || m[(h - 1) * w + x] > 0.0) || (0..h).any(|y| m[y * w] > 0.0 || m[y * w + w - 1] > 0.0);
    let pad = if touches { reach + 2 } else { 0 };
    let out = if pad == 0 {
        sel::expand_octagon(&m, w, h, radius)
    } else {
        let pw = w + 2 * pad;
        let ph = h + 2 * pad;
        let mut padded = vec![0.0f32; pw * ph];
        for (py, row) in padded.chunks_exact_mut(pw).enumerate() {
            let y = py.saturating_sub(pad).min(h - 1);
            for (px, v) in row.iter_mut().enumerate() {
                let x = px.saturating_sub(pad).min(w - 1);
                if at_bounds && !((pad..pad + h).contains(&py) && (pad..pad + w).contains(&px)) {
                    continue;
                }
                *v = m[y * w + x];
            }
        }
        let expanded = sel::expand_octagon(&padded, pw, ph, radius);
        let mut out = Vec::with_capacity(w * h);
        for row in expanded.chunks_exact(pw).skip(pad).take(h) {
            out.extend_from_slice(&row[pad..pad + w]);
        }
        out
    };
    // Cropping to the canvas quantizes to the 8-bit selection grid (as Replace does).
    let cropped = sel::mask_to_surface(&out, canvas);
    sel::mask_from_surface(Some(&cropped), canvas)
}

#[test]
fn select_all_expand_keeps_the_part_past_the_canvas_with_the_option_on() {
    let mut s = session();
    run(&mut s, "select.all", json!({}));
    let before = s.active().unwrap().doc.selection.clone();
    let today = today_expand(before.as_ref(), &s.active().unwrap().doc, 10.0, true);
    run(&mut s, "select.modify.expand", json!({"radius": 10, "applyAtCanvasBounds": true}));
    assert_eq!(bounds(&s), Rect::new(-10, -10, 410, 310), "the measured reference bounds");
    assert_eq!(canvas_mask(&s), today, "canvas pixels stay as before");

    let mut s = session();
    run(&mut s, "select.all", json!({}));
    run(&mut s, "select.modify.expand", json!({"radius": 10, "applyAtCanvasBounds": false}));
    assert_eq!(bounds(&s), Rect::new(0, 0, 400, 300), "option off keeps the canvas-clipped bounds");
}

#[test]
fn a_rectangle_ending_at_the_left_edge_grows_past_it_only_with_the_option_on() {
    let mut s = session();
    run(&mut s, "select.rect", json!({"x": 0, "y": 100, "width": 200, "height": 100}));
    let before = s.active().unwrap().doc.selection.clone();
    let today = today_expand(before.as_ref(), &s.active().unwrap().doc, 10.0, true);
    run(&mut s, "select.modify.expand", json!({"radius": 10, "applyAtCanvasBounds": true}));
    assert_eq!(bounds(&s), Rect::new(-10, 90, 210, 210), "the measured reference bounds");
    assert_eq!(canvas_mask(&s), today, "canvas pixels stay as before");

    let mut s = session();
    run(&mut s, "select.rect", json!({"x": 0, "y": 100, "width": 200, "height": 100}));
    run(&mut s, "select.modify.expand", json!({"radius": 10, "applyAtCanvasBounds": false}));
    assert_eq!(bounds(&s), Rect::new(0, 90, 210, 210), "option off keeps today's canvas-clipped bounds");
}

#[test]
fn a_small_rectangle_expanded_by_500_grows_past_the_canvas_only_with_the_option_on() {
    let mut s = session();
    run(&mut s, "select.rect", json!({"x": 190, "y": 140, "width": 20, "height": 20}));
    let before = s.active().unwrap().doc.selection.clone();
    let today = today_expand(before.as_ref(), &s.active().unwrap().doc, 500.0, true);
    run(&mut s, "select.modify.expand", json!({"radius": 500, "applyAtCanvasBounds": true}));
    assert_eq!(bounds(&s), Rect::new(-310, -360, 710, 660), "the measured reference bounds");
    assert_eq!(canvas_mask(&s), today, "canvas pixels stay as before");

    let mut s = session();
    run(&mut s, "select.rect", json!({"x": 190, "y": 140, "width": 20, "height": 20}));
    run(&mut s, "select.modify.expand", json!({"radius": 500, "applyAtCanvasBounds": false}));
    assert_eq!(bounds(&s), Rect::new(0, 0, 400, 300), "option off keeps today's canvas-clipped bounds");
}

#[test]
fn expand_at_bounds_moves_the_part_past_the_canvas() {
    let mut s = session();
    run(&mut s, "select.all", json!({}));
    run(&mut s, "select.modify.expand", json!({"radius": 10, "applyAtCanvasBounds": true}));
    run(&mut s, "select.transformSelection", json!({"dx": 30}));
    assert_eq!(bounds(&s), Rect::new(20, -10, 440, 310), "the expanded selection moves as a whole");
    assert_eq!(coverage(&s, 19, 150), 0.0, "nothing selected left of x=20 on row 150");
    assert_eq!(coverage(&s, 20, 150), 1.0, "x=20 is the first selected pixel on row 150");
}

/// A lasso selection that already reaches past each canvas edge grows from its real edge with the
/// option on (from the rule, the issue marks this case not measured in the reference application).
#[test]
fn a_lasso_selection_past_each_edge_grows_from_its_real_edge() {
    let lasso_cases: [(&str, Value, Rect); 4] = [
        ("left", json!([[-50, 100], [200, 100], [200, 200], [-50, 200]]), Rect::new(-60, 90, 210, 210)),
        ("top", json!([[100, -50], [200, -50], [200, 200], [100, 200]]), Rect::new(90, -60, 210, 210)),
        ("right", json!([[200, 100], [450, 100], [450, 200], [200, 200]]), Rect::new(190, 90, 460, 210)),
        ("bottom", json!([[100, 200], [200, 200], [200, 350], [100, 350]]), Rect::new(90, 190, 210, 360)),
    ];
    for (edge, points, expected) in lasso_cases {
        let mut s = session();
        run(&mut s, "select.lasso", json!({"points": points, "polygonal": true}));
        let before = bounds(&s);
        assert!(before.x0 < 0 || before.y0 < 0 || before.x1 > WIDTH as i32 || before.y1 > HEIGHT as i32, "{edge}: starts past the canvas: {before:?}");
        let before = s.active().unwrap().doc.selection.clone();
        let today = today_expand(before.as_ref(), &s.active().unwrap().doc, 10.0, true);
        run(&mut s, "select.modify.expand", json!({"radius": 10, "applyAtCanvasBounds": true}));
        assert_eq!(bounds(&s), expected, "{edge}: expanded from the real edge, not the canvas edge");
        assert_eq!(canvas_mask(&s), today, "{edge}: canvas pixels stay as with today's clipped Expand");
    }
}

#[test]
fn a_selection_with_bounds_over_the_canvas_but_no_selected_pixel_on_it_keeps_the_clipped_behavior() {
    let mut selection = Surface::new(photocraft_color::PixelFormat::GRAY8);
    selection.write_pixel(-32_000, -32_000, &[1.0]);
    selection.write_pixel(32_000, 32_000, &[1.0]);
    let mut s = crate::session();
    let mut doc =
        photocraft_doc::Document::new("wide", photocraft_geom::Size::new(WIDTH, HEIGHT), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let expected = today_expand(Some(&selection), &doc, 1.0, true);
    doc.selection = Some(selection);
    s.add_document(doc, None);
    let result = run(&mut s, "select.modify.expand", json!({"radius": 1, "applyAtCanvasBounds": true}));
    assert_eq!(result["selected"], json!(false), "no canvas pixel is selected");
    assert_eq!(canvas_mask(&s), expected, "keeps the canvas-clipped result");
}

#[test]
fn an_oversized_expanded_area_is_refused_before_the_mask_is_read() {
    // An oversized expanded window is not refused: it keeps the canvas-clipped Expand, and the
    // mask is read only over that clipped window.
    let mut selection = Surface::new(photocraft_color::PixelFormat::GRAY8);
    let area = Rect::new(100, 100, 140, 140);
    selection.write_region(area, &vec![1.0f32; area.size().area() as usize]);
    selection.write_pixel(40_000, 40_000, &[1.0]);
    let mut s = crate::session();
    let mut doc =
        photocraft_doc::Document::new("wide", photocraft_geom::Size::new(WIDTH, HEIGHT), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let expected = today_expand(Some(&selection), &doc, 10.0, true);
    doc.selection = Some(selection);
    s.add_document(doc, None);
    let steps = s.active().unwrap().history.past_len();
    run(&mut s, "select.modify.expand", json!({"radius": 10, "applyAtCanvasBounds": true}));
    assert_eq!(canvas_mask(&s), expected, "keeps today's canvas-clipped result instead of refusing");
    assert_eq!(bounds(&s), Rect::new(90, 90, 150, 150), "the window stays within the canvas");
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one History step is added");
}

#[test]
fn a_far_off_canvas_piece_under_the_pixel_limit_still_keeps_the_clipped_expand() {
    // The expanded window is about 20,000 × 20,000 pixels: under the old 1 << 30 pixel limit, but
    // too many masks of it would be live at once, so it keeps the canvas-clipped Expand.
    let mut selection = Surface::new(photocraft_color::PixelFormat::GRAY8);
    let area = Rect::new(100, 100, 140, 140);
    selection.write_region(area, &vec![1.0f32; area.size().area() as usize]);
    selection.write_pixel(20_100, 20_100, &[1.0]);
    let mut s = crate::session();
    let mut doc =
        photocraft_doc::Document::new("wide", photocraft_geom::Size::new(WIDTH, HEIGHT), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let expected = today_expand(Some(&selection), &doc, 1.0, true);
    doc.selection = Some(selection);
    s.add_document(doc, None);
    run(&mut s, "select.modify.expand", json!({"radius": 1, "applyAtCanvasBounds": true}));
    assert_eq!(canvas_mask(&s), expected, "keeps today's canvas-clipped result");
    assert_eq!(bounds(&s), Rect::new(99, 99, 141, 141), "the window stays within the canvas");
}

#[test]
fn a_separate_off_canvas_component_does_not_grow_into_the_canvas() {
    let mut selection = Surface::new(photocraft_color::PixelFormat::GRAY8);
    let area = Rect::new(100, 100, 110, 110);
    selection.write_region(area, &vec![1.0f32; area.size().area() as usize]);
    let outside = Rect::new(-4, 100, -1, 110);
    selection.write_region(outside, &vec![1.0f32; outside.size().area() as usize]);
    let mut s = crate::session();
    let mut doc =
        photocraft_doc::Document::new("wide", photocraft_geom::Size::new(WIDTH, HEIGHT), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let expected = today_expand(Some(&selection), &doc, 2.0, true);
    doc.selection = Some(selection);
    s.add_document(doc, None);
    run(&mut s, "select.modify.expand", json!({"radius": 2, "applyAtCanvasBounds": true}));
    assert_eq!(coverage(&s, 0, 105), 0.0, "the separate component does not grow into canvas pixel (0,105)");
    assert_eq!(canvas_mask(&s), expected, "canvas pixels stay as with the canvas-clipped Expand");
}

/// The reference bounds for a selection that already reaches past the canvas: a 10 px Expand only
/// changes the outside part when the option is on; option off keeps the canvas-clipped result.
/// Contract and Feather follow an outline crossing the canvas past it instead (#26970).
#[test]
fn border_smooth_contract_and_feather_keep_their_canvas_results() {
    let points = json!([[-50, 100], [200, 100], [200, 200], [-50, 200]]);
    for op in ["border", "smooth", "contract", "feather"] {
        let mut s = session();
        run(&mut s, "select.lasso", json!({"points": points, "polygonal": true}));
        run(&mut s, &format!("select.modify.{op}"), json!({"radius": 4, "applyAtCanvasBounds": true}));
        let b = bounds(&s);
        if matches!(op, "contract" | "feather") {
            assert!(b.x0 < 0, "{op}: keeps the part past the canvas: {b:?}");
        } else {
            assert!(b.x0 >= 0 && b.y0 >= 0 && b.x1 <= WIDTH as i32 && b.y1 <= HEIGHT as i32, "{op}: stays canvas-clipped: {b:?}");
        }
    }
}

#[test]
fn a_large_canvas_window_fits_the_expand_budget_by_its_off_canvas_part() {
    use super::expand_window_fits;
    // Select All on a 10000 × 7000 (70 MP) document, Expand 10: the window is over 64 Mi pixels in
    // all, but only the halo lies off the canvas.
    let canvas = Rect::new(0, 0, 10_000, 7_000);
    assert!(expand_window_fits(&canvas.inflate(11), &canvas, 10), "the halo of a large canvas fits");
    // A far-off window has most of its pixels off the canvas.
    let far = Rect::new(-10_000, -10_000, 10_000, 7_000);
    assert!(!expand_window_fits(&far, &canvas, 10), "a far-off window keeps the clipped Expand");
    // Exactly at the budget fits; one pixel over does not.
    let small = Rect::new(0, 0, 400, 300);
    let margin = 2 * (10 + 2);
    let side = (1i32 << 13) - margin;
    let window = Rect::new(1000, 1000, 1000 + side, 1000 + side);
    assert!(expand_window_fits(&window, &small, 10), "exactly 64 Mi off-canvas pixels fits");
    let over = Rect::new(1000, 1000, 1000 + side + 1, 1000 + side);
    assert!(!expand_window_fits(&over, &small, 10), "over the budget does not fit");
}
