//! #17484: the Opacity row that Edit › Fill and Edit › Stroke share drops every typed character that is neither a digit
//! nor the region's decimal symbol, so the other separator is ignored ("12.3" on a comma region reads 123), and a second
//! decimal symbol ends the number, dropping the fraction read so far ("1,5,3" is 1, with the integer alert). Letters
//! alone bring the previous value back without an alert. The dialog cases run in a point and in a comma region of their
//! own, so they pass on any machine region; the reading itself is checked with both symbols set here.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::blend_options::opacity_typed;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A white document with a selection and the dialog `open` opens, hosted with its alerts, in the number region `locale`.
fn dialog(open: fn(&mut PhotocraftApp), locale: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_number_region_in_raw_ui(locale);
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
fn symbols(h: &H) -> (char, char) {
    let format = h.state().framework.host().i18n_shared().expect("the app's number format").format();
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
    let title = &format!("{title} ({locale})");
    let mut h = dialog(open, locale);
    let (d, o) = symbols(&h);
    assert_eq!(d, if locale == "de-DE" { ',' } else { '.' }, "{title}");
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

/// Both dialogs in both regions, each with the other symbol as the thousands mark. The region is each app's own, not the
/// shared catalog's, which the other tests of this binary read at the same time.
#[test]
fn fill_and_stroke_opacity_ignore_the_other_separator_in_both_regions() {
    for locale in ["en-US", "de-DE"] {
        check(fill, super::COMMAND, "Fill", locale);
        check(stroke, crate::dialogs::stroke_ui::COMMAND, "Stroke", locale);
    }
}

/// A normal full app frame with a host for `locale`: the app's own number format reaches both dialogs through the
/// shared Blending rows.
///
/// Scope of the number-region route: there is no in-app preference for it. The region enters only at startup, from
/// the operating system's regional format, through the shared framework i18n (`Region::system()`); changing the
/// interface-language preference changes the words, not the separators. A test process cannot change its OS
/// region (read once, then cached), so `use_number_region` substitutes exactly that startup value, through the
/// same `I18n::set_region` the startup catalogues are built with. Everything after it — `frame_input` carrying
/// the host, the real `menus::invoke` command opening the dialog, and the typed reading — is the production
/// path. The startup segment itself (OS region → framework i18n) is covered by launching the built app under a
/// comma-region system locale and under a point-region one, not by a unit test.
fn app_frame(command: &str, locale: &str) -> H {
    let command = command.to_owned();
    let locale = locale.to_owned();
    let mut h = Harness::builder().with_size(vec2(1200.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.framework.use_number_region(&locale);
        app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
        app.run("select.rect", json!({"x": 5, "y": 5, "width": 10, "height": 10})).unwrap();
        app
    });
    h.run_steps(3);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, &command, json!({})).unwrap();
    h.run_steps(4);
    h
}

/// The Opacity field inside the dialog titled `title`; the app frame also shows the options bar's fields.
fn dialog_opacity<'a>(h: &'a H, title: &'a str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::Dialog, title)
        .query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity"))
        .unwrap_or_else(|| panic!("the {title} dialog's Opacity field"))
}

/// Types `text` over the dialog `title`'s Opacity field and leaves it with Tab, as `type_over` does in a
/// dialog-only harness.
fn type_over_dialog(h: &mut H, title: &str, text: &str) {
    let at = dialog_opacity(h, title).rect().center();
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

#[test]
fn the_app_frame_number_region_reaches_fill_and_stroke() {
    use craft::ui::runtime::env::Env;

    // A comma region and a point region: whichever the machine itself writes, the other host differs from the shared
    // system format, so the dialogs' reading proves the app's host format reaches them.
    for (locale, decimal, other) in [("de-DE", ',', '.'), ("en-US", '.', ',')] {
        for (command, title) in [(super::COMMAND, "Fill"), (crate::dialogs::stroke_ui::COMMAND, "Stroke")] {
            let what = format!("{title} ({locale})");
            let mut h = app_frame(command, locale);
            assert_eq!(Env::of_root(&h.ctx).format().separators().0, decimal, "{what}: the app frame reads the host");
            // The other mark is dropped: "1.5" in the comma region and "1,5" in the point region are 15, with no alert.
            type_over_dialog(&mut h, title, &format!("1{other}5"));
            assert_eq!(dialog_opacity(&h, title).accesskit_node().numeric_value(), Some(15.0), "{what}: typed 1{other}5");
            assert_eq!(alert(&h), None, "{what}: 1{other}5 is 15 % with no alert");
            // The region's mark is the decimal: "1,5" is 1.5 %, rounded to 2 with the integer alert.
            type_over_dialog(&mut h, title, &format!("1{decimal}5"));
            assert_eq!(dialog_opacity(&h, title).accesskit_node().numeric_value(), Some(2.0), "{what}: typed 1{decimal}5");
            let message = alert(&h).unwrap_or_else(|| panic!("{what}: 1{decimal}5 raises the integer alert"));
            assert!(message.contains("integer between 1") && message.contains("100"), "{what}: {message}");
        }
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
