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

/// A preset added before the only preset of its name makes that one the second: what the other tools set aside and the
/// shell follows stays on it.
#[test]
fn a_preset_added_before_the_one_of_its_name_leaves_the_set_aside_references_on_it() {
    let mut s = crate::session();
    let row = |name: &str| BrushPreset {
        name: name.into(),
        brush: BrushSettings::default(),
        builtin: false,
        group: String::new(),
        folder: Vec::new(),
        captures: Default::default(),
    };
    *s.tools.presets = std::sync::Arc::new(vec![row("A"), row("Same")]);
    s.tools.tool_presets = vec![("eraser".into(), "same".into(), 0)];
    s.tools.followed_presets = vec![photocraft_engine_core::FollowedPreset { noted: ("Same".into(), 0), now: Some(("Same".into(), 0)) }];
    s.execute("brush.presets.save", json!({"name": "Same", "newPreset": true, "after": "A"})).unwrap();
    assert_eq!(s.tools.current_preset_occurrence, 0);
    assert_eq!(s.tools.tool_presets, [("eraser".to_string(), "same".to_string(), 1)]);
    assert_eq!(s.tools.followed_presets[0].now, Some(("Same".to_string(), 1)));
}

/// A save that replaces a preset leaves it in its place and group: the place is for the one a save adds.
#[test]
fn a_replacing_save_ignores_the_place() {
    let mut s = crate::session();
    let row = |name: &str, group: &str| BrushPreset {
        name: name.into(),
        brush: BrushSettings::default(),
        builtin: false,
        group: group.into(),
        folder: Vec::new(),
        captures: Default::default(),
    };
    *s.tools.presets = std::sync::Arc::new(vec![row("A", "One"), row("B", "One"), row("C", "Two")]);
    for place in [json!({"after": "C"}), json!({"after": "Nobody"}), json!({"group": "Two"})] {
        let mut p = place.clone();
        p["name"] = json!("A");
        s.execute("brush.presets.save", p).unwrap();
        let names: Vec<&str> = s.tools.presets.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["A", "B", "C"], "{place}");
        assert_ne!(s.tools.presets[0].group, "Two", "{place}");
    }
}
