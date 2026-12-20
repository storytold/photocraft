use super::*;

#[test]
fn new_rows_fill_gaps_without_renumbering_existing_variables() {
    let stored = photocraft_doc::Variables {
        defs: vec![photocraft_doc::VariableDef {
            name: "VisibilityVariable2".into(),
            layer: photocraft_doc::LayerId(1),
            kind: photocraft_doc::VarKind::Visibility,
        }],
        ..Default::default()
    };
    let mut defs = VariablesState::from_doc(&stored, Page::Define).defs;
    defs.extend([VarDef::new(2), VarDef::new(3)]);
    fill_default_names(&mut defs, &mut [], &[]);
    assert_eq!(defs[1].name, "VisibilityVariable1");
    assert_eq!(defs[2].name, "VisibilityVariable3");

    defs.remove(1);
    defs.push(VarDef::new(4));
    fill_default_names(&mut defs, &mut [], &[]);
    assert_eq!(defs[1].name, "VisibilityVariable3");
    assert_eq!(defs[2].name, "VisibilityVariable1");
    defs[0].set_type("textReplacement");
    defs[1].set_type("textReplacement");
    fill_default_names(&mut defs, &mut [], &[]);
    assert_eq!(defs[0].name, "VisibilityVariable2", "a saved name is no longer a suggestion");
    assert_eq!(defs[1].name, "TextVariable1");
}

#[test]
fn dialog_numbers_omitted_names_around_explicit_names_of_any_type() {
    let ctx = egui::Context::default();
    let mut dialog = VariablesDialog::new(VariablesState::default(), vec![]);
    let rows = json!([
        {"type": "pixelReplacement"}, {"type": "pixelReplacement"}, {"type": "textReplacement"},
        {"name": "PixelVariable1"}, {}, {"name": "VisibilityVariable1"}, {"name": ""}
    ]);
    dialog.set_json_field(&ctx, "defs", rows).unwrap();
    let inspected = dialog.json_fields().unwrap();
    let answer = dialog.confirm(&ctx).unwrap();
    assert_eq!(inspected["defs"], answer.state.defs_params()["defs"]);
    let mut defs = answer.state.defs;
    assert_eq!(defs[0].name, "PixelVariable2");
    assert_eq!(defs[1].name, "PixelVariable3");
    assert_eq!(defs[2].name, "TextVariable1");
    assert_eq!(defs[4].name, "VisibilityVariable2");

    for def in &mut defs[4..] {
        def.set_type("pixelReplacement");
    }
    fill_default_names(&mut defs, &mut [], &[]);
    assert_eq!(defs[4].name, "PixelVariable4");
    assert_eq!(defs[5].name, "VisibilityVariable1", "an explicit default-looking name is kept");
    assert_eq!(defs[6].name, "");
}

#[test]
fn reused_suggestions_start_fresh_in_each_data_set() {
    let mut state = VariablesState { defs: vec![VarDef::new(1), VarDef::new(2)], data_sets: vec![DataSetRow::default(); 2], ..Default::default() };
    fill_default_names(&mut state.defs, &mut state.data_sets, &[]);
    state.fill_values();
    for set in &mut state.data_sets {
        for value in &mut set.values {
            value.value = Cell::Flag(false);
        }
    }

    let mut removed = state.clone();
    removed.defs.remove(0);
    let mut renamed = state.clone();
    renamed.defs[0].name = "Logo".into();
    renamed.defs[0].suggested = false;
    state.defs[0].set_type("textReplacement");
    for mut draft in [removed, renamed, state] {
        draft.defs.push(VarDef::new(3));
        fill_default_names(&mut draft.defs, &mut draft.data_sets, &[]);
        draft.fill_values();
        for set in &draft.data_sets {
            let value = |name: &str| set.values.iter().find(|v| v.variable == name).unwrap().value.clone();
            assert_eq!(value("VisibilityVariable1"), Cell::Flag(true));
            assert_eq!(value("VisibilityVariable2"), Cell::Flag(false));
        }
    }
}

#[test]
fn replacing_defs_only_drops_values_for_new_suggestions() {
    let ctx = egui::Context::default();
    let mut dialog = VariablesDialog::new(VariablesState::default(), vec![]);
    let mut defs = json!([{"layer": 1}, {"layer": 2}, {"layer": 3, "name": "VisibilityVariable3"}]);
    dialog.set_json_field(&ctx, "defs", defs.clone()).unwrap();
    let values = json!([
        {"variable": "VisibilityVariable1", "kind": "visibility", "value": false},
        {"variable": "VisibilityVariable2", "kind": "visibility", "value": false},
        {"variable": "VisibilityVariable3", "kind": "visibility", "value": false},
        {"variable": "Caption", "kind": "text", "value": "Untouched"}
    ]);
    dialog.set_json_field(&ctx, "dataSets", json!([{"name": "Hidden", "values": values}])).unwrap();
    defs[0]["layer"] = json!(4);
    defs[2]["layer"] = json!(5);
    dialog.set_json_field(&ctx, "defs", defs).unwrap();
    let saved = dialog.confirm(&ctx).unwrap().state.data_sets_params();
    assert_eq!(saved["dataSets"][0]["values"], json!([values[1], values[2], values[3]]));
}
