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
    fill_default_names(&mut defs);
    assert_eq!(defs[1].name, "VisibilityVariable1");
    assert_eq!(defs[2].name, "VisibilityVariable3");

    defs.remove(1);
    defs.push(VarDef::new(4));
    fill_default_names(&mut defs);
    assert_eq!(defs[1].name, "VisibilityVariable3");
    assert_eq!(defs[2].name, "VisibilityVariable1");
    defs[0].set_type("textReplacement");
    defs[1].set_type("textReplacement");
    fill_default_names(&mut defs);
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
    fill_default_names(&mut defs);
    assert_eq!(defs[4].name, "PixelVariable4");
    assert_eq!(defs[5].name, "VisibilityVariable1", "an explicit default-looking name is kept");
    assert_eq!(defs[6].name, "");
}
