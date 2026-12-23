//! #25072: Escape in the Brush Preset picker's search field closes the picker and puts the brush back, text or not; the
//! next opening has an empty search.

use crate::app::framework::BuildApp as _;
use egui::{Event, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// The canvas picker open on a 13 px Soft Round brush.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("tools.setBrush", json!({"preset": "Soft Round"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 13}})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            // The canvas shows the picker itself (`canvas_tool_menu::run`).
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    open(&mut h);
    h
}

fn open(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let c = h.state().last_canvas_rect.center();
    crate::brush_picker::open(h.state_mut(), [c.x, c.y]);
    h.run_steps(3);
}

fn search_text(h: &Harness<'static, Box<PhotocraftApp>>) -> String {
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Search").value().unwrap_or_default()
}

#[test]
fn one_escape_in_the_search_field_closes_the_picker_and_the_next_opening_has_no_search() {
    let mut h = harness();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Search").click();
    h.run_steps(2);
    h.event(Event::Text("OPACITY".into()));
    h.run_steps(2);
    assert_eq!(search_text(&h), "OPACITY", "the search holds the text");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().ui.brush_picker, None, "one Escape closes the picker");
    assert_eq!(h.state().session.tools.brush.size, 13.0, "and the brush is as it was");
    open(&mut h);
    assert_eq!(search_text(&h), "", "the next opening has an empty search");
}
