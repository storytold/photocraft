//! #14420: Image › Adjustments › Color Lookup shows the 3D LUT File menu, Dither and Preview, as the reference
//! application's dialog does. Interpolation, Data, Data Encoding, File Name and Lut Format are not shown; they stay
//! command parameters, so a script or a recorded step still sets them.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::filter_dialog::{command_params, open};

const COLOR_LOOKUP: &str = "image.adjustments.colorLookup";

/// The rows the reference dialog has no control for.
const NOT_SHOWN: [&str; 5] = ["Interpolation", "Data", "Data Encoding", "File Name", "Lut Format"];

fn app_with_doc() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 4, "height": 4, "background": "#5a7896"})).unwrap();
    app
}

fn dialog() -> (Harness<'static, Box<PhotocraftApp>>, DialogId) {
    let mut app = app_with_doc();
    let id = open(&mut app, COLOR_LOOKUP).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, id)
}

fn fields_of(app: &PhotocraftApp, id: DialogId) -> DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone()
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
}

fn labelled(h: &Harness<'_, Box<PhotocraftApp>>, name: &str) -> bool {
    h.query_all_by(|node| node.label().as_deref().is_some_and(|label| label.trim_end_matches(':') == name)).next().is_some()
}

#[test]
fn the_dialog_shows_the_lut_menu_dither_and_preview_only() {
    let (h, _) = dialog();
    for name in ["3D LUT File", "Dither", "Preview"] {
        assert!(labelled(&h, name), "{name} is shown");
    }
    for name in NOT_SHOWN {
        assert!(!labelled(&h, name), "{name} is not shown");
    }
}

/// What a script or a recorded step sets for the rows not shown still reaches the command.
#[test]
fn the_rows_not_shown_still_take_a_scripts_values() {
    let (mut h, id) = dialog();
    let app = h.state_mut();
    for (key, value) in [("interpolation", json!("trilinear")), ("dataEncoding", json!("base64")), ("lutFormat", json!("3dl")), ("fileName", json!("ramp.3dl"))]
    {
        set(app, id, key, value);
    }
    let params = command_params(COLOR_LOOKUP, &fields_of(app, id));
    assert_eq!(params["interpolation"], json!("trilinear"), "{params}");
    assert_eq!(params["dataEncoding"], json!("base64"), "{params}");
    assert_eq!(params["lutFormat"], json!("3dl"), "{params}");
    assert_eq!(params["fileName"], json!("ramp.3dl"), "{params}");
}

/// A recorded step's Data Encoding and Lut Format describe its own data: a look picked in the menu does not inherit
/// them, so it is not read as base64 or as a `.3dl` the dialog no longer shows.
#[test]
fn a_look_picked_in_the_menu_drops_a_recorded_encoding_and_format() {
    let (mut h, id) = dialog();
    set(h.state_mut(), id, "dataEncoding", json!("base64"));
    set(h.state_mut(), id, "lutFormat", json!("3dl"));
    h.run_steps(2);
    h.get_all_by_label("3D LUT File").find(|n| n.accesskit_node().role() != Role::Label).expect("the 3D LUT File menu").click();
    h.run_steps(3);
    h.get_by_label("Warm Filter").click();
    h.run_steps(3);
    let params = command_params(COLOR_LOOKUP, &fields_of(h.state(), id));
    assert_eq!(params["lut"], json!("warm"), "the pick took: {params}");
    assert!(params.get("dataEncoding").is_none_or(|v| v == "text"), "{params}");
    assert!(params.get("lutFormat").is_none_or(|v| v == "auto"), "{params}");
}
