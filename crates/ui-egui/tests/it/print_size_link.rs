//! #22768: File › Print's Width and Height show the printed size and stay linked with Scale: typing one sets Scale, and
//! the other side follows. Values are typed into the fields as a user types them.

use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::print_cmds::PrintExt;
use photocraft_ui_egui::PhotocraftApp;
use photocraft_ui_egui::control::{ControlRequest, Reply};
use serde_json::{Map, Value, json};

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 600 × 400 px document at 300 dpi with File › Print open, before the dialog's first pass.
fn app_with_print() -> Box<PhotocraftApp> {
    app_with_print_after(None)
}

/// As `app_with_print`, with `last` remembered for this document before Print opens.
fn app_with_print_after(last: Option<Value>) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), photocraft_ui_egui::Services::default());
    // Print lists this printer and does not ask the spooler.
    *app.session.printer_source_mut() =
        Some(std::sync::Arc::new(|| vec![craft::print::Printer { name: "Test printer".into(), default: true, two_sided: None, description: String::new() }]));
    app.run("file.new", json!({"width": 600, "height": 400, "resolution": 300})).unwrap();
    if let Some(last) = last {
        photocraft_engine::print_cmds::remember_print(&mut app.session, &last).unwrap();
    }
    photocraft_engine::print_cmds::with_spooler(|| photocraft_ui_egui::file_ui::open_print(&mut app));
    app
}

fn harness() -> H {
    harness_of(app_with_print())
}

fn harness_of(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 1000.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| photocraft_ui_egui::dialogs::run(app, ui), app);
    h.run_steps(4);
    h
}

/// The Print dialog's fields as `ui.inspect` lists them.
fn fields(h: &mut H) -> Map<String, Value> {
    let (request, _) = ControlRequest::new("ui.inspect", json!({}));
    let ctx = h.ctx.clone();
    let Reply::Done(reply) = photocraft_ui_egui::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.inspect did not answer") };
    let dialogs = reply["result"]["dialogs"].as_array().cloned().unwrap_or_default();
    dialogs.iter().find_map(|d| d["fields"].get("printWidth").and(d["fields"].as_object().cloned())).expect("the Print dialog lists its size")
}

fn number(fields: &Map<String, Value>, key: &str) -> f64 {
    fields.get(key).and_then(Value::as_f64).unwrap_or_else(|| panic!("{key} is a number"))
}

/// Types `text` into the field `label` and leaves it with Tab, with the decimal mark the system writes.
fn type_into(h: &mut H, label: &str, text: &str) {
    let text = text.replace('.', &craft::i18n::Region::system().decimal.filter(|c| matches!(c, '.' | ',')).unwrap_or('.').to_string());
    let pos = h.get_by_role_and_label(egui::accesskit::Role::SpinButton, label).rect().center();
    h.event(Event::PointerMoved(pos));
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

#[test]
fn width_and_height_follow_scale_and_a_typed_width_sets_scale() {
    let mut h = harness();
    let start = fields(&mut h);
    let (width, height) = (number(&start, "printWidth"), number(&start, "printHeight"));
    assert!(width > height && height > 0.0, "a wide document prints wider than tall: {width} x {height}");

    type_into(&mut h, "Scale (%)", "200");
    let scaled = fields(&mut h);
    assert!((number(&scaled, "printWidth") / width - 2.0).abs() < 1e-6, "Width doubles with Scale: {scaled:?}");
    assert!((number(&scaled, "printHeight") / height - 2.0).abs() < 1e-6, "Height doubles with Scale: {scaled:?}");

    // Units are Centimeters: half the start width.
    type_into(&mut h, "Width", &format!("{:.4}", width * 2.54 / 2.0));
    let typed = fields(&mut h);
    assert!((number(&typed, "scale") - 50.0).abs() < 0.01, "half the width is half the scale: {typed:?}");
    assert!((number(&typed, "printHeight") / height - 0.5).abs() < 1e-3, "Height follows Width: {typed:?}");
}

/// Sets the Print dialog's field `key` through the control API, as a script does.
fn set_field_of(app: &mut PhotocraftApp, key: &str, value: Value) {
    let (request, _) = ControlRequest::new("ui.inspect", json!({}));
    let ctx = app.ctx().clone();
    let Reply::Done(reply) = photocraft_ui_egui::control::handle(app, &ctx, &request) else { panic!("ui.inspect did not answer") };
    let dialogs = reply["result"]["dialogs"].as_array().cloned().unwrap_or_default();
    let id = dialogs.iter().find(|d| d["fields"].get("printWidth").is_some()).map(|d| d["id"].clone()).expect("the Print dialog is listed");
    let (request, _) = ControlRequest::new("ui.dialog.set", json!({"dialog": id, "field": key, "value": value}));
    let Reply::Done(reply) = photocraft_ui_egui::control::handle(app, &ctx, &request) else { panic!("ui.dialog.set did not answer") };
    assert!(reply.get("error").is_none() && reply["ok"] != json!(false), "the dialog takes `{key}`: {reply}");
}

/// Corner crop marks with a 0.1 in bleed: the printed image needs a side wider than 0.2 in. The dialog has no Bleed
/// row, so both come from this document's remembered Print settings.
fn with_bleed() -> H {
    harness_of(app_with_print_after(Some(json!({"cornerCropMarks": true, "bleed": 0.1}))))
}

/// A typed size the marks leave no room in does not print, so it is refused: Scale stays and both rows go back to the
/// size that prints, rather than the rows showing a size `file.print` ignores.
#[test]
fn a_size_the_bleed_does_not_fit_is_refused() {
    let mut h = with_bleed();
    let start = fields(&mut h);

    type_into(&mut h, "Height", "0.1");
    let refused = fields(&mut h);
    assert!((number(&refused, "scale") - number(&start, "scale")).abs() < 1e-9, "Scale stays: {refused:?}");
    assert!((number(&refused, "printHeight") - number(&start, "printHeight")).abs() < 1e-6, "Height shows the printed size again: {refused:?}");
    assert!((number(&refused, "printWidth") - number(&start, "printWidth")).abs() < 1e-6, "Width is unchanged: {refused:?}");
}

/// A Scale the bleed leaves no room at is mended by typing a size that fits: the size sets Scale even though the
/// layout before it failed.
#[test]
fn a_size_that_fits_mends_a_scale_the_bleed_does_not_fit() {
    let mut h = with_bleed();
    let natural = number(&fields(&mut h), "printHeight") / (number(&fields(&mut h), "scale") / 100.0);
    type_into(&mut h, "Scale (%)", "5");
    let small = fields(&mut h);
    assert!(number(&small, "printHeight") < 0.2, "at 5 % the bleed leaves no room: {small:?}");

    // Three quarters of the height at 100 %, in the dialog's Units (Centimeters).
    type_into(&mut h, "Height", &format!("{:.4}", natural * 0.75 * 2.54));
    let mended = fields(&mut h);
    assert!((number(&mended, "scale") - 75.0).abs() < 0.01, "the typed Height sets Scale: {mended:?}");
}

/// A script that sets a size before the dialog's first pass sets Scale too: the size the dialog opened with is the
/// baseline the edit is told apart from.
#[test]
fn a_size_set_before_the_first_pass_sets_scale() {
    let mut app = app_with_print();
    // The printed height at 100 % is 400 px / 300 dpi; three quarters of it, in inches.
    set_field_of(&mut app, "printHeight", json!(1.0));
    let mut h = harness_of(app);
    let set = fields(&mut h);
    assert!((number(&set, "scale") - 75.0).abs() < 0.01, "the Height set before the first pass sets Scale: {set:?}");
    assert!((number(&set, "printHeight") - 1.0).abs() < 1e-6, "Height keeps the size set: {set:?}");
}
