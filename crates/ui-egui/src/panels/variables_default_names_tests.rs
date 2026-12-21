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
    fill_default_names(&mut defs, &mut []);
    assert_eq!(defs[1].name, "VisibilityVariable1");
    assert_eq!(defs[2].name, "VisibilityVariable3");

    defs.remove(1);
    defs.push(VarDef::new(4));
    fill_default_names(&mut defs, &mut []);
    assert_eq!(defs[1].name, "VisibilityVariable3");
    assert_eq!(defs[2].name, "VisibilityVariable1");
    defs[0].set_type("textReplacement");
    defs[1].set_type("textReplacement");
    fill_default_names(&mut defs, &mut []);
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
    fill_default_names(&mut defs, &mut []);
    assert_eq!(defs[4].name, "PixelVariable4");
    assert_eq!(defs[5].name, "VisibilityVariable1", "an explicit default-looking name is kept");
    assert_eq!(defs[6].name, "");
}

#[test]
fn reused_suggestions_start_fresh_in_each_data_set() {
    let mut state = VariablesState { defs: vec![VarDef::new(1), VarDef::new(2)], data_sets: vec![DataSetRow::default(); 2], ..Default::default() };
    fill_default_names(&mut state.defs, &mut state.data_sets);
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
        fill_default_names(&mut draft.defs, &mut draft.data_sets);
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

#[test]
fn returning_to_visibility_keeps_the_rows_own_value_until_the_name_is_reused() {
    let mut state = VariablesState { defs: vec![VarDef::new(1)], data_sets: vec![DataSetRow::default()], ..Default::default() };
    fill_default_names(&mut state.defs, &mut state.data_sets);
    state.fill_values();
    state.data_sets[0].values[0].value = Cell::Flag(false);
    state.defs[0].set_type("textReplacement");
    fill_default_names(&mut state.defs, &mut state.data_sets);

    for reused in [false, true] {
        let mut draft = state.clone();
        if reused {
            draft.defs.push(VarDef::new(2));
            fill_default_names(&mut draft.defs, &mut draft.data_sets);
            draft.fill_values();
            draft.data_sets[0].values.iter_mut().find(|v| v.variable == "VisibilityVariable1").unwrap().value = Cell::Flag(false);
            draft.defs.pop();
        }
        draft.defs[0].set_type("visibility");
        fill_default_names(&mut draft.defs, &mut draft.data_sets);
        draft.fill_values();
        assert_eq!(draft.defs[0].name, "VisibilityVariable1");
        let visibility = draft.data_sets[0].values.iter().find(|v| v.variable == "VisibilityVariable1").unwrap();
        assert_eq!(visibility.value, Cell::Flag(reused));
    }
}

#[test]
fn moving_a_named_row_carries_its_values_through_type_changes_and_back() {
    let mut state = VariablesState { defs: vec![VarDef::new(1)], data_sets: vec![DataSetRow::default()], ..Default::default() };
    fill_default_names(&mut state.defs, &mut state.data_sets);
    state.fill_values();
    state.data_sets[0].values[0].value = Cell::Flag(false);
    let original = state.data_sets_params();

    for layer in [2, 1] {
        state.defs[0].layer = layer;
        fill_default_names(&mut state.defs, &mut state.data_sets);
        assert_eq!(state.data_sets_params(), original);
        for ty in ["textReplacement", "visibility"] {
            state.defs[0].set_type(ty);
            fill_default_names(&mut state.defs, &mut state.data_sets);
        }
        state.fill_values();
        assert_eq!(state.data_sets_params(), original);
    }
}

#[test]
fn automation_can_supply_values_before_or_after_their_definitions() {
    let ctx = egui::Context::default();
    let defs = json!([{"layer": 1}]);
    let sets = json!([{"name": "Hidden", "values": [{"variable": "VisibilityVariable1", "kind": "visibility", "value": false}]}]);
    for values_first in [false, true] {
        let mut dialog = VariablesDialog::new(VariablesState::default(), vec![]);
        let mut fields = [("defs", defs.clone()), ("dataSets", sets.clone())];
        if values_first {
            fields.reverse();
        }
        for (field, value) in fields {
            dialog.set_json_field(&ctx, field, value).unwrap();
        }
        assert_eq!(dialog.json_fields().unwrap()["dataSets"], sets);
        dialog.set_json_field(&ctx, "defs", json!([{"layer": 1, "type": "textReplacement"}])).unwrap();
        dialog.set_json_field(&ctx, "defs", defs.clone()).unwrap();
        assert_eq!(dialog.confirm(&ctx).unwrap().state.data_sets_params()["dataSets"], sets);
        dialog.set_json_field(&ctx, "defs", json!([{"layer": 2}])).unwrap();
        assert!(dialog.state.data_sets[0].values.is_empty());
    }
}
