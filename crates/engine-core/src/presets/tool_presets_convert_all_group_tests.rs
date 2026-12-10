//! #19841: Convert All turns the painting tools' presets into brush presets inside a new brush
//! group at the end of the list, numbered on each further run; the tool presets stay.
//!
//! Each test brings its own imports and helpers, so the module holds nothing outside test builds.

#[test]
fn convert_all_appends_one_brush_preset_per_painting_tool_preset_into_a_new_last_group() {
    use crate::brush_preset_cmds::group_order;
    use crate::presets::PresetsExt;
    use crate::presets::tools::ToolPreset;
    use serde_json::json;

    let preset = |name: &str, tool: &str, options: serde_json::Value| ToolPreset { name: name.into(), tool: tool.into(), options };
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    // One preset of each tool that converts, in a mixed order, between presets of tools that don't.
    s.presets_mut().tool_presets = vec![
        preset("Soft Blur", "blur", json!({})),
        preset("Smudge Wide", "smudge", json!({"brush": {"size": 80.0}})),
        preset("Stamp", "cloneStamp", json!({})),
        preset("Dodge Highlights", "dodge", json!({})),
        preset("Heal Small", "healing", json!({"brush": {"size": 10.0}})),
        preset("Erase Big", "eraser", json!({"brush": {"size": 77.0}})),
        preset("History", "historyBrush", json!({})),
        preset("Crop Square", "crop", json!({})),
        preset("Wet Mix", "mixerBrush", json!({})),
        preset("Red Paint", "brush", json!({"foreground": [1.0, 0.0, 0.0, 1.0]})),
        preset("Remove Background", "backgroundEraser", json!({"brush": {"size": 40.0}})),
        preset("Fine Line", "pencil", json!({})),
    ];
    s.tools.brush.size = 23.0;
    let library = s.tools.presets.to_vec();
    let tool_presets = s.presets().tool_presets.clone();
    let brush = (*s.tools.brush).clone();
    let past = s.active().unwrap().history.past_len();

    let r = s.execute("tool.presets.convertAll", json!({})).unwrap();
    let group = r["group"].as_str().unwrap().to_string();

    assert_eq!(&s.tools.presets[..library.len()], &library[..], "the library before the run is unchanged");
    let new = s.tools.presets[library.len()..].to_vec();
    assert_eq!(
        new.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        ["Soft Blur", "Stamp", "Dodge Highlights", "Erase Big", "History", "Wet Mix", "Red Paint", "Fine Line"],
        "the painting tools' presets, in tool-preset order"
    );
    assert_eq!(r["count"], json!(new.len()));
    assert!(new.iter().all(|p| p.group == group && !p.builtin), "all go into the new group: {new:?}");
    assert!(!library.iter().any(|p| p.group == group), "the group {group:?} is new");
    assert_eq!(group, "Converted Tool Presets");
    assert_eq!(group_order(&s.tools.presets).last(), Some(&group), "the new group is last in the panel");

    let by_name = |n: &str| new.iter().find(|p| p.name == n).unwrap();
    assert_eq!(by_name("Erase Big").brush.size, 77.0, "a stored brush size carries over");
    assert_eq!(by_name("Fine Line").brush.size, brush.size, "a preset without a brush takes the current brush");
    let red = by_name("Red Paint");
    assert!(red.captures.color && red.brush.color == [1.0, 0.0, 0.0, 1.0], "a stored colour carries over: {:?}", red.captures);
    assert!(!by_name("Stamp").captures.color, "a preset without a colour leaves the foreground alone");

    assert_eq!(s.presets().tool_presets, tool_presets, "the tool presets stay");
    assert_eq!(*s.tools.brush, brush, "the current brush stays");
    assert_eq!(s.active().unwrap().history.past_len(), past, "no history state is added");
}

#[test]
fn a_second_run_converts_again_into_the_next_numbered_group() {
    use crate::brush_preset_cmds::group_order;
    use crate::presets::PresetsExt;
    use crate::presets::tools::ToolPreset;
    use serde_json::json;

    let preset = |name: &str, tool: &str| ToolPreset { name: name.into(), tool: tool.into(), options: json!({}) };
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.presets_mut().tool_presets =
        vec![preset("Soft Blur", "blur"), preset("Smudge", "smudge"), preset("Erase", "eraser"), preset("Paint", "brush"), preset("Crop", "crop")];
    let start = s.tools.presets.len();
    let first = s.execute("tool.presets.convertAll", json!({})).unwrap();
    let first_group = first["group"].as_str().unwrap().to_string();
    let after_first = s.tools.presets.to_vec();

    let second = s.execute("tool.presets.convertAll", json!({})).unwrap();
    let group = second["group"].as_str().unwrap();
    assert_eq!(group, format!("{first_group} 2"));
    assert_eq!(&s.tools.presets[..after_first.len()], &after_first[..], "the first run's presets stay as they were");
    let new = s.tools.presets[after_first.len()..].to_vec();
    assert_eq!(new.len(), after_first.len() - start, "the same presets convert again, none skipped");
    assert!(new.iter().all(|p| p.group == group));
    assert_eq!(group_order(&s.tools.presets).last().map(String::as_str), Some(group));
    for p in &new {
        let same = s.tools.presets.iter().filter(|x| x.name.eq_ignore_ascii_case(&p.name)).count();
        assert_eq!(same, 1, "{:?} overwrites or shadows no other preset", p.name);
    }

    let third = s.execute("tool.presets.convertAll", json!({})).unwrap();
    assert_eq!(third["group"], json!(format!("{first_group} 3")));
}

#[test]
fn the_default_presets_and_other_tools_presets_do_not_convert() {
    use crate::presets::PresetsExt;
    use crate::presets::tools::{ToolPreset, builtin};
    use serde_json::json;

    let preset = |name: &str, tool: &str| ToolPreset { name: name.into(), tool: tool.into(), options: json!({}) };
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.presets_mut().tool_presets = builtin();
    let library = s.tools.presets.to_vec();
    assert!(s.execute("tool.presets.convertAll", json!({})).is_err(), "nothing to convert among the defaults");
    assert_eq!(s.tools.presets.to_vec(), library, "a refused run leaves the library as it was");

    let mut presets = builtin();
    presets.extend([preset("Smudge", "smudge"), preset("My Heal", "healing"), preset("Sharp", "sharpen"), preset("Paint", "brush")]);
    s.presets_mut().tool_presets = presets;
    let r = s.execute("tool.presets.convertAll", json!({})).unwrap();
    let new = s.tools.presets[library.len()..].to_vec();
    assert_eq!(new.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Paint"], "only the Brush preset converts");
    assert_eq!(r["count"], json!(1));
}

#[test]
fn an_invalid_stored_colour_converts_nothing() {
    use crate::presets::PresetsExt;
    use crate::presets::tools::ToolPreset;
    use serde_json::json;

    let preset = |name: &str, tool: &str, options: serde_json::Value| ToolPreset { name: name.into(), tool: tool.into(), options };
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.presets_mut().tool_presets = vec![preset("Paint", "brush", json!({})), preset("Bad Colour", "pencil", json!({"foreground": "red"}))];
    let library = s.tools.presets.to_vec();
    let err = s.execute("tool.presets.convertAll", json!({})).unwrap_err().to_string();
    assert!(err.contains("Bad Colour"), "the error names the preset: {err}");
    assert_eq!(s.tools.presets.to_vec(), library, "no preset of the run is added");
}
