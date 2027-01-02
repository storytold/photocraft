//! #13302: the Polygon tool's options bar has its own corner radius after Sides, in px (0 to
//! start, and after Reset Tool), in Shape and Path mode. It rounds the next polygon drawn, never
//! the active one, and shares the Rectangle Radius's 0..150000 range and its "closest value"
//! alert. Text that is not a number keeps the previous value, as the framework's number fields do.

use craft::draw::ui::VectorMode;
use egui::Key;
use photocraft_doc::LiveShape;
use photocraft_doc::vector::Knot;

use super::testing::{bar, closest, drag, enter, field, find, live, new_app, outline, pick, steps};
use crate::PhotocraftApp;
use crate::state::Tool;

/// The issue's measured drag with the Polygon tool.
fn draw(app: &mut PhotocraftApp) {
    drag(app, [400.0, 300.0], [600.0, 400.0]);
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

/// The live polygon that drag makes with the tool's radius at `corner_radius`.
fn polygon(corner_radius: f64) -> LiveShape {
    LiveShape::Polygon { rect: [400.0, 300.0, 200.0, 100.0], sides: 5, star_ratio: 1.0, corner_radius, fills_box: true }
}

/// The outline knots of [`polygon`].
fn knots(corner_radius: f64) -> Vec<Knot> {
    photocraft_vector::shapes::live_path(&polygon(corner_radius)).subpaths[0].knots.clone()
}

/// Where each vertex of the sharp polygon `v` is rounded by an arc of radius `r` tangent to both
/// its edges: the points `r / tan(half the vertex angle)` from it along the edge it comes from and
/// the edge it goes to, at most half the shorter edge (a radius the shape cannot take is capped).
fn tangent_points(v: &[[f64; 2]], r: f64) -> Vec<[f64; 2]> {
    let n = v.len();
    let along = |from: [f64; 2], to: [f64; 2], t: f64| {
        let l = (to[0] - from[0]).hypot(to[1] - from[1]);
        [from[0] + (to[0] - from[0]) / l * t, from[1] + (to[1] - from[1]) / l * t]
    };
    (0..n)
        .flat_map(|i| {
            let (p, c, q) = (v[(i + n - 1) % n], v[i], v[(i + 1) % n]);
            let (a, b) = ([p[0] - c[0], p[1] - c[1]], [q[0] - c[0], q[1] - c[1]]);
            let (la, lb) = (a[0].hypot(a[1]), b[0].hypot(b[1]));
            let half = ((a[0] * b[0] + a[1] * b[1]) / (la * lb)).acos() / 2.0;
            let t = (r / half.tan()).min(la.min(lb) / 2.0);
            [along(c, p, t), along(c, q, t)]
        })
        .collect()
}

/// `a` and `b` within a thousandth of a pixel.
fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
}

/// Checks `knots` round every vertex of the sharp polygon `sharp` with radius `r`: two anchors a
/// corner, on its edges, each with its handle along that edge towards the vertex (the arc is
/// tangent to the edges), all inside the 400,300 to 600,400 drag box.
fn assert_rounds(knots: &[Knot], sharp: &[Knot], r: f64) {
    let v: Vec<[f64; 2]> = sharp.iter().map(|k| [k.anchor.x, k.anchor.y]).collect();
    let want = tangent_points(&v, r);
    assert_eq!(knots.len(), 2 * v.len(), "two anchors a corner");
    for (i, (k, w)) in knots.iter().zip(&want).enumerate() {
        let a = [k.anchor.x, k.anchor.y];
        assert!(near(a, *w), "anchor {i}: {a:?}, want {w:?}");
        let corner = v[i / 2];
        // The handle that bends towards the corner: the out handle at the arc's start, the in
        // handle at its end. It lies on the edge, between the anchor and the vertex.
        let h = if i % 2 == 0 { k.out_ctrl } else { k.in_ctrl };
        let cross = (corner[0] - a[0]) * (h.y - a[1]) - (corner[1] - a[1]) * (h.x - a[0]);
        let dot = (corner[0] - a[0]) * (h.x - a[0]) + (corner[1] - a[1]) * (h.y - a[1]);
        assert!(cross.abs() < 1e-6 && dot > 0.0, "knot {i}: the arc is tangent to the edge");
        for p in [k.anchor, k.in_ctrl, k.out_ctrl] {
            assert!((400.0..=600.0).contains(&p.x) && (300.0..=400.0).contains(&p.y), "knot {i} is inside the drag box: {p:?}");
        }
    }
}

#[test]
fn the_radius_field_sets_the_tools_own_radius_in_range_and_no_active_polygon() {
    let mut app = new_app(Tool::Polygon);
    draw(&mut app);
    let before = (live(&app), outline(&app), steps(&app));
    let mut h = bar(app);
    let (sides, radius) = (field(&h, "Sides").rect(), field(&h, "Radius").rect());
    assert!(radius.left() > sides.right() && (radius.center().y - sides.center().y).abs() < 1.0, "Radius right after Sides");

    for (typed, want, alerts) in [("12.5", 12.5, false), ("99999999", 150_000.0, true), ("-5", 0.0, true), ("30", 30.0, false)] {
        assert_eq!(closest(enter(&mut h, "Radius", typed, Key::Tab), ["0", "150000"]), alerts, "{typed}");
        let o = &h.state().ui.tool_options;
        assert_eq!((o.polygon_corner_radius, o.corner_radius), (want, 0.0), "{typed}: the Rectangle's radius stays");
    }
    assert_eq!(enter(&mut h, "Radius", "abc", Key::Tab), None);
    assert_eq!(h.state().ui.tool_options.polygon_corner_radius, 30.0, "the last valid value stays");
    assert_eq!((live(h.state()), outline(h.state()), steps(h.state())), before, "the active polygon keeps its corners and no History state is added");

    pick(&mut h, Tool::Star);
    assert!(find(&h, "Radius").is_none(), "the Star tool has no polygon radius");
    h.state_mut().ui.tool_options.shape_mode = VectorMode::Path;
    pick(&mut h, Tool::Polygon);
    assert!(find(&h, "Radius").is_some(), "Path mode has it too");
}

#[test]
fn the_radius_rounds_the_next_polygon_in_shape_and_path_mode() {
    let mut app = new_app(Tool::Polygon);
    // The Rectangle's radius does not round it.
    app.ui.tool_options.corner_radius = 15.0;
    for radius in [0.0, 1000.0, 20.0] {
        app.ui.tool_options.polygon_corner_radius = radius;
        draw(&mut app);
        assert_eq!((live(&app), outline(&app)), (polygon(f64::from(radius)), knots(f64::from(radius))));
        app.session.undo();
    }
    app.ui.tool_options.shape_mode = VectorMode::Path;
    draw(&mut app);
    let work = app.session.active().unwrap().doc.work_path.clone().expect("a work path");
    assert_eq!(work.subpaths.len(), 1);
    assert_rounds(&work.subpaths[0].knots, &knots(0.0), 20.0);
}

#[test]
fn a_radius_rounds_every_corner_with_two_tangent_anchors_and_is_capped_by_the_shape() {
    let sharp = knots(0.0);
    assert_eq!(sharp.len(), 5, "one anchor a corner");
    assert!(sharp.iter().all(|k| k.in_ctrl == k.anchor && k.out_ctrl == k.anchor), "no curves");
    assert_rounds(&knots(20.0), &sharp, 20.0);
    // 20 px fits every corner, so no arc is capped: a larger radius would move every anchor.
    let v: Vec<[f64; 2]> = sharp.iter().map(|k| [k.anchor.x, k.anchor.y]).collect();
    assert!(tangent_points(&v, 20.0).iter().zip(tangent_points(&v, 21.0)).all(|(a, b)| !near(*a, b)));
    assert_rounds(&knots(1000.0), &sharp, 1000.0);
}

#[test]
fn the_radius_is_saved_with_the_tool_options_and_reset_tool_sets_it_back_to_zero() {
    let o = crate::state::ToolOptions { polygon_corner_radius: 33.0, ..Default::default() };
    let back: crate::state::ToolOptions = serde_json::from_value(serde_json::to_value(&o).unwrap()).unwrap();
    assert_eq!(back.polygon_corner_radius, 33.0, "saved and read back");
    assert!(crate::tools::tool_reset::option_keys(Tool::Polygon).contains(&"polygon_corner_radius"), "a Polygon tool preset stores it");
    let mut reset = o.clone();
    crate::tools::tool_reset::reset_options(&mut reset, Tool::Polygon);
    assert_eq!(reset.polygon_corner_radius, 0.0, "Reset Tool");
    // Remembered values the field could never hold come back in its range.
    for (saved, want) in [(-3.0, 0.0), (1.0e9, 150_000.0), (f32::NAN, 0.0), (40.0, 40.0)] {
        let mut o = crate::state::ToolOptions { polygon_corner_radius: saved, ..Default::default() };
        crate::tool_memory::sanitize(&mut o);
        assert_eq!(o.polygon_corner_radius, want, "{saved}");
    }
}
