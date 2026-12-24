//! #27929: a Custom Smart Filter whose matrix cells are stored as decimals opens with that matrix.

use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const CELLS: [i64; 25] = [0, 0, 0, 0, 0, 0, 0, -1, 0, 0, 0, -1, 5, -1, 0, 0, 0, -1, 0, 0, 0, 0, 0, 0, 0];

fn filter_params(app: &PhotocraftApp) -> Value {
    let doc = app.session.active().unwrap();
    match &doc.doc.layer(doc.active_layer.unwrap()).unwrap().content {
        LayerContent::Smart(sm) => sm.smart_filters[0].params.clone(),
        _ => panic!("not a smart object"),
    }
}

/// Opens the editor of a Custom filter recorded with `kernel`, enters `wanted` when it differs from the matrix shown,
/// and confirms: the filter then holds `wanted`, with its Scale and Offset, and without an edit the same pixels.
fn assert_ok_stores(kernel: Value, wanted: [i64; 25]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "background": "#000000"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#bf8040"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("filter.other.custom", json!({"kernel": kernel, "scale": 2, "offset": 3})).unwrap();
    let before = photocraft_compose::flatten(&app.session.active().unwrap().doc);

    let ctx = app.ctx().clone();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let sm = match &app.session.active().unwrap().doc.layer(layer).unwrap().content {
        LayerContent::Smart(sm) => sm.clone(),
        _ => panic!("not a smart object"),
    };
    crate::smart_ui::open_editor(&mut app, &ctx, layer.0, &sm, 0);
    let id = app.framework.dialogs.stack().ids().next().expect("the Custom editor opens");
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    assert!(matches!(fields.get("kernel"), Some(FieldValue::Grid(cells)) if cells[..] == CELLS), "{kernel}: the editor shows the matrix");

    if wanted != CELLS {
        app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).unwrap().set_field("kernel", FieldValue::Grid(wanted.to_vec()));
    }
    let _ = crate::dialogs::confirm(&mut app, &ctx, id);
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(&mut app, ui));
    }
    let params = filter_params(&app);
    let cells: Vec<Option<f64>> = params["kernel"].as_array().unwrap().iter().map(Value::as_f64).collect();
    assert_eq!(cells, wanted.map(|c| Some(c as f64)), "{kernel}: OK stores the matrix shown");
    assert_eq!(params["scale"].as_f64(), Some(2.0), "{kernel}: OK keeps Scale");
    assert_eq!(params["offset"].as_f64(), Some(3.0), "{kernel}: OK keeps Offset");
    if wanted == CELLS {
        assert!(before == photocraft_compose::flatten(&app.session.active().unwrap().doc), "{kernel}: OK keeps the pixels");
    }
}

#[test]
fn a_matrix_stored_as_decimals_opens_and_survives_ok() {
    assert_ok_stores(json!(CELLS.map(|c| c as f64)), CELLS);
}

#[test]
fn a_matrix_stored_as_whole_numbers_opens_and_survives_ok() {
    assert_ok_stores(json!(CELLS), CELLS);
}

#[test]
fn editing_one_cell_of_a_matrix_stored_as_decimals_changes_only_that_cell() {
    let mut wanted = CELLS;
    wanted[12] = 7;
    assert_ok_stores(json!(CELLS.map(|c| c as f64)), wanted);
}
