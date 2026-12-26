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

#[test]
fn direct_selection_draws_the_same_order() {
    let mut h = harness(Tool::DirectSelection);
    shape(&mut h);
    let style = bar_node(&h, STYLE).rect();
    let ops = bar_node(&h, PATH_OPS).rect();
    assert!(style.right() <= ops.left(), "Path operations {ops:?} after stroke type {style:?}, as on the Path Selection bar");
}
