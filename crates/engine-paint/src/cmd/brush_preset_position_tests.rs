use super::*;

/// #28236: `after` puts new presets right behind a preset, in its group and folder; `group` at the end of that group;
/// without a place they go to the end of the list, outside every group.
#[test]
fn a_new_preset_goes_after_the_named_one_into_the_group_or_to_the_end() {
    let mut s = crate::session();
    let row = |name: &str, group: &str, folder: &[&str]| BrushPreset {
        name: name.into(),
        brush: BrushSettings::default(),
        builtin: false,
        group: group.into(),
        folder: folder.iter().map(|f| f.to_string()).collect(),
        captures: Default::default(),
    };
    *s.tools.presets = std::sync::Arc::new(vec![row("A", "Kit", &["Ink"]), row("Same", "Kit", &["Ink"]), row("B", "Kit", &[]), row("Z", "Other", &[])]);
    // Three in a row, each after the one just made, which is the current preset. The first shares its name with a
    // later one, which stays the second of that name.
    let mut after = json!({"after": "A"});
    for name in ["Same", "Two", "Three"] {
        let mut p = after.clone();
        p["name"] = json!(name);
        p["newPreset"] = json!(true);
        s.execute("brush.presets.save", p).unwrap();
        after = json!({"after": s.tools.current_preset, "afterOccurrence": s.tools.current_preset_occurrence});
    }
    s.execute("brush.presets.save", json!({"name": "In Kit", "group": "Kit"})).unwrap();
    s.execute("brush.presets.save", json!({"name": "In Ink", "group": "Kit", "folder": ["Ink"]})).unwrap();
    s.execute("brush.presets.save", json!({"name": "Last"})).unwrap();
    let rows: Vec<String> = s.tools.presets.iter().map(|p| format!("{}/{}/{}", p.group, p.folder.join("/"), p.name)).collect();
    assert_eq!(
        rows,
        ["Kit/Ink/A", "Kit/Ink/Same", "Kit/Ink/Two", "Kit/Ink/Three", "Kit/Ink/Same", "Kit/Ink/In Ink", "Kit//B", "Kit//In Kit", "Other//Z", "//Last"]
    );
    let before = s.tools.presets.clone();
    for place in [json!({"after": "Nobody"}), json!({"after": "A", "group": "Kit"}), json!({"folder": ["Ink"]})] {
        let mut p = place.clone();
        p["name"] = json!("Refused");
        assert!(s.execute("brush.presets.save", p).is_err(), "{place}");
    }
    assert_eq!(s.tools.presets, before);
}
