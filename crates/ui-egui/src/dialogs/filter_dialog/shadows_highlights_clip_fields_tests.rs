//! #26556: Shadows/Highlights' Black Clip and White Clip open at the command's 0.01 %, keep three decimals
//! (half up, no trailing zeros), show a `%` unit, step 0.001 on Up and Down and 0.01 with Shift, and Alt+Reset
//! puts them back to 0.01.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::SHADOWS_HIGHLIGHTS;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const CLIPS: [(&str, &str); 2] = [("Black clip", "blackClip"), ("White clip", "whiteClip")];

/// A document with a few grey levels, so the clips have values to pick.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    for (x, color) in [(0, "#101010"), (8, "#404040"), (16, "#909090"), (24, "#e0e0e0")] {
        app.run("select.rect", json!({"x": x, "y": 0, "width": 8, "height": 32})).unwrap();
        app.run("edit.fill", json!({"color": color})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app
}

fn open_in(app: Box<PhotocraftApp>, command: &str) -> (H, DialogId) {
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let id = super::open(h.state_mut(), command).unwrap();
    h.run_steps(4);
    (h, id)
}

/// Opens Shadows/Highlights in its expanded form, the one that shows the clip rows (#26567).
fn open() -> (H, DialogId) {
    let (mut h, id) = open_in(app(), SHADOWS_HIGHLIGHTS);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, crate::dialogs::shadows_highlights_dialog::SHOW_MORE, json!(true)).unwrap();
    h.run_steps(4);
    (h, id)
}

fn val(h: &H, id: DialogId, key: &str) -> f64 {
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    serde_json::to_value(&fields).unwrap().get(key).and_then(Value::as_f64).unwrap_or_else(|| panic!("{key} is a number"))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// The text the field named `label` shows.
fn shown(h: &H, label: &str) -> String {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

fn focus(h: &mut H, label: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
        .click();
    h.run_steps(2);
}

/// Types `input` over the field named `label` and leaves it with Tab.
fn type_field(h: &mut H, label: &str, input: &str) {
    focus(h, label);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(input.into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

fn pixels(doc: &photocraft_doc::Document) -> Vec<[u8; 3]> {
    photocraft_compose::flatten(doc).px.iter().map(|p| [0, 1, 2].map(|c| (p[c].clamp(0.0, 1.0) * 255.0).round() as u8)).collect()
}

#[test]
fn the_clips_open_at_the_command_default_and_ok_applies_what_the_bare_command_does() {
    let (mut h, id) = open();
    for (label, key) in CLIPS {
        assert!(close(val(&h, id, key), 0.01), "{key} opens at 0.01: {}", val(&h, id, key));
        let text = shown(&h, label);
        assert!(text.contains('%'), "{label} shows a percent unit: {text:?}");
        assert_eq!(text.trim_end_matches('%').trim(), "0.01", "{label} shows 0.01 without trailing zeros");
    }

    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let (command, applied) = h.state().session.journal.last().cloned().unwrap();
    assert_eq!(command, SHADOWS_HIGHLIGHTS);
    for (_, key) in CLIPS {
        assert!(applied[key].as_f64().is_some_and(|v| close(v, 0.01)), "OK applies {key} 0.01: {applied}");
    }
    let from_dialog = pixels(&h.state().session.active().unwrap().doc);

    let app = h.state_mut();
    app.run("edit.undo", json!({})).unwrap();
    app.run(SHADOWS_HIGHLIGHTS, json!({})).unwrap();
    assert_eq!(pixels(&app.session.active().unwrap().doc), from_dialog, "untouched OK matches the command with no params");
}

#[test]
fn typed_clips_keep_three_decimals_rounding_half_up() {
    let (mut h, id) = open();
    for (label, key) in CLIPS {
        for (typed, want, text) in [("1.2345", 1.235, "1.235"), ("0.005", 0.005, "0.005"), ("50", 50.0, "50")] {
            type_field(&mut h, label, typed);
            assert!(close(val(&h, id, key), want), "{label} {typed}: {}", val(&h, id, key));
            assert_eq!(shown(&h, label).trim_end_matches('%').trim(), text, "{label} {typed}");
        }
    }
}

#[test]
fn arrows_step_a_thousandth_and_shift_a_hundredth() {
    let (mut h, id) = open();
    for (label, key) in CLIPS {
        focus(&mut h, label);
        let start = val(&h, id, key);
        // Each press starts on a hundredth: an arrow moves an off-step value to the next multiple of its step.
        let presses = [
            (Modifiers::NONE, Key::ArrowUp, start + 0.001, "Up"),
            (Modifiers::NONE, Key::ArrowDown, start, "Down"),
            (Modifiers::SHIFT, Key::ArrowUp, start + 0.01, "Shift+Up"),
            (Modifiers::SHIFT, Key::ArrowDown, start, "Shift+Down"),
        ];
        for (modifiers, key_pressed, want, name) in presses {
            h.key_press_modifiers(modifiers, key_pressed);
            h.run_steps(2);
            assert!(close(val(&h, id, key), want), "{label} {name}: {}", val(&h, id, key));
        }
        h.key_press(Key::Tab);
        h.run_steps(2);
    }
}

#[test]
fn alt_reset_puts_both_clips_back_to_a_hundredth() {
    let (mut h, id) = open();
    type_field(&mut h, "Black clip", "3.5");
    type_field(&mut h, "White clip", "0.125");
    assert!(!close(val(&h, id, "blackClip"), 0.01) && !close(val(&h, id, "whiteClip"), 0.01));

    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(2);
    let reset = h.get_by_label("Reset").rect().center();
    h.event(Event::PointerMoved(reset));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: reset, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
    for (_, key) in CLIPS {
        assert!(close(val(&h, id, key), 0.01), "Alt+Reset sets {key} to 0.01: {}", val(&h, id, key));
    }
}

#[test]
fn gaussian_blur_radius_keeps_its_tenths() {
    let (mut h, id) = open_in(app(), "filter.blur.gaussianBlur");
    type_field(&mut h, "Radius", "2.34");
    assert!(close(val(&h, id, "radius"), 2.3), "Gaussian Blur keeps one decimal: {}", val(&h, id, "radius"));
}
