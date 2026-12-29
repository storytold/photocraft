//! #31690: a typed Density or Feather outside its range, or text that is no number, says so. A number past the range
//! shows one alert with the range and applies the closest value as one history step; text that is no number shows an
//! alert, keeps the old value and adds no step; an entry with the other decimal sign, or digits followed by text, is
//! refused the same way: the old value comes back and one alert is shown; a slider drag to its end shows none. The Feather range is worded as the
//! field counts ("0.0 px and 1000.0 px", #31689).
use super::*;
use egui::{Key, Modifiers, pos2, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

type H = Harness<'static, Box<PhotocraftApp>>;

fn frames(h: &mut H, n: usize) {
    for _ in 0..n {
        let ctx = h.ctx.clone();
        h.state_mut().framework_before_input(&ctx);
        h.step();
        h.state_mut().framework_before_input(&ctx);
        crate::shortcuts::handle(h.state_mut(), &ctx);
    }
}

/// The Properties panel of a layer with a layer mask at Density 50 % and Feather 20 px.
fn panel() -> H {
    panel_in(None)
}

/// [`panel`] in the number region `region` (a decimal comma for `de-DE`).
fn panel_in(region: Option<&str>) -> H {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session.execute("layer.layerMask.revealAll", json!({})).unwrap();
    session.execute("layer.layerMask.edit", json!({"density": 50.0, "feather": 20.0})).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.ui.mask_target = true;
    if let Some(region) = region {
        app.framework.use_number_region(region);
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(800.0, 1600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    frames(&mut h, 4);
    h
}

fn mask(h: &H) -> (f32, f32) {
    let s = h.state().session.active().unwrap();
    let m = s.doc.layer(s.active_layer.unwrap()).unwrap().mask.clone().unwrap();
    (m.density, m.feather)
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// Types `text` over the whole text of the `label` field and commits it with `commit`.
fn enter(h: &mut H, label: &str, text: &str, commit: Key) {
    h.query_all_by_role(egui::accesskit::Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
        .click();
    frames(h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    frames(h, 1);
    for c in text.chars() {
        h.event(egui::Event::Text(c.into()));
        frames(h, 1);
    }
    h.key_press(commit);
    frames(h, 4);
}

fn messages(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// The numbers in `message`, in order and without a zero decimal, whichever sign the region writes it with.
fn numbers(message: &str) -> Vec<String> {
    let words = message.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','));
    words.filter(|s| s.chars().any(|c| c.is_ascii_digit())).map(|n| n.replace(',', ".").trim_end_matches(".0").to_owned()).collect()
}

#[test]
fn a_typed_value_past_the_range_alerts_once_with_the_range_and_applies_the_closest_one() {
    for (label, text, density, feather, range) in [
        ("Density", "150", 1.0, 20.0, ["0", "100"]),
        ("Density", "-5", 0.0, 20.0, ["0", "100"]),
        ("Feather", "2000", 0.5, 1000.0, ["0", "1000"]),
        ("Feather", "-3", 0.5, 0.0, ["0", "1000"]),
    ] {
        for commit in [Key::Enter, Key::Tab] {
            let what = format!("{label} {text} {commit:?}");
            let mut h = panel();
            let before = history(&h);
            enter(&mut h, label, text, commit);
            let (d, f) = mask(&h);
            assert!((d - density).abs() < 1e-4 && (f - feather).abs() < 1e-3, "{what}: density {d}, feather {f}");
            assert_eq!(history(&h), before + 1, "{what}: one history step");
            let shown = messages(&h);
            assert_eq!(shown.len(), 1, "{what}: one alert, {shown:?}");
            assert_eq!(numbers(&shown[0]), range, "{what}: the field's range, {shown:?}");
        }
    }
}

#[test]
fn text_that_is_no_number_alerts_keeps_the_value_and_adds_no_step() {
    for label in ["Density", "Feather"] {
        let mut h = panel();
        let before = history(&h);
        enter(&mut h, label, "abc", Key::Enter);
        assert_eq!(mask(&h), (0.5, 20.0), "{label}: value kept");
        assert_eq!(history(&h), before, "{label}: no history step");
        let shown = messages(&h);
        assert_eq!(shown.len(), 1, "{label}: one alert, {shown:?}");
        assert!(shown[0].starts_with("Invalid numeric entry.") && shown[0].ends_with("Restored last valid value."), "{label}: {shown:?}");
    }
}

#[test]
fn dragging_a_slider_to_its_end_shows_no_alert() {
    for (label, density, feather) in [("Density", 1.0, 20.0), ("Feather", 0.5, 1000.0)] {
        let mut h = panel();
        let r = h
            .query_all_by_role(egui::accesskit::Role::Slider)
            .find(|n| n.accesskit_node().label().as_deref() == Some(label))
            .unwrap_or_else(|| panic!("no {label} slider"))
            .rect();
        let start = pos2(r.left() + 7.0 + (r.width() - 14.0) * 0.5, r.center().y);
        h.hover_at(start);
        frames(&mut h, 1);
        h.event(egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        frames(&mut h, 1);
        let end = pos2(r.right() + 40.0, r.center().y);
        h.hover_at(end);
        frames(&mut h, 1);
        h.event(egui::Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        frames(&mut h, 3);
        let (d, f) = mask(&h);
        assert!((d - density).abs() < 1e-3 && (f - feather).abs() < 1.0, "{label}: density {d}, feather {f}");
        assert!(messages(&h).is_empty(), "{label}: no alert, {:?}", messages(&h));
    }
}

#[test]
fn the_command_still_refuses_a_value_out_of_range() {
    let mut h = panel();
    assert!(h.state_mut().run("layer.layerMask.edit", json!({"density": 150.0})).is_err());
    assert!(h.state_mut().run("layer.layerMask.edit", json!({"feather": 2000.0})).is_err());
    assert_eq!(mask(&h), (0.5, 20.0));
}

/// The partly typed number in front of the other decimal sign is not kept: the field cancels the whole entry, so the old
/// value comes back (Enter and Tab alike) and one alert gives the range.
#[test]
fn an_entry_with_the_other_decimal_sign_alerts_once_with_the_range_and_keeps_the_number_in_front() {
    for (region, label, text, range) in [
        (Some("de-DE"), "Feather", "12.5", ["0", "1000"]),
        (None, "Feather", "12,5", ["0", "1000"]),
        (Some("de-DE"), "Density", "12.5", ["0", "100"]),
        (None, "Density", "12,5", ["0", "100"]),
    ] {
        for commit in [Key::Enter, Key::Tab] {
            let what = format!("{label} {text} in {region:?} {commit:?}");
            let mut h = panel_in(region);
            enter(&mut h, label, text, commit);
            assert_eq!(mask(&h), (0.5, 20.0), "{what}: the cancelled entry writes the old value back");
            let shown = messages(&h);
            assert_eq!(shown.len(), 1, "{what}: one alert, {shown:?}");
            assert!(shown[0].starts_with("Invalid numeric entry.") && shown[0].ends_with("Restored last valid value."), "{what}: {shown:?}");
            assert_eq!(numbers(&shown[0]), range, "{what}: the field's range, {shown:?}");
        }
    }
}

#[test]
fn digits_followed_by_text_restore_the_old_value_and_alert_once_with_the_range() {
    for (region, label, text, range) in [(None, "Feather", "12abc", ["0", "1000"]), (None, "Density", "12abc", ["0", "100"])] {
        for commit in [Key::Enter, Key::Tab] {
            let what = format!("{label} {text} in {region:?} {commit:?}");
            let mut h = panel_in(region);
            enter(&mut h, label, text, commit);
            assert_eq!(mask(&h), (0.5, 20.0), "{what}: the cancelled entry writes the old value back");
            let shown = messages(&h);
            assert_eq!(shown.len(), 1, "{what}: one alert, {shown:?}");
            assert!(shown[0].starts_with("Invalid numeric entry.") && shown[0].ends_with("Restored last valid value."), "{what}: {shown:?}");
            assert_eq!(numbers(&shown[0]), range, "{what}: the field's range, {shown:?}");
        }
    }
}
