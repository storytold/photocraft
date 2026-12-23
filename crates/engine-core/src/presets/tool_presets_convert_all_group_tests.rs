//! #19841: Convert All puts one brush preset per brush-tool preset into a new group "Converted
//! Tool Presets" at the end of the brush list, numbered on each further run; the tool presets stay
//! and no history state is added.

use serde_json::{Value, json};

use crate::Session;
use crate::preset_store::PresetStoreExt;
use crate::presets::PresetsExt;
use crate::presets::tools::CONVERTED_GROUP;

/// The eight tools measured as convertible, in the order the presets are saved here.
const CONVERTIBLE: &[&str] = &["blur", "cloneStamp", "dodge", "eraser", "historyBrush", "mixerBrush", "brush", "pencil"];

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s
}

/// One preset per convertible tool (named after the tool), with a size of its own, and one of a
/// tool that is not converted.
fn save_presets(s: &mut Session) -> Vec<String> {
    let mut names = Vec::new();
    for (i, tool) in CONVERTIBLE.iter().enumerate() {
        let size = 10.0 + i as f64;
        let r = s.execute("tool.presets.new", json!({"name": format!("T {tool}"), "tool": tool, "options": {"brush": {"size": size}}})).unwrap();
        names.push(r["name"].as_str().unwrap().to_string());
    }
    s.execute("tool.presets.new", json!({"name": "T sharpen", "tool": "sharpen", "options": {"brush": {"size": 5.0}}})).unwrap();
    names
}

fn convert_all(s: &mut Session) -> Value {
    s.execute("tool.presets.convertAll", json!({})).unwrap()
}

fn group_names(s: &Session, group: &str) -> Vec<String> {
    s.tools.presets.iter().filter(|p| p.group == group).map(|p| p.name.clone()).collect()
}

#[test]
fn convert_all_appends_the_brush_tool_presets_in_order_into_a_new_group_at_the_end() {
    let mut s = session();
    let names = save_presets(&mut s);
    let before = s.tools.presets.len();
    let tool_presets = s.presets().tool_presets.clone();
    let history = s.active().unwrap().history.entries().len();

    let r = convert_all(&mut s);
    assert_eq!(r["group"], json!(CONVERTED_GROUP), "{r}");
    assert_eq!(group_names(&s, CONVERTED_GROUP), names, "the tool presets' names, in their order");
    assert_eq!(s.tools.presets.len(), before + names.len(), "one brush preset per brush-tool preset");
    let tail: Vec<&str> = s.tools.presets[before..].iter().map(|p| p.group.as_str()).collect();
    assert!(tail.iter().all(|g| *g == CONVERTED_GROUP), "the group is at the end of the list: {tail:?}");
    assert!(s.tools.presets[..before].iter().all(|p| p.group != CONVERTED_GROUP), "the group is new");

    let sources = tool_presets.iter().filter(|t| names.contains(&t.name));
    for (tool_preset, brush_preset) in sources.zip(&s.tools.presets[before..]) {
        let stored = tool_preset.options["brush"]["size"].as_f64().unwrap() as f32;
        assert_eq!(brush_preset.brush.size, stored, "{} keeps its tool preset's brush", brush_preset.name);
    }
    assert_eq!(s.presets().tool_presets, tool_presets, "the tool presets stay");
    assert_eq!(s.active().unwrap().history.entries().len(), history, "no history state is added");
}

#[test]
fn each_further_run_converts_again_into_the_next_numbered_group() {
    let mut s = session();
    let names = save_presets(&mut s);
    let mut groups = Vec::new();
    for _ in 0..3 {
        let before = s.tools.presets.len();
        let r = convert_all(&mut s);
        let group = r["group"].as_str().unwrap().to_string();
        assert!(!groups.contains(&group), "each run makes a new group: {group} after {groups:?}");
        assert_eq!(s.tools.presets.len(), before + names.len(), "{group}: same-named presets are converted again, not skipped");
        assert_eq!(group_names(&s, &group), names, "{group} holds the tool presets' names unchanged");
        groups.push(group);
    }
    let expected: Vec<String> = [CONVERTED_GROUP.to_string(), format!("{CONVERTED_GROUP} 2"), format!("{CONVERTED_GROUP} 3")].into();
    assert_eq!(groups, expected, "the groups are numbered from 2");
}

#[test]
fn a_taken_group_number_is_skipped() {
    let mut s = session();
    save_presets(&mut s);
    convert_all(&mut s);
    // A group "… 2" the user already has (here: the first run's group renamed).
    s.execute("brush.presets.renameGroup", json!({"group": CONVERTED_GROUP, "newName": format!("{CONVERTED_GROUP} 2")})).unwrap();
    let r = convert_all(&mut s);
    assert_eq!(r["group"], json!(CONVERTED_GROUP), "the first free name is the unnumbered one again: {r}");
    let r = convert_all(&mut s);
    assert_eq!(r["group"], json!(format!("{CONVERTED_GROUP} 3")), "\"… 2\" is taken: {r}");
}

#[test]
fn only_the_measured_brush_tools_convert() {
    let mut s = session();
    save_presets(&mut s);
    s.execute("tool.presets.new", json!({"name": "My Healing", "tool": "healing", "options": {}})).unwrap();
    s.execute("tool.presets.new", json!({"name": "My Background Eraser", "tool": "backgroundEraser", "options": {}})).unwrap();
    convert_all(&mut s);
    let converted = group_names(&s, CONVERTED_GROUP);
    assert_eq!(converted.len(), CONVERTIBLE.len(), "{converted:?}");
    for skipped in ["T sharpen", "My Healing", "My Background Eraser", "Healing 30 px", "Background Eraser Once 40 px"] {
        assert!(!converted.iter().any(|n| n == skipped), "{skipped} is not converted: {converted:?}");
    }
}

#[test]
fn convert_all_is_greyed_with_only_the_default_presets() {
    let mut s = session();
    let before = s.tools.presets.len();
    assert!(s.execute("tool.presets.convertAll", json!({})).is_err(), "no default preset is of a convertible tool");
    assert_eq!(s.tools.presets.len(), before, "nothing is added");
}

#[test]
fn a_preset_that_includes_colour_converts_with_it() {
    let mut s = session();
    let red = [1.0, 0.0, 0.0, 1.0];
    s.tools.foreground = red;
    s.execute("tool.presets.new", json!({"name": "Red", "tool": "brush", "includeColor": true})).unwrap();
    s.tools.foreground = [0.0, 0.0, 1.0, 1.0];
    convert_all(&mut s);
    let p = s.tools.presets.iter().find(|p| p.group == CONVERTED_GROUP).unwrap();
    assert!(p.captures.color, "picking it sets the foreground");
    assert_eq!(p.brush.color, red, "the colour the tool preset stored, not the current one");
}

/// The brush preset Convert All made from the tool preset named `name`.
fn converted(s: &Session, name: &str) -> photocraft_paint::BrushSettings {
    s.tools.presets.iter().find(|p| p.group == CONVERTED_GROUP && p.name == name).expect("converted").brush.clone()
}

/// Selecting the preset replaces a bitmap texture with a procedural one; converting it must too,
/// not fail on a pattern holding both kinds.
#[test]
fn a_preset_whose_texture_kind_differs_from_the_current_one_still_converts() {
    let mut s = session();
    let procedural = json!({"procedural": {"style": "dots", "size": 64, "seed": 7}});
    s.execute("tool.presets.new", json!({"name": "Dots", "tool": "brush", "options": {"brush": {"texture": {"pattern": procedural}}}})).unwrap();
    s.tools.brush.texture.pattern = photocraft_paint::Pattern::Tile(photocraft_paint::GrayTile::from_fn(4, 4, |x, _| x as f32 / 4.0));

    let r = s.execute("tool.presets.convertAll", json!({}));
    assert!(r.is_ok(), "differing texture kinds still convert: {r:?}");
    assert!(converted(&s, "Dots").texture.pattern.bitmap().is_none(), "the saved procedural pattern replaces the current bitmap");
}

/// A preset that stores only a size scales an enabled Dual Brush with it when selected; the
/// converted brush keeps the same proportion, and an explicit dual size still wins.
#[test]
fn a_size_only_preset_resizes_the_dual_brush_in_proportion() {
    let mut s = session();
    s.execute("tool.presets.new", json!({"name": "Big", "tool": "brush", "options": {"brush": {"size": 200.0}}})).unwrap();
    s.execute("tool.presets.new", json!({"name": "Big fixed", "tool": "brush", "options": {"brush": {"size": 200.0, "dualBrush": {"size": 25.0}}}})).unwrap();
    let brush = &mut *s.tools.brush;
    brush.size = 100.0;
    brush.dual_brush.enabled = true;
    brush.dual_brush.size = 20.0;
    let ratio = brush.dual_brush.size / brush.size;

    convert_all(&mut s);
    let big = converted(&s, "Big");
    assert!(big.size > 100.0, "the preset's size applies");
    assert!((big.dual_brush.size / big.size - ratio).abs() < 1e-6, "the dual size keeps its proportion: {} at {}", big.dual_brush.size, big.size);
    assert_eq!(converted(&s, "Big fixed").dual_brush.size, 25.0, "an explicit dual size is kept");
}

/// A preset saved with the legacy combined `overrideTilt` turns on both tilt axes when selected;
/// the converted brush does too, while an axis the preset names keeps its own value.
#[test]
fn a_legacy_override_tilt_applies_to_the_axes_the_preset_leaves_out() {
    let mut s = session();
    s.execute("tool.presets.new", json!({"name": "Tilt", "tool": "brush", "options": {"brush": {"pose": {"overrideTilt": true}}}})).unwrap();
    s.execute("tool.presets.new", json!({"name": "Tilt X", "tool": "brush", "options": {"brush": {"pose": {"overrideTilt": true, "overrideTiltY": false}}}}))
        .unwrap();
    let pose = &mut s.tools.brush.pose;
    (pose.override_tilt_x, pose.override_tilt_y) = (false, false);

    convert_all(&mut s);
    let tilt = converted(&s, "Tilt").pose;
    assert!(tilt.override_tilt_x && tilt.override_tilt_y, "the legacy flag sets both axes: {tilt:?}");
    let tilt_x = converted(&s, "Tilt X").pose;
    assert!(tilt_x.override_tilt_x && !tilt_x.override_tilt_y, "an explicit axis wins over the legacy flag: {tilt_x:?}");
}

/// Choosing such a preset refuses a stored colour that is not 3 or 4 numbers, so Convert All
/// refuses it too, names the preset, and leaves the brush presets as they were.
#[test]
fn a_malformed_stored_colour_is_refused_naming_the_preset() {
    for bad in [json!(null), json!(5), json!([1.0, 0.0]), json!(["a", "b", "c"]), json!("#ff0000")] {
        let mut s = session();
        s.execute("tool.presets.new", json!({"name": "Odd one", "tool": "brush", "options": {"foreground": bad}})).unwrap();
        let before = s.tools.presets.len();
        let err = s.execute("tool.presets.convertAll", json!({})).unwrap_err().to_string();
        assert!(err.contains("Odd one"), "{bad}: the error names the preset: {err}");
        assert_eq!(s.tools.presets.len(), before, "{bad}: nothing is added");
    }
}

#[test]
fn an_invalid_stored_brush_error_names_the_preset() {
    let mut s = session();
    s.execute("tool.presets.new", json!({"name": "Huge", "tool": "brush", "options": {"brush": {"size": 1.0e9}}})).unwrap();
    let err = s.execute("tool.presets.convertAll", json!({})).unwrap_err().to_string();
    assert!(err.contains("Huge"), "{err}");
}

#[test]
fn an_unnamed_tool_presets_numbered_name_stays_within_the_brush_preset_name_limit() {
    let mut s = session();
    s.execute("tool.presets.new", json!({"name": "Temporary", "tool": "brush"})).unwrap();
    s.execute("tool.presets.edit", json!({"action": "rename", "preset": "Temporary", "name": "", "allowEmptyName": true})).unwrap();
    convert_all(&mut s);
    convert_all(&mut s);
    convert_all(&mut s);
    let names: Vec<String> = s.tools.presets.iter().map(|p| p.name.to_lowercase()).collect();
    assert!(names.iter().all(|n| n.chars().count() <= crate::brush_preset_cmds::MAX_NAME), "every name fits");
    let mut unique = names.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "names stay unique");
}

#[test]
fn a_stored_zero_opacity_is_floored_as_choosing_the_preset_does() {
    let mut s = session();
    s.execute("tool.presets.new", json!({"name": "Ghost", "tool": "brush", "options": {"brush": {"opacity": 0.0}}})).unwrap();
    convert_all(&mut s);
    assert!(converted(&s, "Ghost").opacity > 0.0, "a 0 % brush paints nothing");
}

#[test]
fn size_and_tool_settings_are_captured_only_when_the_tool_preset_stores_them() {
    let mut s = session();
    s.execute("tool.presets.new", json!({"name": "Size only", "tool": "brush", "options": {"brush": {"size": 30.0}}})).unwrap();
    s.execute("tool.presets.new", json!({"name": "Flow only", "tool": "brush", "options": {"brush": {"flow": 0.5}}})).unwrap();
    s.execute("tool.presets.new", json!({"name": "No brush", "tool": "brush", "options": {"brush": null}})).unwrap();
    convert_all(&mut s);
    let captures = |name: &str| s.tools.presets.iter().find(|p| p.group == CONVERTED_GROUP && p.name == name).unwrap().captures.clone();
    let c = captures("Size only");
    assert!(c.size && !c.tool_settings, "{c:?}");
    let c = captures("Flow only");
    assert!(!c.size && c.tool_settings, "{c:?}");
    let c = captures("No brush");
    assert!(!c.size && !c.tool_settings, "{c:?}");
}

#[test]
fn a_tip_the_preset_does_not_store_is_kept() {
    let mut s = session();
    s.execute("tool.presets.new", json!({"name": "Plain", "tool": "brush", "options": {"brush": {"size": 12.0}}})).unwrap();
    s.tools.brush.tip = photocraft_paint::TipShape::Sampled(photocraft_paint::GrayTile::from_fn(5, 3, |x, y| ((x + y) % 4) as f32 / 3.0)).into();
    let tip = s.tools.brush.tip.clone();
    convert_all(&mut s);
    assert_eq!(converted(&s, "Plain").tip, tip, "the current sampled tip is carried over");
}

/// Two runs over one tool preset named `name`, which also names a brush preset of its own: three namesakes.
fn namesakes(name: &str) -> Session {
    let mut s = session();
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(photocraft_paint::BrushPreset {
        name: name.into(),
        brush: photocraft_paint::BrushSettings { size: 90.0, ..Default::default() },
        builtin: false,
        group: String::new(),
        folder: Vec::new(),
        captures: Default::default(),
    });
    s.execute("tool.presets.new", json!({"name": name, "tool": "brush", "options": {"brush": {"size": 12.0}}})).unwrap();
    convert_all(&mut s);
    convert_all(&mut s);
    s
}

/// The groups of the presets called `name`, in library order.
fn groups_of(s: &Session, name: &str) -> Vec<String> {
    s.tools.presets.iter().filter(|p| p.name == name).map(|p| p.group.clone()).collect()
}

#[test]
fn a_name_an_own_or_default_brush_preset_has_is_kept_too() {
    let mut s = namesakes("Twin");
    let second = format!("{CONVERTED_GROUP} 2");
    assert_eq!(groups_of(&s, "Twin"), ["", CONVERTED_GROUP, second.as_str()]);
    let own = s.tools.presets.iter().find(|p| p.name == "Twin").unwrap();
    assert_eq!(own.brush.size, 90.0, "the earlier brush preset stays as it was");

    let factory = s.tools.presets.iter().find(|p| p.builtin).unwrap().clone();
    s.execute("tool.presets.new", json!({"name": factory.name, "tool": "brush"})).unwrap();
    let r = convert_all(&mut s);
    assert!(r["converted"].as_array().unwrap().contains(&json!(factory.name)), "{r}");
    assert!(s.tools.presets.contains(&factory), "the default preset stays");
}

#[test]
fn rename_delete_and_move_act_on_the_addressed_namesake_only() {
    let second = format!("{CONVERTED_GROUP} 2");
    let mut s = namesakes("Twin");
    s.execute("brush.presets.rename", json!({"name": "Twin", "occurrence": 2, "newName": "Last"})).unwrap();
    assert_eq!(groups_of(&s, "Last"), [second.as_str()]);
    assert_eq!(groups_of(&s, "Twin"), ["", CONVERTED_GROUP]);
    let refused = s.execute("brush.presets.rename", json!({"name": "Last", "newName": "twin"}));
    assert!(refused.is_err(), "a rename still refuses a name another preset has");

    let mut s = namesakes("Twin");
    let r = s.execute("brush.presets.move", json!({"name": "Twin", "occurrence": 2, "before": "Twin", "beforeOccurrence": 1})).unwrap();
    assert_eq!((&r["group"], &r["index"], &r["occurrence"]), (&json!(CONVERTED_GROUP), &json!(0), &json!(1)), "{r}");
    assert_eq!(groups_of(&s, "Twin"), ["", CONVERTED_GROUP, CONVERTED_GROUP]);

    for command in ["brush.presets.rename", "brush.presets.move"] {
        for occurrence in [json!(3), json!(-1), json!("first"), json!(u64::MAX)] {
            let before = s.tools.presets.clone();
            let r = s.execute(command, json!({"name": "Twin", "occurrence": occurrence, "newName": "X"}));
            let r = if command == "brush.presets.move" { s.execute(command, json!({"name": "Twin", "occurrence": occurrence})) } else { r };
            assert!(r.is_err(), "{command} refuses occurrence {occurrence}");
            assert_eq!(*s.tools.presets, *before, "{command} {occurrence} changes nothing");
        }
    }
}

/// The current preset and the ones set aside for other tools stay on the preset they were picked from while its
/// namesakes are renamed, moved or go.
#[test]
fn picked_namesakes_follow_library_edits() {
    let second = format!("{CONVERTED_GROUP} 2");
    let mut s = namesakes("Twin");
    s.tools.current_preset = Some("Twin".into());
    s.tools.current_preset_occurrence = 1;
    s.tools.tool_presets = vec![("Eraser".into(), "Twin".into(), 2), ("Pencil".into(), "Twin".into(), 0)];
    s.execute("brush.presets.rename", json!({"name": "Twin", "newName": "Own"})).unwrap();
    let refs = |s: &Session| s.tools.tool_presets.iter().map(|(t, n, i)| format!("{t}:{n}:{i}")).collect::<Vec<_>>();
    assert_eq!(refs(&s), ["Eraser:Twin:1", "Pencil:Own:0"]);
    assert_eq!((s.tools.current_preset.as_deref(), s.tools.current_preset_occurrence), (Some("Twin"), 0));

    s.execute("brush.presets.deleteGroup", json!({"group": CONVERTED_GROUP})).unwrap();
    assert_eq!(groups_of(&s, "Twin"), [second.as_str()]);
    assert_eq!(refs(&s), ["Eraser:Twin:0", "Pencil:Own:0"]);
    assert_eq!(s.tools.current_preset, None, "its preset is gone; the namesake is another preset");
}

#[test]
fn a_restart_and_a_preset_file_keep_every_namesake() {
    let mut s = namesakes("Twin");
    let own = |s: &Session| s.tools.presets.iter().filter(|p| !p.builtin).cloned().collect::<Vec<_>>();
    let saved = own(&s);

    let store = crate::preset_store::MemBackend::default();
    let mut first = crate::session();
    first.attach_preset_store(crate::preset_store::open(Box::new(store.clone())));
    *first.tools.presets = (*s.tools.presets).clone();
    first.brush_presets_changed();
    first.sync_preset_store();
    let mut reopened = crate::session();
    let warnings = reopened.attach_preset_store(crate::preset_store::open(Box::new(store)));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(own(&reopened), saved, "after a restart");

    let file = s.execute("edit.presets.exportImportPresets", json!({"action": "export"})).unwrap();
    let mut target = session();
    for run in ["a first", "a repeated"] {
        target.execute("edit.presets.exportImportPresets", json!({"action": "import", "data": file["data"]})).unwrap();
        assert_eq!(own(&target), saved, "{run} import");
    }
}

fn import(s: &mut Session, file: &Value) {
    s.execute("edit.presets.exportImportPresets", json!({"action": "import", "data": file["data"]})).unwrap();
}

/// Presets named like a default brush join it on import; a backup of the default brush itself, changed in place,
/// still replaces it.
#[test]
fn a_preset_file_replaces_a_default_brush_only_by_its_own_changed_copy() {
    let factory = session().tools.presets.iter().find(|p| p.builtin).unwrap().clone();
    let mut s = session();
    s.execute("tool.presets.new", json!({"name": factory.name, "tool": "brush"})).unwrap();
    convert_all(&mut s);
    convert_all(&mut s);
    let all = (*s.tools.presets).clone();
    let file = s.execute("edit.presets.exportImportPresets", json!({"action": "export"})).unwrap();
    import(&mut s, &file);
    assert_eq!(*s.tools.presets, all, "imported over itself");
    let mut fresh = session();
    import(&mut fresh, &file);
    assert_eq!(*fresh.tools.presets, all, "imported into a new library");

    let changed = std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().find(|p| **p == factory).unwrap();
    (changed.builtin, changed.brush.size) = (false, factory.brush.size + 7.0);
    s.brush_presets_changed();
    let all = (*s.tools.presets).clone();
    let file = s.execute("edit.presets.exportImportPresets", json!({"action": "export"})).unwrap();
    let mut fresh = session();
    import(&mut fresh, &file);
    assert_eq!(*fresh.tools.presets, all, "the changed default takes the default's place");
}

/// A namesake in the file's own group is replaced before one of another group, whatever the order of the file.
#[test]
fn a_preset_file_replaces_the_namesake_of_the_same_group() {
    let mut s = namesakes("Twin");
    let file = s.execute("edit.presets.exportImportPresets", json!({"action": "export"})).unwrap();
    let saved = (*s.tools.presets).clone();
    let lib = std::sync::Arc::make_mut(&mut *s.tools.presets);
    let own = lib.iter().position(|p| p.name == "Twin").unwrap();
    let moved = lib.remove(own);
    lib.push(moved);
    s.brush_presets_changed();
    let before = (*s.tools.presets).clone();
    import(&mut s, &file);
    assert_eq!(*s.tools.presets, before, "each keeps its place and its group");
    assert_eq!(before.len(), saved.len());
}

#[test]
fn an_import_that_moves_the_current_preset_to_another_group_saves_the_brush_again() {
    let mut s = namesakes("Twin");
    let file = s.execute("edit.presets.exportImportPresets", json!({"action": "export"})).unwrap();
    let mut target = session();
    let mut own = s.tools.presets.iter().find(|p| p.name == "Twin").unwrap().clone();
    own.group = "Mine".into();
    std::sync::Arc::make_mut(&mut *target.tools.presets).push(own);
    target.brush_presets_changed();
    target.tools.current_preset = Some("Twin".into());
    let revision = target.tools.brush_rev;
    import(&mut target, &file);
    assert_eq!(target.tools.remembered_preset_entry(), Some((Some(String::new()), 0)), "the preset is in the file's group now");
    assert_ne!(target.tools.brush_rev, revision, "the remembered reference is saved again");
}
