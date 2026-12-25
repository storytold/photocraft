//! #14148: Functions › Bleed... opens the Bleed dialog over the Print dialog, and its OK sets the print's bleed.
use craft::ui::dialog::{DialogId, StackDialog as _};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT, Queryable};
use serde_json::{Value, json};

use super::super::custom_paper_tests::{app_with_document_in_en_us, click, fields, harness, set_fields};
use super::BleedDialog;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Print dialog over a document of `width` x `height` pixels, run in a harness.
fn print_dialog_of(width: u32, height: u32) -> (H, DialogId) {
    print_dialog_with(json!({"width": width, "height": height, "name": "Bleed"}), json!({}))
}

/// The Print dialog over the new document `document`, with `settings` set as its fields.
fn print_dialog_with(document: Value, settings: Value) -> (H, DialogId) {
    let (mut app, id) = app_with_document_in_en_us(document, None);
    set_fields(&mut app, id, settings);
    (harness(app), id)
}

/// The Print dialog over a document that prints wider than any bleed takes on each side.
fn print_dialog() -> (H, DialogId) {
    print_dialog_of(3000, 2000)
}

/// The open Bleed dialog's values, `None` while it is closed.
fn bleed_values(h: &H) -> Option<Value> {
    h.state().framework.dialogs.get::<BleedDialog>().and_then(|dialog| dialog.json_fields())
}

/// Types `value` into the Bleed dialog's Width field (the Print dialog has a Width of its own, under the Bleed dialog).
fn enter_width(h: &mut H, value: &str) {
    let field = h.query_all_by_label("Width").rfind(|node| node.accesskit_node().role() == Role::SpinButton).expect("the Width field");
    let pos = field.rect().center();
    h.event(Event::PointerMoved(pos));
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(value.into()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(3);
}

/// Presses the Bleed dialog's OK, after closing the range alert a clamped width opened over it.
fn press_ok(h: &mut H) {
    while h.query_all_by_label("OK").count() > 1 {
        h.query_all_by_label("OK").last().expect("the alert's OK").click();
        h.run_steps(3);
    }
    click(h, "OK");
}

/// Presses Bleed... and returns the dialog's values.
fn open_bleed(h: &mut H) -> Value {
    h.get_by_role_and_label(Role::Button, "Bleed...").click();
    h.run_steps(3);
    bleed_values(h).expect("Bleed... opens the Bleed dialog")
}

/// Opens the Bleed dialog, picks `unit`, types `width` and presses OK; returns the print's bleed.
fn bleed_after_ok(unit: &str, width: &str) -> f64 {
    bleed_after_ok_on(unit, width, 3000, 2000)
}

/// [`bleed_after_ok`] over a document of `pixels` x `pixels_high`.
fn bleed_after_ok_on(unit: &str, width: &str, pixels: u32, pixels_high: u32) -> f64 {
    let (mut h, id) = print_dialog_of(pixels, pixels_high);
    bleed_after_ok_in(&mut h, id, unit, width)
}

/// Opens the Bleed dialog over the Print dialog `id` in `h`, picks `unit`, types `width` and presses OK; returns the
/// print's bleed.
fn bleed_after_ok_in(h: &mut H, id: DialogId, unit: &str, width: &str) -> f64 {
    open_bleed(h);
    let ctx = h.ctx.clone();
    let dialog = h.state_mut().framework.dialogs.get_mut::<BleedDialog>().expect("the Bleed dialog");
    dialog.set_json_field(&ctx, "width.unit", json!(unit)).expect("the unit is one of the menu's");
    h.run_steps(3);
    enter_width(h, width);
    press_ok(h);
    assert!(bleed_values(h).is_none(), "OK closes the Bleed dialog");
    fields(h, id)["bleed"].as_f64().expect("bleed is a number")
}

#[test]
fn bleed_opens_the_bleed_dialog_on_zero_millimetres() {
    let (mut h, _) = print_dialog();
    let values = open_bleed(&mut h);
    assert_eq!(values["width"].as_f64(), Some(0.0), "{values}");
    assert_eq!(values["width.unit"], json!("mm"), "{values}");
}

#[test]
fn ok_sets_the_bleed_in_inches_in_each_unit() {
    for (unit, width) in [("in", "0.25"), ("mm", "6.35"), ("pt", "18")] {
        let bleed = bleed_after_ok(unit, width);
        assert!((bleed - 0.25).abs() < 1e-6, "{width} {unit} is a quarter inch, not {bleed}");
    }
}

#[test]
fn a_width_past_the_range_takes_the_widest_bleed() {
    let widest = bleed_after_ok("mm", "100");
    let below = bleed_after_ok("mm", "50");
    assert!(widest > below, "100 mm is clamped to the widest bleed, not dropped: {widest} vs {below}");
    assert!((widest * 25.4 - 76.2).abs() < 1e-6, "the widest bleed is 76.20 mm, not {} mm", widest * 25.4);
    assert!(bleed_after_ok("mm", "-5") == 0.0, "a negative width is clamped to no bleed");
}

#[test]
fn a_width_past_the_range_names_the_range() {
    let (mut h, _) = print_dialog();
    open_bleed(&mut h);
    enter_width(&mut h, "100");
    let names = |node: &egui_kittest::kittest::AccessKitNode<'_>| {
        [node.label(), node.value()].into_iter().flatten().any(|text| text.contains("76.2") && text.contains("Closest value inserted"))
    };
    assert!(h.query_all(By::new().predicate(names)).next().is_some(), "a clamped width opens the range alert with the millimetre range");
}

/// Opens the Bleed dialog over a small image, picks `unit`, types `width` (which leaves no image inside the trim) and
/// presses OK. Returns the refusal alert's text and checks the print kept its bleed.
fn refusal_in(unit: &str, width: &str) -> String {
    let (mut h, id) = print_dialog_of(300, 200);
    refusal_alert(&mut h, id, unit, width)
}

/// [`refusal_in`] over the Print dialog `id` in `h`.
fn refusal_alert(h: &mut H, id: DialogId, unit: &str, width: &str) -> String {
    let before = fields(h, id)["bleed"].clone();
    open_bleed(h);
    let ctx = h.ctx.clone();
    let dialog = h.state_mut().framework.dialogs.get_mut::<BleedDialog>().expect("the Bleed dialog");
    dialog.set_json_field(&ctx, "width.unit", json!(unit)).expect("the unit is one of the menu's");
    h.run_steps(3);
    enter_width(h, width);
    press_ok(h);
    let reason = |node: &egui_kittest::kittest::AccessKitNode<'_>| node.label().is_some_and(|text| text.contains("leaves no image inside the trim"));
    let text = h.query_all(By::new().predicate(reason)).next().expect("the refusal shows").accesskit_node().label().expect("a label").to_string();
    assert_eq!(fields(h, id)["bleed"], before, "the refused bleed is not kept");
    text
}

/// The number the alert gives as its limit: the text after "width of ", before the unit.
fn stated_limit(alert: &str) -> f64 {
    let after = alert.split("width of ").nth(1).unwrap_or_else(|| panic!("{alert}"));
    after.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("{alert}"))
}

/// The refusal speaks in the Bleed dialog's unit, without the engine's command id or its inches, and the limit it
/// gives is a width that dialog takes.
#[test]
fn a_bleed_the_engine_refuses_names_its_limit_in_the_dialogs_unit_and_keeps_the_bleed() {
    for (unit, name, width) in [("mm", "mm", "76.2"), ("pt", "pt", "216"), ("in", "in", "3")] {
        let alert = refusal_in(unit, width);
        assert!(!alert.contains("file.print"), "{unit}: no command id: {alert}");
        assert!(!alert.contains("3.000"), "{unit}: not the engine's inches: {alert}");
        assert!(alert.contains(&format!(" {name} or less.")), "{unit}: the limit is in {name}: {alert}");
        let limit = stated_limit(&alert);
        let typed: f64 = width.parse().unwrap();
        assert!(limit > 0.0 && limit < typed, "{unit}: the limit {limit} is under the {typed} that was refused: {alert}");
        // Typing the limit is taken: the print's bleed becomes its width in inches.
        let taken = bleed_after_ok_on(unit, &limit.to_string(), 300, 200);
        let inches = limit
            / match unit {
                "mm" => 25.4,
                "pt" => 72.0,
                _ => 1.0,
            };
        assert!((taken - inches).abs() < 1e-6, "{unit}: the stated limit {limit} is taken as {inches} in, not {taken}");
    }
}

/// A 792 px square at 72 ppi printed at 10%: 1.1 in on a side, so the engine refuses a bleed of half of that or more.
fn small_print() -> (H, DialogId) {
    print_dialog_with(json!({"width": 792, "height": 792, "resolution": 72, "name": "Bleed"}), json!({"scale": 10.0}))
}

/// The limit a refusal gives is a width the Bleed dialog takes, and the next hundredth is refused: the shown limit is
/// the widest, so it is not rounded up to what the engine's own check refuses (2 x 0.55 in is the 1.1 in side itself).
#[test]
fn the_limit_a_refusal_gives_is_taken_when_typed_and_the_next_hundredth_is_not() {
    let (mut h, id) = small_print();
    let alert = refusal_alert(&mut h, id, "in", "1");
    let limit = stated_limit(&alert);
    let (mut h, id) = small_print();
    let taken = bleed_after_ok_in(&mut h, id, "in", &limit.to_string());
    assert!(taken > 0.0, "the stated limit {limit} in is taken, not {taken}: {alert}");
    let (mut h, id) = small_print();
    let beyond = bleed_after_ok_in(&mut h, id, "in", &format!("{:.2}", limit + 0.01));
    assert_eq!(beyond, 0.0, "{} in is refused: {alert}", limit + 0.01);
}

/// No width above zero fits a one-point image, so the alert does not offer a range that is empty (0.00 in or less
/// reads as a width to type) and says what is taken: no bleed, entered as 0.
#[test]
fn a_print_too_small_for_any_bleed_says_to_enter_zero() {
    let (mut h, id) = print_dialog_with(json!({"width": 1, "height": 1, "resolution": 72, "name": "Bleed"}), json!({}));
    let alert = refusal_alert(&mut h, id, "in", "3");
    assert!(alert.contains("Enter 0 in"), "{alert}");
    assert!(!alert.contains("0.00"), "{alert}");
    let (mut h, id) = print_dialog_with(json!({"width": 1, "height": 1, "resolution": 72, "name": "Bleed"}), json!({}));
    assert_eq!(bleed_after_ok_in(&mut h, id, "in", "0"), 0.0, "zero is taken");
}

#[test]
fn cancel_keeps_the_bleed() {
    let (mut h, id) = print_dialog();
    let before = fields(&h, id)["bleed"].clone();
    open_bleed(&mut h);
    enter_width(&mut h, "10");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(bleed_values(&h).is_none(), "Escape closes the Bleed dialog");
    assert_eq!(fields(&h, id)["bleed"], before);
}

#[test]
fn bleed_reopens_on_the_bleed_it_set() {
    let (mut h, _) = print_dialog();
    open_bleed(&mut h);
    enter_width(&mut h, "12.7");
    press_ok(&mut h);
    let values = open_bleed(&mut h);
    assert!((values["width"].as_f64().unwrap_or_default() - 0.5).abs() < 1e-6, "{values}");
}
