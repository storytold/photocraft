//! #16728: Puppet Warp is listed but cannot be chosen while the transform box is open.

use egui::Modifiers;
use egui_kittest::kittest::NodeT;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::to_screen;
use crate::canvas_tool_menu::tests::{harness, menu_row, right_click};

#[test]
fn free_transform_box_lists_puppet_warp_disabled() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();

    let mut h = harness(app);
    let at = to_screen(h.state(), [32.0, 24.0]);
    right_click(&mut h, at, Modifiers::NONE);
    h.run_steps(2);

    assert!(menu_row(&h, "Puppet Warp").expect("Puppet Warp in the box menu").accesskit_node().is_disabled());
    assert!(!menu_row(&h, "Warp").expect("Warp in the box menu").accesskit_node().is_disabled());
    assert!(h.state().ui.transform.is_some(), "opening the menu leaves the transform box open");
}
