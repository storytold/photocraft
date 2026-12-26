//! A new, empty note is editable and no longer needs the prompt to select a note (#31278).

use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use crate::PhotocraftApp;

pub(super) fn panel() -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(400.0, 400.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                super::notes_panel::body(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(4);
    h
}

pub(super) fn shows_hint(h: &egui_kittest::Harness<'_, Box<PhotocraftApp>>, hint: &str) -> bool {
    fn paints(shape: &egui::Shape, hint: &str) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.text() == hint,
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| paints(shape, hint)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().any(|clipped| paints(&clipped.shape, hint)),
            _ => false,
        }
    }
    h.output().shapes.iter().any(|clipped| paints(&clipped.shape, hint))
}

#[test]
fn only_the_unselected_notes_field_prompts_for_a_note() {
    let mut h = panel();
    h.state_mut().run("notes.add", json!({"x": 10, "y": 10, "text": ""})).unwrap();
    h.state_mut().ui.analysis.note_selected = Some(0);
    h.run_steps(4);
    let field = h.get_by_label("Notes");
    assert!(!field.accesskit_node().is_disabled());
    assert!(!shows_hint(&h, "Click a note to view or edit"));
    assert!(!shows_hint(&h, "Use the Note tool to add a note"));

    h.state_mut().ui.analysis.note_selected = None;
    h.run_steps(4);
    let field = h.get_by_label("Notes");
    assert!(field.accesskit_node().is_disabled());
    assert!(shows_hint(&h, "Click a note to view or edit"));
}
