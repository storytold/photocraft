//! Warp Text orientation follows the selected style (#32427).

use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;

type Harness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

fn harness(vertical: bool) -> Harness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.run("type.create", json!({"text": "Warp", "x": 20, "y": 120, "size": 60})).unwrap();
    if vertical {
        app.run("type.warpText", json!({"style":"arc", "orientation":"vertical"})).unwrap();
    }
    let h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h
}

#[test]
fn orientation_radios_follow_the_style_and_keep_the_selected_value() {
    let mut h = harness(false);
    let id = open(h.state_mut(), "type.warpText").unwrap();
    h.run_steps(3);
    for (style, disabled) in [
        ("none", true),
        ("fisheye", true),
        ("inflate", true),
        ("twist", true),
        ("arc", false),
        ("arcLower", false),
        ("arcUpper", false),
        ("arch", false),
        ("bulge", false),
        ("shellLower", false),
        ("shellUpper", false),
        ("flag", false),
        ("wave", false),
        ("fish", false),
        ("rise", false),
        ("squeeze", false),
    ] {
        let ctx = h.ctx.clone();
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "style", json!(style)).unwrap();
        h.run_steps(3);
        for name in ["Horizontal", "Vertical"] {
            assert_eq!(h.get_by_role_and_label(Role::RadioButton, name).accesskit_node().is_disabled(), disabled, "{style}: {name}");
        }
    }
    assert_eq!(h.get_by_role_and_label(Role::RadioButton, "Horizontal").accesskit_node().toggled(), Some(Toggled::True));
    h.get_by_role_and_label(Role::RadioButton, "Vertical").click();
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::RadioButton, "Vertical").accesskit_node().toggled(), Some(Toggled::True));
}

#[test]
fn stored_vertical_orientation_is_shown() {
    let mut h = harness(true);
    open(h.state_mut(), "type.warpText").unwrap();
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::RadioButton, "Vertical").accesskit_node().toggled(), Some(Toggled::True));
}
