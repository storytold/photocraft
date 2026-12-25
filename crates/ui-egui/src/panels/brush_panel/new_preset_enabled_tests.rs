//! #28237: New Brush Preset is greyed in both brush panels and in the Brush Settings menu while the current tool has no
//! brush preset, and follows a switch of the tool or of the Eraser's Mode while the panels stay open.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;
use crate::state::Tool;

/// Each way to New Brush Preset: whether the Brushes panel's button and the Brush Settings panel's are live, and its menu
/// row's state, which has to be there: a command without one is not greyed.
fn live(h: &Harness<'_, Box<PhotocraftApp>>) -> ([bool; 2], CommandState) {
    let button = |label: &str| !h.get_by_role_and_label(Role::Button, label).accesskit_node().is_disabled();
    let row = CommandRef::from(BrushSettingsCommand::NewPreset);
    let states = source_states(h.state(), "brushSettings");
    let (_, menu) = states.iter().find(|(command, _)| *command == row).expect("a state for the menu row");
    ([button("New"), button("Create new brush from these settings")], menu.clone())
}

#[test]
fn new_brush_preset_needs_a_tool_with_a_brush_preset() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 1200.0)).build_ui_state(
        move |ui, app| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), crate::theme::AppTheme::pro());
                ready = true;
                return;
            }
            for (id, height) in [("brushes", 450.0), ("brushSettings", 700.0)] {
                ui.allocate_ui(vec2(900.0, height), |ui| (crate::panels::registry::entry(id).expect("a brush panel").body)(app, ui));
            }
        },
        app,
    );
    let steps = [
        (Tool::Brush, "brush", true),
        (Tool::Move, "brush", false),
        (Tool::Smudge, "brush", true),
        (Tool::QuickSelection, "brush", false),
        (Tool::Eraser, "brush", true),
        (Tool::Eraser, "block", false),
        (Tool::Eraser, "pencil", true),
        (Tool::SpotHealing, "pencil", false),
    ];
    for (tool, mode, enabled) in steps {
        h.state_mut().ui.tool = tool;
        crate::canvas::strokes::set_eraser_mode(h.state_mut(), mode);
        h.run_steps(3);
        assert_eq!(live(&h), ([enabled; 2], CommandState::new().enabled(enabled)), "{tool:?}, Eraser mode {mode}");
    }
}
