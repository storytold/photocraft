//! #19862 (the PhotoCraft part): a letter typed into the Opacity field that Edit › Fill and Edit › Stroke share never
//! reaches it. The text and value stay as they were, nothing marks the field invalid and OK stays enabled. Digits still
//! type, and a typed `%` after the number leaves the same value (the field shows its `%` as a unit). The Layers panel
//! Opacity and Fill and Image Size are craft-libs fields and not part of this file.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with a selection and the dialog `open` opens, hosted with its alerts.
fn dialog(open: fn(&mut PhotocraftApp)) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("select.rect", json!({"x": 5, "y": 5, "width": 10, "height": 10})).unwrap();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    open(&mut app);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    h
}

fn fill(app: &mut PhotocraftApp) {
    super::fill_ui::open(app);
}

fn stroke(app: &mut PhotocraftApp) {
    super::stroke_ui::open(app);
}

fn opacity<'a>(h: &'a H) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity")).expect("the Opacity field")
}

/// The text the Opacity field shows.
fn text(h: &H) -> String {
    opacity(h).accesskit_node().value().unwrap_or_default().to_string()
}

fn value(h: &H) -> Option<f64> {
    opacity(h).accesskit_node().numeric_value()
}

fn ok_enabled(h: &H) -> bool {
    !h.get_by_role_and_label(Role::Button, "OK").accesskit_node().is_disabled()
}

/// Clicks into Opacity and puts the caret at the end of its text.
fn click_to_end(h: &mut H) {
    let at = opacity(h).rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        h.run_steps(1);
    }
    h.key_press(egui::Key::End);
    h.run_steps(1);
}

/// Types `typed` one character at a time where the caret or selection is.
fn type_text(h: &mut H, typed: &str) {
    for c in typed.chars() {
        h.event(egui::Event::Text(c.to_string()));
        h.run_steps(1);
    }
    h.run_steps(2);
}

/// Clicks into Opacity, selects its text and types `typed`, staying in the field.
fn select_and_type(h: &mut H, typed: &str) {
    click_to_end(h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    type_text(h, typed);
}

fn leave(h: &mut H) {
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

fn check(open: fn(&mut PhotocraftApp), title: &str) {
    let mut h = dialog(open);
    let before = text(&h);
    assert!(before.contains("100"), "{title}: opens at 100: {before:?}");

    // A letter at the caret: the text stays as it was and OK stays enabled (main showed `100q %` and greyed OK).
    click_to_end(&mut h);
    type_text(&mut h, "q");
    assert_eq!(text(&h), before, "{title}: q never reaches the field");
    assert!(ok_enabled(&h), "{title}: OK stays enabled");
    leave(&mut h);
    assert_eq!(value(&h), Some(100.0), "{title}: the value is unchanged");

    // A letter over the selected value: no letter in the text, OK stays enabled, the value is unchanged (main showed
    // `q %` and greyed OK).
    select_and_type(&mut h, "q");
    assert!(!text(&h).contains('q'), "{title}: no q in {:?}", text(&h));
    assert!(ok_enabled(&h), "{title}: OK stays enabled over a selection");
    leave(&mut h);
    assert_eq!(value(&h), Some(100.0), "{title}: the value is unchanged after a letter over the selection");

    // Digits still type; letters between them are dropped.
    select_and_type(&mut h, "4q2");
    leave(&mut h);
    assert_eq!(value(&h), Some(42.0), "{title}: 4q2 reads as 42");
    assert!(ok_enabled(&h), "{title}: OK enabled at 42");

    // A typed % after the number gives the value it gave before (the field shows its % as a unit).
    select_and_type(&mut h, "50%");
    leave(&mut h);
    assert_eq!(value(&h), Some(50.0), "{title}: 50% reads as 50");
}

#[test]
fn fill_opacity_drops_a_typed_letter() {
    check(fill, "Fill");
}

#[test]
fn stroke_opacity_drops_a_typed_letter() {
    check(stroke, "Stroke");
}
