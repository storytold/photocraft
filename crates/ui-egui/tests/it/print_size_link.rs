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

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), photocraft_ui_egui::Services::default());
    // Print lists this printer and does not ask the spooler.
    *app.session.printer_source_mut() =
        Some(std::sync::Arc::new(|| vec![craft::print::Printer { name: "Test printer".into(), default: true, two_sided: None, description: String::new() }]));
    app.run("file.new", json!({"width": 600, "height": 400, "resolution": 300})).unwrap();
    photocraft_engine::print_cmds::with_spooler(|| photocraft_ui_egui::file_ui::open_print(&mut app));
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
    let text = text.replace('.', &photocraft_ui_egui::i18n::decimal_separator().unwrap_or('.').to_string());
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
