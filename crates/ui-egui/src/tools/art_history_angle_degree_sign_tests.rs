//! #18225: the Art History Brush's Angle field reads back the degree symbol it draws, so a typed
//! "30°" commits as 30 instead of being refused, and one past the range clamps with the same alert
//! a bare number raises. Only the Angle field was given the degree kind, so the other whole cells
//! with a unit read exactly as before.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::retouch_ui::bar::history::ART_HISTORY_TOLERANCE_ALERT;
use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The options bar with the Art History Brush active, and the dialog host its alerts open on.
fn bar() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = Tool::ArtHistoryBrush;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The number field named `label`, with or without its caption's colon.
fn field<'a>(h: &'a H, label: &str) -> Option<egui_kittest::Node<'a>> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
}

/// Types `text` into the field named `label` and commits it with Enter.
fn type_into(h: &mut H, label: &str, text: &str) {
    field(h, label).unwrap_or_else(|| panic!("the {label} field")).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

/// The messages of the open framework alerts.
fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

/// The live brush's angle, in whole degrees.
fn angle(h: &H) -> f32 {
    h.state().session.tools.brush.angle.round()
}

#[test]
fn a_typed_degree_sign_commits_the_number_in_front_of_it() {
    for (typed, want) in [("30°", 30.0), ("90°", 90.0), ("0°", 0.0), ("-45°", -45.0)] {
        let mut h = bar();
        type_into(&mut h, "Angle", typed);
        assert_eq!(angle(&h), want, "typed {typed}");
        assert!(alerts(&h).is_empty(), "typed {typed}: a value inside the range raises no alert, got {:?}", alerts(&h));
    }
}

#[test]
fn a_degree_sign_past_the_range_clamps_like_the_bare_number() {
    // The bare number is the behaviour to match, so it is measured here rather than assumed.
    for typed in ["400", "400°"] {
        let mut h = bar();
        type_into(&mut h, "Angle", typed);
        assert_eq!(angle(&h), 180.0, "{typed} clamps to the top of the range");
        assert_eq!(alerts(&h).len(), 1, "{typed} raises one range alert, got {:?}", alerts(&h));
    }
}

#[test]
fn a_bare_number_and_a_leading_space_keep_working() {
    for (typed, want) in [("30", 30.0), (" 30", 30.0), ("-180", -180.0)] {
        let mut h = bar();
        type_into(&mut h, "Angle", typed);
        assert_eq!(angle(&h), want, "typed {typed:?}");
        assert!(alerts(&h).is_empty(), "typed {typed:?} raises no alert");
    }
}

/// The degree kind was given to the Angle field alone. Tolerance is the neighbouring whole cell with
/// a unit, and a typed percent sign stays refused there: the shared cell did not start reading units
/// for everyone. The refused value differs from the committed one, so reading "55%" as 55 would
/// show (eliets2 on #18710).
#[test]
fn the_neighbouring_tolerance_field_still_refuses_a_typed_unit() {
    let mut h = bar();
    type_into(&mut h, "Tolerance", "40");
    assert_eq!(h.state().ui.tool_options.art_history_tolerance, 40.0, "a bare 40 commits");
    type_into(&mut h, "Tolerance", "55");
    assert_eq!(h.state().ui.tool_options.art_history_tolerance, 55.0, "a bare 55 commits, so 55 is in range");
    type_into(&mut h, "Tolerance", "40");
    type_into(&mut h, "Tolerance", "55%");
    assert_eq!(h.state().ui.tool_options.art_history_tolerance, 40.0, "a typed percent sign is refused, as before this change");
    assert!(!alerts(&h).contains(&ART_HISTORY_TOLERANCE_ALERT.to_string()), "a refused commit is not a range alert");
}
