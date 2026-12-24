//! #28230: with the Pattern Stamp the New Brush dialog has Include Pattern in the place of Include Color, and a preset
//! made with it brings its pattern back.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::new_layer_ui::testing::{set, top};
use crate::retouch_ui::pattern_stamp_pattern_id;
use crate::state::Tool;
use crate::{PhotocraftApp, dialogs::brush_preset_dialog};

type App = Harness<'static, Box<PhotocraftApp>>;

/// Makes a preset of the current brush through the dialog, with Include Pattern as given.
fn make_preset(h: &mut App, name: &str, include: bool) {
    brush_preset_dialog::open(h.state_mut(), None);
    h.run_steps(6);
    let id = top(h.state());
    set(h.state_mut(), id, "name", json!(name)).unwrap();
    set(h.state_mut(), id, "pattern", json!(include)).unwrap();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
}

#[test]
fn a_preset_restores_its_pattern_only_with_the_box_on_and_the_pattern_stamp() {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default())
    });
    h.run_steps(6);
    let pattern = |h: &App, i: usize| Some(h.state().session.patterns.items[i].id.clone());
    let (made_with, other) = (pattern(&h, 1), pattern(&h, 2));
    h.state_mut().ui.tool = Tool::PatternStamp;
    h.state_mut().ui.tool_options.pattern_stamp_pattern = made_with.clone();

    brush_preset_dialog::open(h.state_mut(), None);
    h.run_steps(6);
    let shown = |h: &App, name: &str| h.query_by_role_and_label(Role::CheckBox, name).is_some();
    assert!(shown(&h, "Include Pattern") && !shown(&h, "Include Color"), "in the place of Include Color");
    h.get_by_role_and_label(Role::CheckBox, "Include Tool Settings").click();
    h.run_steps(6);
    assert!(!shown(&h, "Include Pattern"), "only with the tool settings");
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);

    make_preset(&mut h, "With", true);
    make_preset(&mut h, "Without", false);
    let mut pick = |tool: Tool, name: &str| {
        let app = h.state_mut();
        app.ui.tool = tool;
        app.ui.tool_options.pattern_stamp_pattern = other.clone();
        app.run("tools.setBrush", json!({"preset": name})).unwrap();
        pattern_stamp_pattern_id(app)
    };
    assert_eq!(pick(Tool::PatternStamp, "Without"), other, "the current pattern stays");
    assert_eq!(pick(Tool::PatternStamp, "With"), made_with, "the preset's pattern is back");
    assert_eq!(pick(Tool::Brush, "With"), other, "another tool leaves the Pattern Stamp's pattern alone");
}
