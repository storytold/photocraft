//! #12928: with Quick Selection, the options-bar brush chip opens the compact tip editor, and a typed Spacing is one
//! brush edit. The rows are the Color Replacement tool's (`color_replacement_popup_tests`) without the "Tolerance:"
//! select (`compact_popup_pen_labels_tests`).

use crate::app::framework::BuildApp as _;
use egui::accesskit::Role;
use egui::{Event, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// An app with `tool` picked, with the bar's picker field open over the canvas.
fn opened(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.sync_views();
    let mut h = Harness::builder().with_size(vec2(1200.0, 900.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| {
                ui.horizontal(|ui| crate::brush_picker::show_field(ui, app, true));
                crate::canvas::testing::document_area(app, ui);
            });
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h.get_all_by_role(Role::ComboBox).next().expect("the closed brush field").click();
    h.run_steps(4);
    h
}

#[test]
fn a_typed_spacing_is_one_brush_edit() {
    let mut h = opened(Tool::QuickSelection);
    let journal = h.state().session.journal.len();
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some("Spacing")).expect("the Spacing field").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(Event::Text("40".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!((h.state().session.tools.brush.spacing - 0.4).abs() < 1e-4, "the typed Spacing applies");
    let ids: Vec<&str> = h.state().session.journal[journal..].iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["tools.setBrush"], "one brush edit");
}
