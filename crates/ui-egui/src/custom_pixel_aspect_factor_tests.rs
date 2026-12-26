//! View › Pixel Aspect Ratio › Custom Pixel Aspect Ratio…: what the Factor field stores (#27906).

use craft::i18n::Format;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const CUSTOM: &str = "view.pixelAspectRatio.custom";

type H = Harness<'static, Box<PhotocraftApp>>;

fn invoke(app: &mut PhotocraftApp, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, CUSTOM, params)
}

/// Puts the app's shared number format back when the test ends, also by panic.
struct ResetFormat;

impl Drop for ResetFormat {
    fn drop(&mut self) {
        crate::i18n::framework_i18n().reset_format();
    }
}

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    // A frame first: an app that has not drawn yet opens the dialog with a fallback number format.
    h.run_steps(2);
    h
}

/// Types `text` over Factor in a fresh dialog and presses Enter once: the one factor then saved.
fn enter(h: &mut H, text: &str) -> f32 {
    h.state_mut().ui.shell.custom_pars.clear();
    invoke(h.state_mut(), json!({})).unwrap();
    h.run_steps(4);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    // Tabbing in selects the factor, so typing replaces it and Backspace empties the field.
    if text.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        h.event(egui::Event::Text(text.into()));
    }
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(6);
    assert!(h.query_by_role_and_label(Role::Button, "OK").is_none(), "one Enter after {text:?} closes the dialog and opens no message box");
    let saved = &h.state().ui.shell.custom_pars;
    assert_eq!(saved.len(), 1, "{text:?} saves one ratio");
    saved[0].ratio
}

#[test]
fn one_enter_saves_the_factor_rounded_and_in_range() {
    let _reset = ResetFormat;
    // A region that writes a decimal comma.
    crate::i18n::framework_i18n().set_format(Format::from_tag("de-DE"));
    let mut h = harness();
    assert_eq!(enter(&mut h, "1,23456"), 1.235);
    assert_eq!(enter(&mut h, "0"), 0.1);
    assert_eq!(enter(&mut h, "100"), 10.0);
    assert_eq!(enter(&mut h, "1.235"), 0.1, "a decimal with the other mark is no number");
    assert_eq!(enter(&mut h, ""), 0.1);
    assert_eq!(enter(&mut h, "a"), 1.0, "a letter is not typed");

    // The command rounds as the field does, and still refuses what the field brings into range.
    let app = h.state_mut();
    invoke(app, json!({"name": "A", "ratio": 1.23456})).unwrap();
    assert_eq!(app.ui.view.display_aspect(), 1.235);
    for bad in [json!({"name": "B", "ratio": 0.05}), json!({"name": "B", "ratio": 10.5}), json!({"name": "B"})] {
        assert!(invoke(app, bad.clone()).is_err(), "{bad}");
    }
}
