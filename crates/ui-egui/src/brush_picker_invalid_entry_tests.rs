//! #25073: text that is no whole number in the Brush Preset picker's Size or Hardness ("8 30", "8x", "abc") opens the
//! invalid-entry alert, keeps the last value and closes the picker; after OK it stays closed. A number out of range keeps
//! the range alert with the picker open.

use crate::app::framework::BuildApp as _;
use egui::{Event, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// The canvas picker open on a 13 px, 50 % hardness brush, with the dialogs drawn after it.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 13, "hardness": 0.5}})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            // The canvas shows the picker itself (`canvas_tool_menu::run`).
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let c = h.state().last_canvas_rect.center();
    crate::brush_picker::open(h.state_mut(), [c.x, c.y]);
    h.run_steps(3);
    h
}

/// Type `text` into the picker's `n`th spin field (0 Size, 1 Hardness), then Tab.
fn type_into(h: &mut Harness<'static, Box<PhotocraftApp>>, n: usize, text: &str) {
    h.get_all_by_role(egui::accesskit::Role::SpinButton).nth(n).expect("the field").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

fn alerts(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    h.state().framework.dialogs.open_dialogs().len()
}

fn size_and_hardness(h: &Harness<'static, Box<PhotocraftApp>>) -> (f32, f32) {
    let b = &h.state().session.tools.brush;
    (b.size, b.hardness)
}

fn invalid_entry_shown(h: &Harness<'static, Box<PhotocraftApp>>) -> bool {
    h.query_by_label_contains("Invalid numeric entry").is_some()
}

#[test]
fn text_that_is_no_number_alerts_keeps_the_value_and_closes_the_picker() {
    for (n, typed) in [(0, "8 30"), (0, "8x"), (0, "abc"), (1, "abc"), (1, "8x")] {
        let mut h = harness();
        type_into(&mut h, n, typed);
        assert_eq!(size_and_hardness(&h), (13.0, 0.5), "{typed:?} in field {n}: the value stays");
        assert_eq!(alerts(&h), 1, "{typed:?} in field {n}: one alert");
        assert!(invalid_entry_shown(&h), "{typed:?} in field {n}: the invalid-entry alert");
        assert_eq!(h.state().ui.brush_picker, None, "{typed:?} in field {n}: the picker closes");
        h.get_by_label("OK").click();
        h.run_steps(4);
        assert_eq!(alerts(&h), 0, "{typed:?}: OK closes the alert");
        assert_eq!(h.state().ui.brush_picker, None, "{typed:?}: the picker stays closed after OK");
        assert_eq!(size_and_hardness(&h), (13.0, 0.5), "{typed:?}: OK keeps the value");
    }
}

#[test]
fn a_number_in_range_is_taken_and_one_out_of_range_keeps_the_picker_open() {
    let mut h = harness();
    type_into(&mut h, 0, "40");
    assert_eq!((size_and_hardness(&h).0, alerts(&h)), (40.0, 0), "a number in range is taken");
    assert!(h.state().ui.brush_picker.is_some());
    type_into(&mut h, 0, "9999");
    assert_eq!((size_and_hardness(&h).0, alerts(&h)), (5000.0, 1), "out of range: the range alert");
    assert!(!invalid_entry_shown(&h), "and not the invalid-entry alert");
    assert!(h.state().ui.brush_picker.is_some(), "the picker stays open");
}
