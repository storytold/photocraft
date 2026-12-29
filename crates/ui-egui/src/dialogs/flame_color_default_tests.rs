//! #30283: Flame's custom colour starts from the reference's orange (RGB 255, 110, 28) instead of an
//! empty swatch. Ticked and untouched it draws in that orange, unticked the flames keep their
//! natural colours, and the command with `useCustomColor` and no `color` uses the same orange.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const CMD: &str = "filter.render.flame";
const ORANGE: &str = "#ff6e1c";

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app
}

fn passes(app: &mut PhotocraftApp, n: usize) {
    let ctx = app.ctx().clone();
    for _ in 0..n {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let id = crate::dialogs::filter_dialog::open(app, CMD).unwrap();
    passes(app, 2);
    id
}

fn fields_of(app: &PhotocraftApp, id: DialogId) -> DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone()
}

fn pixels(app: &PhotocraftApp) -> Vec<f32> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 64, 64))
}

/// The pixels of a Flame run with `params` on a fresh document.
fn drawn(params: Value) -> Vec<f32> {
    let mut app = new_app();
    app.run(CMD, params).unwrap();
    pixels(&app)
}

#[test]
fn the_swatch_starts_at_the_reference_orange() {
    let mut app = new_app();
    let id = open(&mut app);
    let fields = serde_json::to_value(fields_of(&app, id)).unwrap();
    let rgb: Vec<f64> = fields.get("color").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
    let bytes: Vec<u32> = rgb.iter().map(|c| (c * 255.0).round() as u32).collect();
    assert_eq!(bytes, vec![255, 110, 28], "the swatch value, got {rgb:?}");
}

#[test]
fn ticked_and_untouched_the_flames_use_the_orange() {
    let mut app = new_app();
    let id = open(&mut app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "useCustomColor", json!(true)).unwrap();
    passes(&mut app, 1);
    let before = app.session.active().unwrap().history.past_len();
    // The dialog's own values (it opens at its own quality), with the orange spelled out.
    let mut explicit = serde_json::to_value(fields_of(&app, id)).unwrap();
    let _ = crate::dialogs::confirm(&mut app, &ctx, id);
    passes(&mut app, 3);
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1, "OK applied");
    explicit["useCustomColor"] = json!(true);
    explicit["color"] = json!(ORANGE);
    assert_eq!(pixels(&app), drawn(explicit.clone()), "the same pixels as the explicit orange");
    explicit["useCustomColor"] = json!(false);
    assert_ne!(pixels(&app), drawn(explicit), "not the natural colours");
}

#[test]
fn unticked_the_flames_keep_their_natural_colours_whatever_the_swatch_shows() {
    let natural = drawn(json!({}));
    assert_eq!(drawn(json!({"useCustomColor": false, "color": ORANGE})), natural);
    assert_eq!(drawn(json!({"useCustomColor": false})), natural);

    let mut app = new_app();
    let id = open(&mut app);
    let ctx = app.ctx().clone();
    let mut with_box_off = serde_json::to_value(fields_of(&app, id)).unwrap();
    with_box_off["useCustomColor"] = json!(false);
    with_box_off["color"] = json!("#00ff00");
    let _ = crate::dialogs::confirm(&mut app, &ctx, id);
    passes(&mut app, 3);
    assert_eq!(pixels(&app), drawn(with_box_off), "the dialog's OK with the box off, whatever the swatch");
}

#[test]
fn the_command_without_a_colour_uses_the_same_orange() {
    let orange = drawn(json!({"color": ORANGE}));
    assert_eq!(drawn(json!({"useCustomColor": true})), orange);
    assert_ne!(orange, drawn(json!({})));
}

#[test]
fn only_a_colour_still_uses_that_colour() {
    let red = drawn(json!({"color": "#ff0000"}));
    assert_ne!(red, drawn(json!({"color": ORANGE})));
    assert_eq!(drawn(json!({"useCustomColor": true, "color": "#ff0000"})), red);
    assert_eq!(drawn(json!({"color": [1.0, 0.0, 0.0]})), red);
}

/// A colour the command can't read keeps today's result (the natural colours), even when ticked.
#[test]
fn an_unreadable_colour_keeps_todays_result() {
    assert_eq!(drawn(json!({"useCustomColor": true, "color": "red"})), drawn(json!({})));
}
