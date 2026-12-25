//! #28241: a brush preset made with the Eraser and Include Tool Settings brings the Eraser's Brush or Pencil mode back.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::new_layer_ui::testing::{set, top};
use crate::state::Tool;
use crate::{PhotocraftApp, dialogs::brush_preset_dialog};

#[test]
fn a_preset_made_with_tool_settings_brings_the_eraser_mode_back() {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default())
    });
    h.run_steps(6);
    h.state_mut().ui.tool = Tool::Eraser;
    for (name, mode, tool_settings) in [("Pencil", "pencil", true), ("Brush", "brush", true), ("Bare", "pencil", false)] {
        h.state_mut().ui.tool_options.eraser_mode = mode.into();
        brush_preset_dialog::open(h.state_mut(), None);
        h.run_steps(6);
        let id = top(h.state());
        set(h.state_mut(), id, "name", json!(name)).unwrap();
        set(h.state_mut(), id, "toolSettings", json!(tool_settings)).unwrap();
        h.run_steps(2);
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
    }
    let mut pick = |tool: Tool, mode: &str, name: &str| {
        let app = h.state_mut();
        app.ui.tool = tool;
        app.ui.tool_options.eraser_mode = mode.into();
        app.run("tools.setBrush", json!({"preset": name})).unwrap();
        app.ui.tool_options.eraser_mode.clone()
    };
    assert_eq!(pick(Tool::Eraser, "brush", "Pencil"), "pencil");
    assert_eq!(pick(Tool::Eraser, "pencil", "Brush"), "brush");
    assert_eq!(pick(Tool::Eraser, "brush", "Bare"), "brush", "made without the tool settings, it leaves the mode alone");
    assert_eq!(pick(Tool::Eraser, "block", "Pencil"), "block", "Block mode stays");
    assert_eq!(pick(Tool::Brush, "brush", "Pencil"), "brush", "another tool leaves the Eraser alone");
}
