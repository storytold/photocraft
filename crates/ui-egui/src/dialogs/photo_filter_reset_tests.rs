//! #25857: Alt+Cancel (Reset) in the Photo Filter dialog restores Warming Filter (85) and 25 % but keeps
//! Preserve Luminosity as the user left it.

use egui::accesskit::Toggled;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::{HostedAdjustDialog, open, open_value};
use crate::PhotocraftApp;
use crate::adjust_editors::values;

const PHOTO_FILTER: &str = "image.adjustments.photoFilter";

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    let app = PhotocraftApp::new(session, crate::Services::default());
    let h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h
}

fn params(app: &mut PhotocraftApp) -> Value {
    let id = open_value(app).expect("the Photo Filter dialog is open").id;
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedAdjustDialog>(id).expect("the hosted dialog is open");
    dialog.value().params(dialog.edited())
}

/// Writes Cooling Filter (80), 60 % and `preserve` into the open dialog, as an edit by the user.
fn set_cooling(app: &mut PhotocraftApp, preserve: bool) {
    let mut current = params(app);
    let object = current.as_object_mut().expect("object parameters");
    object.insert("color".into(), json!("#006dff"));
    object.insert("density".into(), json!(60));
    object.insert("preserveLuminosity".into(), json!(preserve));
    let id = open_value(app).expect("the Photo Filter dialog is open").id;
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedAdjustDialog>(id).expect("the hosted dialog is open");
    let value = values::from_params("photoFilter", &current, &dialog.value().cx).expect("the edited parameters read back");
    dialog.value_mut().value = value;
}

/// Holds Alt, which turns Cancel into Reset, and presses Reset.
fn press_reset(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
    h.run_steps(2);
    let reset = h.get_by_label("Reset").rect().center();
    h.event(egui::Event::PointerMoved(reset));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: reset, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(3);
}

fn preserve_checkbox(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<Toggled> {
    h.get_by_label("Preserve luminosity").accesskit_node().toggled()
}

#[test]
fn reset_restores_warming_85_and_25_percent_and_keeps_preserve_luminosity() {
    for preserve in [false, true] {
        let mut h = harness();
        open(h.state_mut(), PHOTO_FILTER).expect("Photo Filter opens");
        h.run_steps(3);
        set_cooling(h.state_mut(), preserve);
        h.run_steps(3);
        let before = params(h.state_mut());
        assert_eq!(before["color"], json!("#006dff"), "Cooling Filter (80) before Reset: {before}");
        assert_eq!(before["preserveLuminosity"], json!(preserve));

        press_reset(&mut h);
        let reset = params(h.state_mut());
        assert_eq!(reset["color"], json!("#ec8a00"), "Warming Filter (85) after Reset: {reset}");
        assert_eq!(reset["density"].as_f64(), Some(25.0), "25 % after Reset: {reset}");
        assert_eq!(reset["preserveLuminosity"], json!(preserve), "Reset keeps Preserve Luminosity {preserve}: {reset}");
        let shown = if preserve { Toggled::True } else { Toggled::False };
        assert_eq!(preserve_checkbox(&h), Some(shown), "the checkbox shows the kept state");
    }
}

#[test]
fn reset_uses_the_opening_value_after_an_edit_before_the_first_frame() {
    let mut h = harness();
    open(h.state_mut(), PHOTO_FILTER).expect("Photo Filter opens");
    set_cooling(h.state_mut(), false);
    h.run_steps(3);
    assert_eq!(params(h.state_mut())["density"].as_f64(), Some(60.0));
    press_reset(&mut h);
    let reset = params(h.state_mut());
    assert_eq!(reset["color"], json!("#ec8a00"));
    assert_eq!(reset["density"].as_f64(), Some(25.0));
    assert_eq!(reset["preserveLuminosity"], json!(false));
}
