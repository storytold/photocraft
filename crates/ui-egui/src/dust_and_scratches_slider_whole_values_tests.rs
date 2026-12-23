//! #29540: Filter › Noise › Dust & Scratches' Radius and Threshold are whole numbers, as their fields show. A slider
//! drag must not keep a fraction the field hides, and a fraction remembered before the fix must not reach the filter
//! unseen: the values OK sends are the whole numbers in the fields.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const DUST: &str = "filter.noise.dustAndScratches";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app
}

/// Opens Dust & Scratches from the menu and returns its dialog's id.
fn open(app: &mut PhotocraftApp) -> craft::ui::dialog::DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, DUST, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap()
}

/// The params OK sends for the values `radius` and `threshold` set in the open dialog.
fn sent_after_drag(radius: f64, threshold: f64) -> Value {
    let mut app = app();
    let ctx = app.ctx().clone();
    let id = open(&mut app);
    app.framework.dialogs.set_json_field(&ctx, id, "radius", json!(radius)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "threshold", json!(threshold)).unwrap();
    let form = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    let sent = crate::filter_dialog::command_params(DUST, form.fields());
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    sent
}

#[test]
fn dust_and_scratches_slider_values_are_whole_numbers() {
    // A quarter of the track: the fraction the sliders kept, which the fields showed rounded.
    let sent = sent_after_drag(125.75, 63.75);
    for key in ["radius", "threshold"] {
        let value = sent[key].as_f64().unwrap_or_else(|| panic!("{key} is sent as a number"));
        assert_eq!(value.fract(), 0.0, "{key} is a whole number, as its field shows");
    }
    assert_eq!(sent["radius"], json!(126), "Radius is the number its field shows");
    assert_eq!(sent["threshold"], json!(64), "Threshold is the number its field shows");
}
