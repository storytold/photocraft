//! #17484: the Opacity row that Edit › Fill and Edit › Stroke share drops every typed character that is neither a digit
//! nor the region's decimal symbol, so the other separator is ignored ("12.3" on a comma region reads 123), and a second
//! decimal symbol ends the number, dropping the fraction read so far ("1,5,3" is 1, with the integer alert). Letters
//! alone bring the previous value back without an alert. The dialog cases type the decimal symbol the app reads and
//! the other one, so they pass on any machine region; the reading itself is checked with both symbols set here.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::blend_options::opacity_typed;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A white document with a selection and the dialog `open` opens, hosted with its alerts.
fn dialog(open: fn(&mut PhotocraftApp)) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("select.rect", json!({"x": 5, "y": 5, "width": 10, "height": 10})).unwrap();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    // A frame first, so the root env the dialog's rows read the number format from is the running one, not the
    // fallback an app that has not drawn yet has.
    h.run_steps(2);
    open(h.state_mut());
    h.run_steps(4);
    h
}

fn fill(app: &mut PhotocraftApp) {
    super::open(app);
}

fn stroke(app: &mut PhotocraftApp) {
    crate::dialogs::stroke_ui::open(app);
}

/// The decimal symbol the app's number fields read, and the other of `,` and `.`.
fn symbols() -> (char, char) {
    let format = crate::i18n::framework_i18n().format();
    let decimal = format.number_ungrouped(0.5, 1).chars().find(|c| !c.is_ascii_digit()).unwrap_or('.');
    (decimal, if decimal == ',' { '.' } else { ',' })
}

fn opacity<'a>(h: &'a H) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity")).expect("the Opacity field")
}

fn value(h: &H) -> Option<f64> {
    opacity(h).accesskit_node().numeric_value()
}

/// Types `text` over Opacity and leaves the field with Tab.
fn type_over(h: &mut H, text: &str) {
    let at = opacity(h).rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        h.run_steps(1);
    }
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

/// The message of the open alert, if any.
fn alert(h: &H) -> Option<String> {
    let dialogs = h.state().framework.dialogs.open_dialogs();
    dialogs.iter().find(|d| d.key.as_deref() == Some("alert")).and_then(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string))
}

/// Answers the open alert, leaving the dialog `command` open.
fn dismiss(h: &mut H, command: &str) {
    let dialogs = h.state().framework.dialogs.open_dialogs();
    for id in dialogs.iter().filter(|d| d.key.as_deref() != Some(command)).map(|d| d.id) {
        h.state_mut().framework.dialogs.close_by_id(id);
    }
    h.run_steps(3);
}

fn check(open: fn(&mut PhotocraftApp), command: &str, title: &str, locale: &str) {
    let (d, o) = symbols();
    let title = &format!("{title} ({locale})");
    let mut h = dialog(open);
    // (typed, kept, alerts)
    let rows = [
        (format!("12{o}3"), 100.0, true),
        (format!("1{o}5"), 15.0, false),
        (format!("1{o}000"), 100.0, true),
        (format!("50{o}0"), 100.0, true),
        (format!("1{d}5{d}3"), 1.0, true),
        (format!("50{d}5{d}3"), 50.0, true),
        (format!("12{d}"), 12.0, false),
    ];
    for (typed, kept, alerts) in rows {
        type_over(&mut h, &typed);
        assert_eq!(value(&h), Some(kept), "{title}: typed {typed}");
        match alert(&h) {
            Some(message) => {
                assert!(alerts, "{title}: {typed} raised {message}");
                assert!(message.contains("integer between 1") && message.contains("100"), "{title}: {message}");
                dismiss(&mut h, command);
            }
            None => assert!(!alerts, "{title}: {typed} raises the integer alert"),
        }
    }
    type_over(&mut h, "40");
    type_over(&mut h, "abc");
    assert_eq!((value(&h), alert(&h)), (Some(40.0), None), "{title}: letters alone bring the value back");
}

/// Puts the app's number format back to the one tests start from when a test ends, also by panic.
struct ResetFormat;

impl Drop for ResetFormat {
    fn drop(&mut self) {
        crate::i18n::use_system_region_with_latin_digits(crate::i18n::framework_i18n());
    }
}

/// One test for both dialogs and both regions: the number format is the app's shared one, set before each dialog opens
/// (its codec takes the decimal symbol then) with the other symbol as the thousands mark.
#[test]
fn fill_and_stroke_opacity_ignore_the_other_separator_in_both_regions() {
    let _shared = crate::i18n::lock_shared_number_format();
    let _reset = ResetFormat;
    for locale in ["en-US", "de-DE"] {
        crate::i18n::framework_i18n().set_format(craft::i18n::Format::from_tag(locale));
        assert_eq!(symbols().0, if locale == "de-DE" { ',' } else { '.' }, "{locale}");
        check(fill, super::COMMAND, "Fill", locale);
        check(stroke, crate::dialogs::stroke_ui::COMMAND, "Stroke", locale);
    }
}

#[test]
fn the_reading_on_a_comma_and_a_point_region() {
    for (typed, read) in [("12.3", 123.0), ("1.5", 15.0), ("1.000", 1000.0), ("12,", 12.0), ("50,5", 50.5), ("-5", 5.0)] {
        assert_eq!(opacity_typed(typed, ','), Some(read), "comma region: {typed}");
    }
    for (typed, read) in [("12,3", 123.0), ("50,0", 500.0), ("1,000", 1000.0), ("12.", 12.0)] {
        assert_eq!(opacity_typed(typed, '.'), Some(read), "point region: {typed}");
    }
    // A second decimal symbol ends the number: a fraction that rounds back to the whole part, so the row's integer rule
    // keeps it with its alert.
    for (typed, whole) in [("1,5,3", 1.0), ("50,5,3", 50.0)] {
        let read = opacity_typed(typed, ',').unwrap();
        assert!(read.fract() > 0.0 && (read + 0.5).floor() == whole, "{typed}: {read}");
    }
    assert_eq!(opacity_typed("abc", ','), None);
}

#[test]
fn a_whole_part_too_large_for_a_number_is_not_read_whichever_way_it_ends() {
    // More digits than an f64 holds parse to infinity; the row must get the previous value back, as without a second symbol.
    let huge = "9".repeat(400);
    let plain = opacity_typed(&huge, ',');
    let cut_short = opacity_typed(&format!("{huge},5,3"), ',');
    assert!(plain.is_none_or(f64::is_finite), "{plain:?}");
    assert_eq!(cut_short.is_some(), plain.is_some(), "a second decimal symbol changes whether the value is read: {cut_short:?}");
    assert!(cut_short.is_none_or(f64::is_finite), "{cut_short:?}");
}
