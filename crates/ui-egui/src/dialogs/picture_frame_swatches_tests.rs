//! #31601: Picture Frame's three colour swatches show the colours the command draws with.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog};
use photocraft_algo::render2::FrameSpec;
use serde_json::{Value, json};

use super::filter_dialog;
use crate::PhotocraftApp;

const COMMAND: &str = "filter.render.pictureFrame";
const KEYS: [&str; 3] = ["vineColor", "flowerColor", "leafColor"];
/// Measured in the reference application, as 0-255 channels.
const REFERENCE: [[u8; 3]; 3] = [[64, 84, 35], [0, 88, 220], [128, 215, 72]];

fn rgb(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| f32::from(v) / 255.0)
}

fn open_app() -> (Box<PhotocraftApp>, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 96, "height": 72})).expect("new document");
    let id = filter_dialog::open(&mut app, COMMAND).expect("Picture Frame opens");
    (app, id)
}

fn fields_of(app: &PhotocraftApp, id: DialogId) -> DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone()
}

fn spec_colours(spec: &FrameSpec) -> [[f32; 3]; 3] {
    [spec.vine_color, spec.flower_color, spec.leaf_color].map(|c| [c[0], c[1], c[2]])
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
}

fn pixels(s: &photocraft_engine::Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().expect("document").doc).px.clone()
}

fn render(params: Value) -> Vec<[f32; 4]> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 96, "height": 72})).expect("new document");
    s.execute(COMMAND, params).expect("Picture Frame runs");
    pixels(&s)
}

#[test]
fn swatches_open_on_the_reference_colours() {
    let (app, id) = open_app();
    let fields = fields_of(&app, id);
    for (key, want) in KEYS.iter().zip(REFERENCE) {
        let Some(FieldValue::Color(got)) = fields.get(key) else { panic!("{key} has no colour: {:?}", fields.get(key)) };
        assert!(close(*got, rgb(want)), "{key}: {got:?}");
    }
}

#[test]
fn ok_without_touching_a_swatch_sends_the_shown_colours() {
    let (app, id) = open_app();
    let params = filter_dialog::command_params(COMMAND, &fields_of(&app, id));
    for (key, want) in KEYS.iter().zip(REFERENCE) {
        let hex = params.get(key).and_then(Value::as_str).unwrap_or_else(|| panic!("{key} not sent: {params}"));
        let got = crate::color_picker_ui::parse_hex(hex).expect("hex");
        assert!(close(got, rgb(want)), "{key}: {hex}");
    }
}

/// The values in the parameter text and in `FrameSpec::default` cannot drift apart.
#[test]
fn dialog_defaults_equal_the_command_defaults() {
    let (app, id) = open_app();
    let fields = fields_of(&app, id);
    let spec = spec_colours(&FrameSpec::default());
    for (key, want) in KEYS.iter().zip(spec) {
        let Some(FieldValue::Color(got)) = fields.get(key) else { panic!("{key} has no colour") };
        assert!(close(*got, want), "{key}: dialog {got:?}, FrameSpec::default {want:?}");
    }
    assert_eq!(spec_colours(&FrameSpec::default()).map(|c| c.map(|v| (v * 255.0).round() as u8)), REFERENCE);
}

#[test]
fn the_command_without_colours_draws_what_the_swatches_show() {
    let none = render(json!({"frame": 1}));
    let shown = render(json!({"frame": 1, "vineColor": "#405423", "flowerColor": "#0058dc", "leafColor": "#80d748"}));
    assert_eq!(none, shown);
}

#[test]
fn a_colour_given_in_the_command_is_used() {
    let default = render(json!({"frame": 1}));
    let red = render(json!({"frame": 1, "vineColor": "#ff0000", "flowerColor": "#ff0000", "leafColor": "#ff0000"}));
    assert_ne!(default, red);
    let green = render(json!({"frame": 1, "vineColor": "#00ff00", "flowerColor": "#ff0000", "leafColor": "#ff0000"}));
    assert_ne!(red, green, "the vine colour reaches the drawing");
}
