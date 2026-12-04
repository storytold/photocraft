//! #19690: a black picked as HSB keeps its hue and saturation when the Color Picker reopens.

use craft::color_ui::ui::{ColorPickerDialog, PickedColor};
use craft::theme::{ModelValues, Srgba};
use serde_json::json;

use super::*;

fn hsb_shown(app: &PhotocraftApp, id: DialogId) -> Option<[f32; 3]> {
    let model = testing::current(app, id).expect("the picker shows a colour").model?;
    (model.model == "hsb").then(|| [model.values[0], model.values[1], model.values[2]])
}

fn pick(app: &mut PhotocraftApp, id: DialogId, picked: PickedColor) {
    app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id).expect("the picker is open").set_color(picked);
    crate::dialogs::testing::confirm(app, id).unwrap();
}

fn hsb(values: [f32; 3]) -> PickedColor {
    let model = ModelValues::new("hsb", &values);
    PickedColor::in_model(Srgba::from_rgb_array(photocraft_color::convert::hsb_to_rgb([values[0], values[1] / 100.0, values[2] / 100.0])), model)
}

#[test]
fn hsb_black_keeps_its_hue_across_ok_a_reopen_and_a_double_swap() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    let id = open(&mut app, "foreground");
    pick(&mut app, id, hsb([220.0, 100.0, 0.0]));
    let id = open(&mut app, "foreground");
    assert_eq!(hsb_shown(&app, id), Some([220.0, 100.0, 0.0]), "the reopened picker shows the typed hue and saturation");
    crate::dialogs::testing::cancel(&mut app, id).unwrap();

    app.run("tools.swapColors", json!({})).unwrap();
    app.run("tools.swapColors", json!({})).unwrap();
    let id = open(&mut app, "foreground");
    assert_eq!(hsb_shown(&app, id), Some([220.0, 100.0, 0.0]), "the kept HSB follows the colour through X X");
}

#[test]
fn black_typed_as_hex_over_an_hsb_colour_reopens_without_the_hue() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let id = open(&mut app, "background");
    pick(&mut app, id, hsb([220.0, 100.0, 50.0]));
    let id = open(&mut app, "background");
    pick(&mut app, id, PickedColor::rgb(Srgba::from_rgb_array([0.0, 0.0, 0.0])));
    let id = open(&mut app, "background");
    assert_ne!(hsb_shown(&app, id).map(|v| v[0]), Some(220.0), "a hex edit drops the HSB it replaced");
}

#[test]
fn automation_sets_a_background_hsb_the_picker_reopens_on() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("tools.setColors", json!({"background": "#000000", "backgroundHsb": [220, 100, 0]})).unwrap();
    let id = open(&mut app, "background");
    assert_eq!(hsb_shown(&app, id), Some([220.0, 100.0, 0.0]));
}
