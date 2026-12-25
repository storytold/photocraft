//! #29516: Alt + Reset in the Displace dialog goes back to the values the dialog opened with, not to the first-use
//! defaults.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const DISPLACE: &str = "filter.distort.displace";

type App = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn open(h: &mut App) -> DialogId {
    let id = crate::filter_dialog::open(h.state_mut(), DISPLACE).expect("Displace opens");
    h.run_steps(4);
    id
}

fn set(h: &mut App, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    h.run_steps(2);
}

fn set_all(h: &mut App, id: DialogId, horizontal: i64, vertical: i64, fit: &str, areas: &str) {
    set(h, id, "horizontal", json!(horizontal));
    set(h, id, "vertical", json!(vertical));
    set(h, id, "fit", json!(fit));
    set(h, id, "undefinedAreas", json!(areas));
}

/// The dialog's Horizontal, Vertical, fit and undefined areas.
fn values(h: &App, id: DialogId) -> (f64, f64, String, String) {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog stays open");
    let f = dialog.fields();
    let text = |key: &str| f.text(key).expect("a choice").to_string();
    (f.number("horizontal").expect("horizontal"), f.number("vertical").expect("vertical"), text("fit"), text("undefinedAreas"))
}

fn at(horizontal: f64, vertical: f64, fit: &str, areas: &str) -> (f64, f64, String, String) {
    (horizontal, vertical, fit.to_string(), areas.to_string())
}

fn click(h: &mut App, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(6);
}

/// Alt turns Cancel into Reset.
fn alt_reset(h: &mut App) {
    h.get_by_label("Cancel").click_modifiers(egui::Modifiers::ALT);
    h.run_steps(4);
}

/// Writes a displacement map into `dir` and returns its path.
fn map_file(dir: &std::path::Path) -> String {
    let path = dir.join("map.png");
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let bytes = photocraft_io::export(&session.active().unwrap().doc, "map.png", &Default::default()).unwrap().bytes;
    std::fs::write(&path, bytes).unwrap();
    path.to_str().unwrap().to_string()
}

#[test]
fn reset_returns_to_the_values_the_dialog_opened_with() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness();
    let id = open(&mut h);
    set_all(&mut h, id, 33, -7, "tile", "wrap");
    set(&mut h, id, "mapPath", json!(map_file(dir.path())));
    click(&mut h, "OK");

    let id = open(&mut h);
    assert_eq!(values(&h, id), at(33.0, -7.0, "tile", "wrap"), "it opens with the last values");
    set_all(&mut h, id, 77, 5, "stretch", "repeat");
    alt_reset(&mut h);
    assert_eq!(values(&h, id), at(33.0, -7.0, "tile", "wrap"));

    set_all(&mut h, id, 1, 2, "stretch", "repeat");
    click(&mut h, "Cancel");
    let id = open(&mut h);
    set(&mut h, id, "horizontal", json!(77));
    alt_reset(&mut h);
    assert_eq!(values(&h, id), at(33.0, -7.0, "tile", "wrap"), "a cancelled dialog's values are dropped");
}

#[test]
fn on_a_first_use_reset_returns_to_the_defaults() {
    let mut h = harness();
    let id = open(&mut h);
    set_all(&mut h, id, 33, -7, "tile", "wrap");
    alt_reset(&mut h);
    assert_eq!(values(&h, id), at(10.0, 10.0, "stretch", "repeat"));
}

#[test]
fn reset_on_a_smart_filter_returns_to_its_stored_values() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness();
    let stored = json!({"horizontal": 33, "vertical": -7, "fit": "tile", "undefinedAreas": "wrap", "mapPath": map_file(dir.path())});
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("edit.fill", json!({"contents": "black"})).unwrap();
    h.state_mut().run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    h.state_mut().run(DISPLACE, stored.clone()).unwrap();
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    let target = crate::smart_filter_dialog::target(h.state(), layer, 0).unwrap();
    let id = crate::filter_dialog::open_smart_edit(h.state_mut(), DISPLACE, stored.as_object().unwrap(), target).unwrap();
    h.run_steps(4);
    set_all(&mut h, id, 77, 5, "stretch", "repeat");
    alt_reset(&mut h);
    assert_eq!(values(&h, id), at(33.0, -7.0, "tile", "wrap"));
}
