//! #12901: the Pen, Freeform Pen and Curvature Pen options bar shows the Path alignment and Path arrangement buttons
//! right after Path Operations. Their menus list the reference's entries in order, and every entry is greyed: with no
//! path as with components (the Pen tools select none, so nothing would act). The three Pens share the bar.

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::test_input::harness;
use crate::PhotocraftApp;
use crate::state::Tool;
const ALIGN: [&str; 6] =
    ["Align Left Edges", "Align Horizontal Centers", "Align Right Edges", "Align Top Edges", "Align Vertical Centers", "Align Bottom Edges"];
const DISTRIBUTE: [&str; 6] = [
    "Distribute Left Edges",
    "Distribute Horizontal Centers",
    "Distribute Right Edges",
    "Distribute Top Edges",
    "Distribute Vertical Centers",
    "Distribute Bottom Edges",
];
const SPACING: [&str; 2] = ["Distribute Horizontally", "Distribute Vertically"];
const ARRANGE: [&str; 4] = ["Bring Shape To Front", "Bring Shape Forward", "Send Shape Backward", "Send Shape To Back"];

/// The vertical centre and the left and right edges of the bar button labelled `label`.
fn button(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> (f32, f32, f32) {
    let r = h.get_by_label(label).rect();
    (r.center().y, r.left(), r.right())
}

#[test]
fn the_two_buttons_follow_path_operations() {
    let h = harness(Tool::Pen);
    let (ops_y, _, ops_right) = button(&h, "Path operations");
    let (align_y, align_left, align_right) = button(&h, "Path alignment");
    let (arrange_y, arrange_left, _) = button(&h, "Path arrangement");
    assert!(ops_right <= align_left && align_right <= arrange_left, "operations, alignment, arrangement in order");
    assert!((align_y - ops_y).abs() < 4.0 && (arrange_y - ops_y).abs() < 4.0, "on the bar's row");
}

#[test]
fn both_menus_list_every_entry_greyed_with_two_components() {
    let mut h = harness(Tool::Pen);
    let subpaths = [10.0, 60.0].map(|x| json!({"closed": true, "knots": [[x, 10.0], [x + 40.0, 10.0], [x + 20.0, 60.0]]}));
    h.state_mut().run("path.set", json!({"name": "work", "path": {"subpaths": subpaths}})).unwrap();
    h.run_steps(3);
    let entries: Vec<&str> = ALIGN.into_iter().chain(DISTRIBUTE).chain(SPACING).collect();
    for (menu, entries) in [("Path alignment", &entries[..]), ("Path arrangement", &ARRANGE[..])] {
        h.get_by_label(menu).click();
        h.run_steps(4);
        let mut last = f32::MIN;
        for name in entries {
            let node = h.get_by_label(name);
            assert!(node.accesskit_node().is_disabled(), "{menu}: {name} greyed");
            assert!(node.rect().top() >= last, "{menu}: {name} in order");
            last = node.rect().top();
        }
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
    }
}
