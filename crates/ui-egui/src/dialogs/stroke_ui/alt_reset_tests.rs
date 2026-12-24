//! #26646: Alt+Reset keeps the live swatch while restoring Stroke's other defaults.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::color_source_tests::{app, confirm_outside, fields};
use super::*;
use crate::smart_filter_dialog::tests::{open_count, set};

#[test]
fn alt_reset_keeps_the_edited_swatch_and_escape_discards_the_reset() {
    let app = app();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    confirm_outside(h.state_mut());
    let history = h.state().session.active().unwrap().history.past_len();
    let id = open(h.state_mut());
    assert_eq!(fields(h.state(), id).number("width"), Some(10.0));
    set(h.state_mut(), id, "color", json!("#00ff00"));
    h.run_steps(4);
    h.get_by_label("Cancel").click_modifiers(egui::Modifiers::ALT);
    h.run_steps(4);
    let f = fields(h.state(), id);
    assert_eq!(f.color("color"), Some([0.0, 1.0, 0.0]));
    assert_eq!(f.number("width"), Some(1.0));
    assert_eq!(f.text("location"), Some("center"));
    assert_eq!(f.text("mode"), Some("normal"));
    assert_eq!(f.number("opacity"), Some(100.0));
    assert_eq!(f.bool("preserveTransparency"), Some(false));

    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!(open_count(h.state()), 0);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
    assert_eq!(h.state().session.tools.foreground, [1.0, 0.0, 0.0, 1.0]);
    let id = open(h.state_mut());
    assert_eq!(fields(h.state(), id).number("width"), Some(10.0));
    assert_eq!(fields(h.state(), id).text("location"), Some("outside"));
}

#[test]
fn reset_keeps_the_forced_transparency_lock() {
    let mut app = app();
    app.run("layer.toggleLockTransparency", json!({})).unwrap();
    let id = open(&mut app);
    set(&mut app, id, "width", json!(5));
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.reset_by_id(&ctx, id));
    assert_eq!(fields(&app, id).bool("preserveTransparency"), Some(true));
    assert!(app.framework.dialogs.set_json_field(&ctx, id, "preserveTransparency", json!(false)).is_err());
}
