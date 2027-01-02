//! #13808: the Path Selection bar in the reference's order. With a live shape selected the Path operations button
//! comes after the shape's cells (Fill, Stroke, stroke width, stroke type), before Align Edges. With nothing selected,
//! or with a saved path targeted, stroke width and stroke type show greyed and empty. Direct Selection, which shares
//! the bar (#13219), draws the same order.

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

const PATH_OPS: &str = "Path operations";
const ALIGN: &str = "Align Edges";
const WIDTH: &str = "Stroke width";
const STYLE: &str = "Stroke style";
const FILL: &str = "Fill";

type H = Harness<'static, Box<PhotocraftApp>>;

/// The options bar's node labelled `label`: the topmost one (the Properties panel can list another).
fn bar_node<'a>(h: &'a H, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_label(label).min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).unwrap_or_else(|| panic!("no {label}"))
}

/// Whether the options bar shows a node labelled `label` (above the panels).
fn on_bar(h: &H, label: &str) -> bool {
    let top = bar_node(h, ALIGN).rect().center().y;
    h.query_all_by_label(label).any(|n| (n.rect().center().y - top).abs() < 12.0)
}

/// The app on a 200 × 100 document with `tool`, nothing selected.
fn harness(tool: Tool) -> H {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1800.0, 800.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.run_steps(6);
    h.state_mut().ui.tool = tool;
    h.run_steps(4);
    h
}

/// A live rectangle shape layer, selected.
fn shape(h: &mut H) {
    h.state_mut()
        .run("shape.create", json!({"kind": "rect", "rect": [10, 10, 30, 20], "fill": "#2050c0", "stroke": {"color": "#000000", "width": 3}}))
        .unwrap();
    h.run_steps(4);
}

/// Stroke width and stroke type are on the bar, greyed, the width empty, both left of Align Edges.
fn assert_greyed_stroke_cells(h: &H, case: &str) {
    let width = bar_node(h, WIDTH);
    let style = bar_node(h, STYLE);
    let align = bar_node(h, ALIGN).rect();
    assert!(width.accesskit_node().is_disabled(), "{case}: stroke width greyed");
    assert!(style.accesskit_node().is_disabled(), "{case}: stroke type greyed");
    assert!(width.accesskit_node().value().unwrap_or_default().trim().is_empty(), "{case}: stroke width empty, got {:?}", width.accesskit_node().value());
    assert!(width.rect().right() <= style.rect().left() && style.rect().right() <= align.left(), "{case}: width, type, then Align Edges");
    assert!((width.rect().center().y - align.center().y).abs() < 12.0, "{case}: on the options bar");
}

#[test]
fn with_a_live_shape_the_path_operations_button_comes_after_the_shape_cells() {
    let mut h = harness(Tool::PathSelection);
    shape(&mut h);
    let fill = bar_node(&h, FILL).rect();
    let width = bar_node(&h, WIDTH).rect();
    let style = bar_node(&h, STYLE).rect();
    let ops = bar_node(&h, PATH_OPS).rect();
    let align = bar_node(&h, ALIGN).rect();
    assert!(fill.right() <= width.left() && width.right() <= style.left(), "Fill {fill:?}, width {width:?}, type {style:?}");
    assert!(style.right() <= ops.left(), "Path operations {ops:?} after stroke type {style:?}");
    assert!(ops.right() <= align.left(), "Path operations {ops:?} before Align Edges {align:?}");
    assert!(!bar_node(&h, WIDTH).accesskit_node().is_disabled(), "the shape's own stroke width is live");
}

#[test]
fn with_nothing_selected_stroke_width_and_type_are_greyed_and_empty() {
    let h = harness(Tool::PathSelection);
    assert_greyed_stroke_cells(&h, "nothing selected");
    assert!(!on_bar(&h, FILL), "no Fill check box without a shape");
}

#[test]
fn with_a_saved_path_targeted_stroke_width_and_type_are_greyed_and_empty_and_path_operations_follow_them() {
    let mut h = harness(Tool::PathSelection);
    shape(&mut h);
    let square = json!({"subpaths": [{"closed": true, "knots": [[100, 30], [150, 30], [150, 80], [100, 80]]}]});
    h.state_mut().run("path.set", json!({"name": "Path 1", "path": square})).unwrap();
    h.state_mut().ui.selected_path = Some("Path 1".into());
    h.run_steps(4);
    assert_greyed_stroke_cells(&h, "saved path targeted over a shape layer");
    assert!(!on_bar(&h, FILL), "the shape layer's Fill is not offered for a saved path");
    let style = bar_node(&h, STYLE).rect();
    let ops = bar_node(&h, PATH_OPS).rect();
    assert!(style.right() <= ops.left() && ops.right() <= bar_node(&h, ALIGN).rect().left(), "type {style:?}, Path operations {ops:?}, then Align Edges");
}

/// #33507: Direct Selection's bar has the same cells in the same order with a live shape, with a shape that is a plain
/// path (what moving one anchor leaves) and with no shape or a saved path targeted, where those that need one are
/// greyed. The Shape tools' mode list is not on it.
#[test]
fn direct_selection_keeps_every_cell_with_and_without_a_shape() {
    const GEAR: &str = "Path Options";
    let mode_list = |h: &H| h.query_all_by_role(egui::accesskit::Role::ComboBox).any(|n| n.accesskit_node().value().as_deref() == Some("Shape"));
    let check = |h: &H, case: &str, live: bool, ops: bool| {
        assert!(!mode_list(h), "{case}: no mode list");
        let stroke = [WIDTH, STYLE].map(|l| bar_node(h, l));
        let size = [bar_field(h, W), bar_node(h, LINK), bar_field(h, HT)];
        let menus = [PATH_OPS, "Path alignment", "Path arrangement", ALIGN, GEAR, "Constrain Path Dragging"].map(|l| bar_node(h, l));
        let cells: Vec<_> = stroke.iter().chain(&size).chain(&menus).collect();
        for pair in cells.windows(2) {
            let (a, b) = (pair[0].rect(), pair[1].rect());
            assert!(a.right() <= b.left() && (a.center().y - b.center().y).abs() < 12.0, "{case}: {a:?} left of {b:?}");
        }
        for node in size.iter().chain([&stroke[0], &stroke[1], &menus[3]]) {
            assert_eq!(node.accesskit_node().is_disabled(), !live, "{case}: {:?}", node.accesskit_node().label());
        }
        let select = bar_node(h, "Select:").rect();
        assert!(select.right() <= stroke[0].rect().left(), "{case}: Select {select:?} first");
        if !live {
            let paints = ["Fill:", "Stroke:"].map(|l| bar_node(h, l));
            assert!(paints.iter().all(|n| n.accesskit_node().is_disabled()), "{case}: Fill and Stroke greyed");
            let (fill, paint) = (paints[0].rect(), paints[1].rect());
            assert!(select.right() <= fill.left() && fill.right() <= paint.left(), "{case}: Select, Fill {fill:?}, Stroke {paint:?}");
            assert!(paint.right() <= stroke[0].rect().left(), "{case}: Stroke before its width");
            assert_greyed_size_cells(h, case);
        } else {
            let fill = bar_node(h, FILL).rect();
            assert!(select.right() <= fill.left() && fill.right() <= stroke[0].rect().left(), "{case}: Select, Fill {fill:?}, stroke width");
        }
        for node in &menus[..3] {
            assert_eq!(node.accesskit_node().is_disabled(), !ops, "{case}: {:?}", node.accesskit_node().label());
        }
        assert!(!menus[4].accesskit_node().is_disabled(), "{case}: the gear always applies");
        assert!(!menus[5].accesskit_node().is_disabled(), "{case}: Constrain Path Dragging is available (#13214)");
    };
    let mut h = harness(Tool::DirectSelection);
    check(&h, "no shape", false, false);
    shape(&mut h);
    check(&h, "live shape", true, true);
    assert_eq!((shown(&h, W), shown(&h, HT)), (30.0, 20.0), "the shape's size");
    h.state_mut().ui.tool = Tool::PathSelection;
    h.run_steps(4);
    assert!(mode_list(&h), "Path Selection's bar has the mode list, so the check above finds one");
    h.state_mut().ui.tool = Tool::DirectSelection;
    h.run_steps(4);

    let id = h.state().session.active().unwrap().active_layer.unwrap();
    // The left side bulges: its handles reach 40 px out, the curve less.
    let knots = json!([{"anchor": [50, 10], "in": [10, 15], "out": [50, 10]}, [90, 10], [70, 30], {"anchor": [50, 30], "in": [50, 30], "out": [10, 25]}]);
    h.state_mut().run("shape.edit", json!({"layer": id.0, "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    h.run_steps(4);
    assert!(live_shape(&h).is_none(), "a plain path now");
    check(&h, "plain path shape", true, true);
    assert!(shown(&h, W) > 40.0 && shown(&h, W) < 80.0, "the curve's width, not its handles': {}", shown(&h, W));
    type_into(&mut h, W, "100");
    assert_eq!((shown(&h, W), shown(&h, HT)), (100.0, 20.0), "W scales it, H kept");

    h.state_mut().run("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    h.state_mut().ui.selected_path = Some("Path 1".into());
    h.run_steps(4);
    check(&h, "saved path targeted", false, true);
    h.state_mut().run("path.set", json!({"path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    h.state_mut().ui.selected_path = Some("work".into());
    h.run_steps(4);
    check(&h, "work path targeted", false, true);
}

/// #33507: a W typed on a rounded rectangle keeps its corner radius and the anchor picked on it.
#[test]
fn typing_w_keeps_the_corner_radius_and_the_picked_anchor() {
    use crate::direct_select::{DirectSelection, Owner, PathRef, still_valid};
    let mut h = harness(Tool::DirectSelection);
    h.state_mut().run("shape.create", json!({"kind": "roundedRect", "rect": [10, 10, 60, 40], "radii": 10, "fill": "#2050c0"})).unwrap();
    let layer = h.state().session.active().unwrap().active_layer.unwrap().0;
    // As reopened from a PSD: its path records round the points, its live settings are exact.
    let edited = h.state_mut().session.edit("Round the path", |doc, _| {
        let photocraft_doc::LayerContent::Shape(sh) = &mut doc.layer_mut(photocraft_doc::LayerId(layer)).unwrap().content else { panic!("a shape layer") };
        sh.path = sh.path.transform(&photocraft_geom::Affine::translate(2e-5, -2e-5));
        Ok(())
    });
    edited.unwrap();
    h.run_steps(4);
    let app = h.state_mut();
    let picked = vec![[0, 5]];
    let owner = Owner::current(app);
    app.ui.direct_selection = DirectSelection { target: Some(PathRef::Layer(layer)), anchors: picked.clone(), owner, ..Default::default() };
    h.run_steps(4);
    assert_eq!(h.state().ui.direct_selection.anchors, picked, "one anchor picked");
    type_into(&mut h, W, "120");
    let Some(live @ photocraft_doc::LiveShape::Rect { rect, radii }) = live_shape(&h) else { panic!("still a live rectangle") };
    assert_eq!((rect, radii), ([10.0, 10.0, 120.0, 40.0], [10.0; 4]));
    let app = h.state();
    let st = app.session.active().unwrap();
    let photocraft_doc::LayerContent::Shape(sh) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
    assert_eq!(sh.path, photocraft_vector::shapes::live_path(&live), "the corners stay round");
    assert_eq!(app.ui.direct_selection.anchors, picked);
    assert!(still_valid(app, &app.ui.direct_selection), "and still picked");
}

/// A flip or a quarter turn keeps a rounded rectangle live but maps its knots in place. A typed W still redraws it with
/// round corners and its own fill rule, and the picked anchor stays on the same corner.
#[test]
fn typing_w_on_a_flipped_or_turned_rounded_rectangle_keeps_round_corners() {
    use crate::direct_select::{DirectSelection, Owner, PathRef};
    for turn in ["flipCanvasHorizontal", "flipCanvasVertical", "90cw", "180"] {
        let mut h = harness(Tool::DirectSelection);
        h.state_mut().run("shape.create", json!({"kind": "roundedRect", "rect": [10, 10, 60, 40], "radii": 10, "fill": "#2050c0"})).unwrap();
        let layer = h.state().session.active().unwrap().active_layer.unwrap().0;
        h.state_mut().run("shape.edit", json!({"layer": layer, "fillRule": "evenodd"})).unwrap();
        h.state_mut().run(&format!("image.imageRotation.{turn}"), json!({})).unwrap();
        h.run_steps(4);
        let app = h.state_mut();
        let owner = Owner::current(app);
        app.ui.direct_selection = DirectSelection { target: Some(PathRef::Layer(layer)), anchors: vec![[0, 1]], owner, ..Default::default() };
        h.run_steps(4);
        // The picked anchor's offset from the nearest left or right side, and from the nearest top or bottom one.
        let from_corner = |h: &H| {
            let [x, y, w, ht] = live_rect(h);
            let [s, k] = h.state().ui.direct_selection.anchors[0];
            let p = shape_path(h).subpaths[s].knots[k].anchor;
            let near = |v: f64, a: f64, b: f64| if (v - a).abs() < (v - b).abs() { v - a } else { v - b };
            (near(p.x, x, x + w), near(p.y, y, y + ht))
        };
        let before = from_corner(&h);
        type_into(&mut h, W, "120");
        let Some(live @ photocraft_doc::LiveShape::Rect { rect, radii }) = live_shape(&h) else { panic!("{turn}: still a live rectangle") };
        assert_eq!((rect[2], radii), (120.0, [10.0; 4]), "{turn}");
        let mut want = photocraft_vector::shapes::live_path(&live);
        want.fill_rule = photocraft_doc::FillRule::EvenOdd;
        assert_eq!(shape_path(&h), want, "{turn}: round corners, the same fill rule");
        assert_eq!(h.state().ui.direct_selection.anchors.len(), 1, "{turn}: still picked");
        assert_eq!(from_corner(&h), before, "{turn}: on the same corner");
    }
}

/// A live rect with a negative side extends left of or up from its origin: W and H still keep the box's top-left corner.
#[test]
fn typing_a_size_on_a_rounded_rectangle_with_negative_sides_keeps_its_top_left_corner() {
    let mut h = harness(Tool::DirectSelection);
    h.state_mut().run("shape.create", json!({"kind": "roundedRect", "rect": [100, 50, -60, -40], "radii": 10, "fill": "#2050c0"})).unwrap();
    h.run_steps(4);
    type_into(&mut h, W, "120");
    assert_eq!(live_rect(&h), [40.0, 10.0, 120.0, 40.0]);
    h.state_mut().run("shape.edit", json!({"rect": [100, 50, -60, -40]})).unwrap();
    h.run_steps(4);
    type_into(&mut h, HT, "80");
    assert_eq!(live_rect(&h), [40.0, 10.0, 60.0, 80.0]);
}

/// A wide pill made tall has as many anchors, but they are other points: the pick is dropped.
#[test]
fn a_size_that_moves_where_the_corners_meet_drops_the_picked_anchor() {
    use crate::direct_select::{DirectSelection, Owner, PathRef};
    let mut h = harness(Tool::DirectSelection);
    h.state_mut().run("shape.create", json!({"kind": "roundedRect", "rect": [10, 10, 60, 20], "radii": 10, "fill": "#2050c0"})).unwrap();
    h.run_steps(4);
    let layer = h.state().session.active().unwrap().active_layer.unwrap().0;
    let app = h.state_mut();
    let owner = Owner::current(app);
    app.ui.direct_selection = DirectSelection { target: Some(PathRef::Layer(layer)), anchors: vec![[0, 1]], owner, ..Default::default() };
    h.run_steps(4);
    let knots = shape_path(&h).subpaths[0].knots.len();
    type_into(&mut h, W, "10");
    assert_eq!(shape_path(&h).subpaths[0].knots.len(), knots, "as many anchors");
    assert!(h.state().ui.direct_selection.anchors.is_empty(), "none picked");
}

/// The active shape layer's path.
fn shape_path(h: &H) -> photocraft_doc::Path {
    let st = h.state().session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        photocraft_doc::LayerContent::Shape(sh) => sh.path.clone(),
        _ => panic!("a shape layer"),
    }
}

// ---------------------------------------------------------------------------------------------
// #22745: W, link and H after the shape's cells, before the Path operations button.

const W: &str = "W:";
const HT: &str = "H:";
const LINK: &str = "Maintain aspect ratio";

/// The options bar's number field labelled `label` (the Properties panel's Transform has its own W and H lower down).
fn bar_field<'a>(h: &'a H, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(egui::accesskit::Role::SpinButton)
        .filter(|n| n.accesskit_node().label().as_deref() == Some(label))
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .unwrap_or_else(|| panic!("no {label} field"))
}

/// The number the bar's field labelled `label` shows.
fn shown(h: &H, label: &str) -> f64 {
    let text = bar_field(h, label).accesskit_node().value().unwrap_or_else(|| panic!("{label} shows a value"));
    let number = text.trim_end_matches("px").trim().replace(',', ".");
    number.parse().unwrap_or_else(|e| panic!("{label} shows a number, not {text:?} ({e})"))
}

/// Types `text` into the bar's field labelled `label`, then Tabs out of it.
fn type_into(h: &mut H, label: &str, text: &str) {
    bar_field(h, label).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

/// The active shape layer's live rectangle `[x, y, w, h]`.
fn live_rect(h: &H) -> [f64; 4] {
    let st = h.state().session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        photocraft_doc::LayerContent::Shape(sh) => match &sh.live {
            Some(photocraft_doc::LiveShape::Rect { rect, .. }) => *rect,
            other => panic!("a live rectangle, got {other:?}"),
        },
        _ => panic!("a shape layer"),
    }
}

/// W and H are on the bar, greyed and empty, after the greyed stroke type and before the Path operations button.
fn assert_greyed_size_cells(h: &H, case: &str) {
    let style = bar_node(h, STYLE).rect();
    let (w, hh) = (bar_field(h, W), bar_field(h, HT));
    for (n, name) in [(&w, "W"), (&hh, "H")] {
        assert!(n.accesskit_node().is_disabled(), "{case}: {name} greyed");
        assert!(n.accesskit_node().value().unwrap_or_default().trim().is_empty(), "{case}: {name} empty, got {:?}", n.accesskit_node().value());
        assert!((n.rect().center().y - style.center().y).abs() < 12.0, "{case}: {name} on the options bar");
    }
    assert!(style.right() <= w.rect().left() && w.rect().right() <= hh.rect().left(), "{case}: type {style:?}, W {:?}, H {:?}", w.rect(), hh.rect());
    assert!(hh.rect().right() <= bar_node(h, ALIGN).rect().left(), "{case}: H before Align Edges");
}

#[test]
fn with_a_live_shape_w_link_and_h_sit_between_stroke_type_and_path_operations() {
    let mut h = harness(Tool::PathSelection);
    shape(&mut h);
    let style = bar_node(&h, STYLE).rect();
    let w = bar_field(&h, W).rect();
    let link = bar_node(&h, LINK).rect();
    let hh = bar_field(&h, HT).rect();
    let ops = bar_node(&h, PATH_OPS).rect();
    assert!(style.right() <= w.left(), "W {w:?} after stroke type {style:?}");
    assert!(w.right() <= link.left() && link.right() <= hh.left(), "W {w:?}, link {link:?}, H {hh:?}");
    assert!(hh.right() <= ops.left(), "H {hh:?} before Path operations {ops:?}");
    assert!(!bar_field(&h, W).accesskit_node().is_disabled() && !bar_field(&h, HT).accesskit_node().is_disabled(), "W and H are live");
    assert_eq!((shown(&h, W), shown(&h, HT)), (30.0, 20.0), "the rectangle's size");
}

#[test]
fn typing_w_or_h_scales_the_live_shape_from_its_top_left_corner_one_step_each() {
    let mut h = harness(Tool::PathSelection);
    shape(&mut h);
    let steps = |h: &H| h.state().session.active().unwrap().history.past_len();
    let before = steps(&h);
    type_into(&mut h, W, "60");
    assert_eq!(live_rect(&h), [10.0, 10.0, 60.0, 20.0], "W 60 doubles the width, the left edge and the height kept");
    assert_eq!(steps(&h), before + 1, "one step for W");
    type_into(&mut h, HT, "50");
    assert_eq!(live_rect(&h), [10.0, 10.0, 60.0, 50.0], "H 50 sets the height, the top edge and the width kept");
    assert_eq!(steps(&h), before + 2, "one step for H");
    assert_eq!((shown(&h, W), shown(&h, HT)), (60.0, 50.0), "the fields read the new size");
}

#[test]
fn direct_selection_scales_the_live_shape_too() {
    let mut h = harness(Tool::DirectSelection);
    shape(&mut h);
    type_into(&mut h, HT, "40");
    assert_eq!(live_rect(&h), [10.0, 10.0, 30.0, 40.0]);
}

#[test]
fn with_nothing_selected_w_and_h_are_greyed_and_empty() {
    let h = harness(Tool::PathSelection);
    assert_greyed_size_cells(&h, "nothing selected");
    let link = bar_node(&h, LINK);
    assert!(link.accesskit_node().is_disabled(), "link greyed without a shape");
    assert!(
        bar_field(&h, W).rect().right() <= link.rect().left() && link.rect().right() <= bar_field(&h, HT).rect().left(),
        "greyed link sits between greyed W and H"
    );
}

#[test]
fn link_scales_both_sides_proportionally_and_names_history_scale_paths() {
    let mut h = harness(Tool::PathSelection);
    h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [200, 100, 150, 100], "fill": "#2050c0"})).unwrap();
    h.run_steps(4);
    let undo_label = |h: &H| h.state().session.active().unwrap().history.undo_label().map(str::to_owned);
    let steps = |h: &H| h.state().session.active().unwrap().history.past_len();
    let before = steps(&h);
    bar_node(&h, LINK).click();
    h.run_steps(2);
    type_into(&mut h, W, "300");
    assert_eq!(live_rect(&h), [200.0, 100.0, 300.0, 200.0], "link on scales H proportionally from top-left");
    assert_eq!(steps(&h), before + 1, "one history step");
    assert_eq!(undo_label(&h).as_deref(), Some("Scale Paths"));
    // Unlink and scale only H.
    bar_node(&h, LINK).click();
    h.run_steps(2);
    type_into(&mut h, HT, "150");
    assert_eq!(live_rect(&h), [200.0, 100.0, 300.0, 150.0], "link off keeps W");
    assert_eq!(undo_label(&h).as_deref(), Some("Scale Paths"));
}

#[test]
fn path_selection_shows_and_scales_non_live_shape_with_scale_paths_history() {
    let mut h = harness(Tool::PathSelection);
    let triangle = json!({"subpaths": [{"closed": true, "knots": [[100, 350], [300, 350], [200, 500]]}]});
    h.state_mut().run("shape.create", json!({"kind": "path", "path": triangle, "fill": "#2050c0"})).unwrap();
    h.run_steps(4);
    assert!(live_shape(&h).is_none(), "non-live shape layer");
    assert!(!bar_field(&h, W).accesskit_node().is_disabled() && !bar_field(&h, HT).accesskit_node().is_disabled(), "W and H enabled");
    assert!(!bar_node(&h, LINK).accesskit_node().is_disabled(), "link enabled");
    assert_eq!((shown(&h, W), shown(&h, HT)), (200.0, 150.0), "triangle size");
    let before = h.state().session.active().unwrap().history.past_len();
    type_into(&mut h, W, "100");
    assert_eq!((shown(&h, W), shown(&h, HT)), (100.0, 150.0), "W scales triangle with link off, H kept");
    let bb = crate::dialogs::shape_dialog::outline_box(&shape_path(&h)).unwrap();
    assert!((bb.x0 - 100.0).abs() < 1e-6 && (bb.y0 - 350.0).abs() < 1e-6, "top-left kept: {bb:?}");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), before + 1, "one history step");
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Scale Paths"));
}

#[test]
fn with_a_saved_path_targeted_w_and_h_are_greyed_and_empty_before_path_operations() {
    let mut h = harness(Tool::PathSelection);
    shape(&mut h);
    let square = json!({"subpaths": [{"closed": true, "knots": [[100, 30], [150, 30], [150, 80], [100, 80]]}]});
    h.state_mut().run("path.set", json!({"name": "Path 1", "path": square})).unwrap();
    h.state_mut().ui.selected_path = Some("Path 1".into());
    h.run_steps(4);
    assert_greyed_size_cells(&h, "saved path targeted over a shape layer");
    assert!(bar_field(&h, HT).rect().right() <= bar_node(&h, PATH_OPS).rect().left(), "H before Path operations");
}

/// The work path selected in the Paths panel over a live shape: Path Selection moves the work path, not the shape, so
/// W and H are greyed and empty, as for a saved path (#22806 review).
#[test]
fn with_the_work_path_targeted_w_and_h_are_greyed_and_empty() {
    let mut h = harness(Tool::PathSelection);
    shape(&mut h);
    let square = json!({"subpaths": [{"closed": true, "knots": [[100, 30], [150, 30], [150, 80], [100, 80]]}]});
    h.state_mut().run("path.set", json!({"path": square})).unwrap();
    assert!(h.state().session.active().unwrap().doc.work_path.is_some(), "a work path");
    h.state_mut().ui.selected_path = Some("work".into());
    h.run_steps(4);
    assert_greyed_size_cells(&h, "work path targeted over a shape layer");
    assert_greyed_stroke_cells(&h, "work path targeted over a shape layer");
}

/// A live shape locked with Lock All or Lock Image Pixels can't be scaled (`shape.edit` refuses it), so W, link and H
/// are greyed, still showing its size; unlocked again they are live (CodeRabbit on #22806).
#[test]
fn a_locked_live_shape_greys_w_link_and_h() {
    let mut h = harness(Tool::PathSelection);
    shape(&mut h);
    let id = h.state().session.active().unwrap().active_layer.unwrap();
    for locks in [json!({"all": true}), json!({"pixels": true})] {
        h.state_mut().run("layer.setProps", json!({"layer": id.0, "locks": locks})).unwrap();
        h.run_steps(4);
        for label in [W, HT] {
            assert!(bar_field(&h, label).accesskit_node().is_disabled(), "{locks}: {label} greyed");
        }
        assert!(bar_node(&h, LINK).accesskit_node().is_disabled(), "{locks}: link greyed");
        assert_eq!((shown(&h, W), shown(&h, HT)), (30.0, 20.0), "{locks}: the size still shows");
        h.state_mut().run("layer.setProps", json!({"layer": id.0, "locks": {"all": false, "pixels": false}})).unwrap();
        h.run_steps(4);
        assert!(!bar_field(&h, W).accesskit_node().is_disabled() && !bar_field(&h, HT).accesskit_node().is_disabled(), "unlocked: live");
    }
}

#[test]
fn box_axis_scale_refuses_what_is_not_a_size() {
    use crate::shape_options::box_axis_scale;
    let bb = [10.0, 10.0, 40.0, 30.0];
    assert_eq!(box_axis_scale(bb, "w", 60.0), Some([2.0, 0.0, 0.0, 1.0, -10.0, 0.0]));
    assert_eq!(box_axis_scale(bb, "h", 10.0), Some([1.0, 0.0, 0.0, 0.5, 0.0, 5.0]));
    for v in [0.0, -5.0, f64::NAN, f64::INFINITY] {
        assert_eq!(box_axis_scale(bb, "w", v), None, "{v}");
    }
    assert_eq!(box_axis_scale(bb, "w", 30.0), None, "no change");
    assert_eq!(box_axis_scale([5.0, 5.0, 50.0, 5.0], "h", 10.0), None, "a box with no height");
}

/// The active shape layer's live shape.
fn live_shape(h: &H) -> Option<photocraft_doc::LiveShape> {
    let st = h.state().session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        photocraft_doc::LayerContent::Shape(sh) => sh.live.clone(),
        _ => panic!("a shape layer"),
    }
}

/// W or H alone scales a diagonal arrow unevenly, which skews its head, so `shape.edit` would turn it into a plain
/// path and drop its arrow settings: W, link and H are greyed, still showing its size. A horizontal arrow keeps its arrow settings under that scale, so its W stays live (CodeRabbit on #22806).
#[test]
fn a_diagonal_arrow_greys_w_and_h_so_its_arrow_settings_stay() {
    let mut h = harness(Tool::PathSelection);
    let arrow = json!({"kind": "line", "from": [20, 20], "to": [100, 80], "weight": 4, "arrowEnd": true, "arrowWidth": 5, "arrowLength": 10});
    h.state_mut().run("shape.create", arrow).unwrap();
    h.run_steps(4);
    let before = live_shape(&h);
    assert!(matches!(before, Some(photocraft_doc::LiveShape::ArrowLine { .. })), "a live arrow, got {before:?}");
    let (w, hh) = (shown(&h, W), shown(&h, HT));
    for label in [W, HT] {
        assert!(bar_field(&h, label).accesskit_node().is_disabled(), "diagonal arrow: {label} greyed");
    }
    assert!(bar_node(&h, LINK).accesskit_node().is_disabled(), "diagonal arrow: link greyed");
    assert!(w > 0.0 && hh > 0.0, "the size still shows: {w} x {hh}");
    assert_eq!(live_shape(&h), before, "the arrow stays live and unchanged");

    let mut h = harness(Tool::PathSelection);
    let flat = json!({"kind": "line", "from": [20, 40], "to": [100, 40], "weight": 4, "arrowEnd": true, "arrowWidth": 5, "arrowLength": 5});
    h.state_mut().run("shape.create", flat).unwrap();
    h.run_steps(4);
    assert!(!bar_field(&h, W).accesskit_node().is_disabled(), "horizontal arrow: W live");
    // A whole number: a typed decimal point depends on the system locale.
    type_into(&mut h, W, "160");
    assert!(matches!(live_shape(&h), Some(photocraft_doc::LiveShape::ArrowLine { .. })), "the horizontal arrow stays live");
    assert_eq!(shown(&h, W), 160.0, "and takes the new width");
    let before = live_shape(&h);
    type_into(&mut h, W, "1");
    assert_eq!(live_shape(&h), before, "a width too small for the arrowhead is refused");
    assert!(h.state().ui.status_error, "and says why");
}

/// A unit typed into W stays on the field, as on the Line tool's bar (#28400), and a component picked with Path
/// Selection stays picked when W scales the shape.
#[test]
fn a_typed_unit_stays_and_the_picked_component_too() {
    use crate::direct_select::{DirectSelection, Owner, PathRef, path_of, still_valid};
    let mut h = harness(Tool::PathSelection);
    shape(&mut h);
    let layer = h.state().session.active().unwrap().active_layer.unwrap().0;
    let picked = PathRef::Layer(layer);
    let app = h.state_mut();
    let signature = path_of(app, &picked).map(|p| crate::path_components::selection_signature(&p));
    let (owner, anchors) = (Owner::current(app), (0..4).map(|k| [0, k]).collect());
    app.ui.direct_selection = DirectSelection { target: Some(picked), anchors, owner, signature, ..Default::default() };
    h.run_steps(4);
    type_into(&mut h, W, "1 in");
    let ppi = f64::from(h.state().session.active().unwrap().doc.resolution_dpi);
    assert!((live_rect(&h)[2] - ppi).abs() < 0.01, "one inch wide: {:?}", live_rect(&h));
    let text = bar_field(&h, W).accesskit_node().value().unwrap_or_default();
    assert!(text.contains("in"), "W shows inches, got {text:?}");
    // A later edit elsewhere asks for the component's signature: it is the scaled path's.
    h.state_mut().run("layer.setProps", json!({"layer": layer, "opacity": 0.5})).unwrap();
    h.run_steps(4);
    let app = h.state();
    assert_eq!(app.ui.direct_selection.target, Some(picked));
    assert!(still_valid(app, &app.ui.direct_selection), "the component is still picked");
}
