//! #16203: while type mask text is edited, the Type task bar's colour swatch is greyed out and a click on it opens
//! no colour picker. Type text keeps a live swatch.

use egui::accesskit::Role;
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

/// New text started with `tool` by a click in the canvas, the task bar under it.
fn editing(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    app.ui.panels.context_task_bar = true;
    let mut h = app_harness(app);
    let pos = h.state().last_canvas_rect.center();
    h.hover_at(pos);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    h.event(egui::Event::Text("Lorem".into()));
    h.run_steps(2);
    assert!(h.state().ui.text_edit.as_ref().is_some_and(|ed| ed.mask == tool.is_type_mask()), "{tool:?}: editing new text");
    h
}

/// Whether the task bar's colour swatch reports itself disabled, after a click on it, and whether the click opened
/// a dialog (the colour picker).
fn click_swatch(h: &mut Harness<'_, Box<PhotocraftApp>>) -> (bool, bool) {
    assert!(!h.state().dialog_open(), "no dialog before the click");
    let swatch = h.get_by_role_and_label(Role::ColorWell, "Set text color");
    let disabled = swatch.accesskit_node().is_disabled();
    swatch.click();
    h.run_steps(3);
    (disabled, h.state().dialog_open())
}

#[test]
fn the_colour_swatch_is_disabled_while_mask_type_is_edited() {
    for tool in [Tool::HorizontalTypeMask, Tool::VerticalTypeMask] {
        let mut h = editing(tool);
        assert_eq!(click_swatch(&mut h), (true, false), "{tool:?}: a greyed swatch that opens no colour picker");
    }

    let mut h = editing(Tool::Type);
    assert_eq!(click_swatch(&mut h), (false, true), "type text: a live swatch that opens the colour picker");
}
