//! #29291: `path.toSelection` with Anti-aliased off selects a pixel when its centre lies inside the path. A centre on the
//! outline counts on the right and bottom edge only. The expected values are the ones measured in the issue.

use serde_json::{Value, json};

use super::*;

/// A 400 × 300 document whose work path has these subpaths.
fn session(path: Value) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("path.set", json!({"path": path})).unwrap();
    s
}

fn polygon(points: &[[f64; 2]]) -> Value {
    json!({"closed": true, "knots": points})
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Value {
    polygon(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]])
}

/// Runs `cmd` with Anti-aliased on or off and returns the selection's strengths, 0 to 1, over the canvas.
fn run(s: &mut Session, cmd: &str, anti_alias: bool) -> Vec<f32> {
    s.execute(cmd, json!({"antiAlias": anti_alias})).unwrap();
    let doc = &s.active().unwrap().doc;
    match &doc.selection {
        Some(selection) => sel::mask_from_surface(Some(selection), doc.bounds()),
        None => vec![0.0; 400 * 300],
    }
}

/// Left, top, right and bottom of the selected pixels.
fn bounds(mask: &[f32]) -> Option<[usize; 4]> {
    let mut selected = mask.iter().enumerate().filter(|(_, v)| **v > 0.0).map(|(i, _)| (i % 400, i / 400));
    let (x, y) = selected.next()?;
    Some(selected.fold([x, y, x + 1, y + 1], |b, (x, y)| [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)]))
}

fn hard(path: Value) -> Vec<f32> {
    run(&mut session(path), "path.toSelection", false)
}

#[test]
fn a_centre_on_the_outline_counts_on_the_right_and_bottom_edge_only() {
    let mask = hard(json!({"subpaths": [rect(100.5, 100.5, 300.5, 200.5)]}));
    assert_eq!(bounds(&mask), Some([101, 101, 301, 201]));
    assert_eq!(mask[150 * 400 + 99..150 * 400 + 103], [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn a_pixel_covered_by_less_than_half_is_selected_when_its_centre_is_inside() {
    let mask = hard(json!({"subpaths": [rect(100.3, 100.3, 100.7, 100.7)]}));
    assert_eq!(bounds(&mask), Some([100, 100, 101, 101]));
}

#[test]
fn a_slanted_edge_selects_the_measured_pixels() {
    let mask = hard(json!({"subpaths": [polygon(&[[100.0, 60.0], [300.0, 60.0], [200.0, 240.0]])]}));
    assert_eq!(bounds(&mask), Some([100, 60, 300, 239]));
    assert_eq!(mask[200 * 400 + 176..200 * 400 + 180], [0.0, 0.0, 1.0, 1.0]);
}

/// On whole pixels Anti-aliased makes no difference, whatever the subpath operations, fill rule and inversion are and
/// also where the path runs past the canvas.
#[test]
fn a_path_on_whole_pixels_selects_the_same_pixels_as_with_anti_aliasing() {
    let second = |op: &str| {
        let mut r = rect(200.0, 150.0, 450.0, 330.0);
        r["op"] = json!(op);
        r
    };
    for op in ["combine", "subtract", "intersect", "exclude", "join"] {
        for rule in ["nonzero", "evenodd"] {
            for inverted in [false, true] {
                let path = json!({"subpaths": [rect(-20.0, 100.0, 300.0, 200.0), second(op)], "fillRule": rule, "inverted": inverted});
                let soft = run(&mut session(path.clone()), "path.toSelection", true);
                assert!(bounds(&soft).is_some(), "{op} {rule} inverted={inverted} selects something");
                assert!(hard(path) == soft, "{op} {rule} inverted={inverted}");
            }
        }
    }
}

#[test]
fn a_centre_exactly_on_a_slanted_right_edge_is_selected() {
    let mask = hard(json!({"subpaths": [polygon(&[[0.0, 0.0], [11.0, 11.0], [0.0, 11.0]])]}));
    for y in 0..11 {
        assert_eq!(mask[y * 400 + y..y * 400 + y + 2], [1.0, 0.0], "row {y}");
    }
}

/// The curve passes 0.005 px below the centre of pixel (1, 1).
#[test]
fn a_centre_just_inside_a_curve_is_selected() {
    let top = 1.505 / 0.75;
    let knots = json!([{"anchor": [0, 0], "out": [1, top]}, {"anchor": [3, 0], "in": [2, top]}]);
    let mask = hard(json!({"subpaths": [{"closed": true, "knots": knots}]}));
    assert_eq!(mask[400 + 1], 1.0);
}

#[test]
fn coordinates_far_outside_the_canvas_keep_the_pixels_right() {
    let mask = hard(json!({"subpaths": [polygon(&[[-1e20, -1e20], [100.0, 100.0], [-1e20, 100.0]])]}));
    for y in [0, 50, 99] {
        assert_eq!([mask[y * 400], mask[y * 400 + y + 1]], [1.0, 0.0], "row {y}");
        // The centre of pixel (y, y) lies exactly on the right edge, so it counts.
        assert_eq!(mask[y * 400 + y], 1.0, "row {y}");
    }
    // The slanted edge crosses the canvas at y = 4: row 3 is outside and row 4 inside, as with Anti-aliased on (#5195).
    // `path.set` refuses such a path, so it is put into the document directly.
    let mut s = session(json!({"subpaths": []}));
    let huge = params::parse_path(&json!({"subpaths": [polygon(&[[-1e308, 3.0], [1e308, 5.0], [-1e308, 5.0]])]})).unwrap();
    s.edit("Path", |doc, _| {
        doc.work_path = Some(huge);
        Ok(())
    })
    .unwrap();
    let mask = run(&mut s, "path.toSelection", false);
    assert_eq!(bounds(&mask), Some([0, 4, 400, 5]));
}

/// The slanted edge keeps its slope between ends that lie far apart and far outside the canvas: it crosses row 50 left of
/// the canvas (at x = -395) and row 99 at x = 95.
#[test]
fn a_far_off_end_does_not_change_the_slope_of_an_edge() {
    let mask = hard(json!({"subpaths": [polygon(&[[-1e16, -1e15], [100.0, 100.0], [-1e16, 100.0]])]}));
    assert!(mask[50 * 400..51 * 400].iter().all(|v| *v == 0.0));
    assert_eq!(mask[99 * 400 + 94..99 * 400 + 96], [1.0, 0.0]);
}

#[test]
fn rows_no_edge_crosses_are_all_in_or_all_out() {
    let path = json!({"subpaths": [rect(100.0, 100.0, 200.0, 120.0)], "inverted": true});
    let mask = hard(path);
    assert!(mask[..100 * 400].iter().all(|v| *v == 1.0));
    assert!(mask[120 * 400..].iter().all(|v| *v == 1.0));
    assert_eq!(mask[110 * 400 + 99..110 * 400 + 101], [1.0, 0.0]);
}

#[test]
fn the_add_command_uses_the_same_rule_and_keeps_the_old_selection() {
    let mut s = session(json!({"subpaths": [rect(100.5, 100.5, 300.5, 200.5)]}));
    s.execute("select.rect", json!({"x": 90, "y": 150, "width": 20, "height": 10})).unwrap();
    let mask = run(&mut s, "path.addToSelection", false);
    assert_eq!(bounds(&mask), Some([90, 101, 301, 201]));
    assert_eq!(mask[120 * 400 + 99..120 * 400 + 103], [0.0, 0.0, 1.0, 1.0]);
}
