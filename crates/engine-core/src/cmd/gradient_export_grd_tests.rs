//! `gradient.presets.exportGrd` (#17725) and the folder and midpoint side of `gradient.presets.importGrd`.
//! Builds on yoriswind's tests from #20678, ported to the library's subgroups.

use crate::presets::{
    Group, PresetsExt,
    gradients::{GradientPreset, STOP, StopColor},
};
use craft_psd::grd::GrdColor;
use serde_json::json;

use super::EXPORT_GRD;

fn preset(name: &str, folder: &[&str], stops: Vec<(f32, StopColor)>, opacity: Vec<(f32, f32)>) -> GradientPreset {
    GradientPreset {
        name: name.into(),
        folder: folder.iter().map(|part| (*part).into()).collect(),
        stops,
        opacity,
        color_midpoints: Vec::new(),
        opacity_midpoints: Vec::new(),
    }
}

fn plain(name: &str, folder: &[&str]) -> GradientPreset {
    preset(name, folder, vec![(0.0, StopColor::Foreground), (1.0, StopColor::Background)], Vec::new())
}

fn decode(result: &serde_json::Value) -> craft_psd::grd::GrdFile {
    let data = photocraft_paint::tile::b64_decode(result["data"].as_str().unwrap()).unwrap();
    craft_psd::grd::parse_with_folders(&data).unwrap()
}

fn names(file: &craft_psd::grd::GrdFile) -> Vec<&str> {
    file.gradients.iter().map(|gradient| gradient.name.as_str()).collect()
}

#[test]
fn selected_gradient_presets_export_in_library_order_with_folder_paths() {
    let mut session = crate::session();
    let item = |name: &str, gray| {
        preset(name, &[], vec![(0.0, StopColor::Foreground), (0.5, StopColor::Rgb([gray; 3])), (1.0, StopColor::Background)], vec![(0.0, 0.25), (1.0, 1.0)])
    };
    session.presets_mut().gradients =
        vec![Group::new("One", vec![item("Skip", 0.75), item("Keep", 0.25)]), Group::new("Two", vec![item("First", 0.5), item("Second", 0.75)])];
    let result = session.execute(EXPORT_GRD, json!({"groups":["Two"],"presets":["Second","Keep"]})).unwrap();
    assert_eq!(result["count"], 3);
    let decoded = decode(&result);
    assert_eq!(names(&decoded), ["Keep", "First", "Second"]);
    assert_eq!(decoded.folders, [vec!["One"], vec!["Two"], vec!["Two"]]);
    let keep = &decoded.gradients[0];
    assert_eq!(keep.stops[0].color, GrdColor::Foreground);
    assert_eq!(keep.stops[1].color, GrdColor::Rgb([0.25; 3]));
    assert_eq!(keep.stops[2].color, GrdColor::Background);
    assert_eq!(keep.opacity, [(0.0, 0.25, 0.5), (1.0, 1.0, 0.5)]);
}

#[test]
fn a_selected_subgroup_exports_its_presets_and_deeper_folders_but_not_its_siblings() {
    let mut session = crate::session();
    let mut imported = Group::new("Imported", vec![plain("Root", &[])]);
    imported.subgroups = vec![Group::new("Dawn", vec![plain("Dawn preset", &[]), plain("Rose", &["Soft"])]), Group::new("Dawn RGB", vec![plain("Skip", &[])])];
    let mut other = Group::new("Other", Vec::new());
    other.subgroups = vec![Group::new("Dawn", vec![plain("Skip other", &[])])];
    session.presets_mut().gradients = vec![imported, other];

    let params = json!({ "groups": [["Imported", "Dawn"], ["Imported", "Dawn", "Soft"]], "presets": ["Rose"] });
    let decoded = decode(&session.execute(EXPORT_GRD, params).unwrap());
    assert_eq!(names(&decoded), ["Dawn preset", "Rose"]);
    assert_eq!(decoded.folders, [vec!["Imported", "Dawn"], vec!["Imported", "Dawn", "Soft"]]);

    // A whole group: its subgroups first (the order the panel draws them in), then its own presets.
    let decoded = decode(&session.execute(EXPORT_GRD, json!({"groups": ["Imported"]})).unwrap());
    assert_eq!(names(&decoded), ["Dawn preset", "Rose", "Skip", "Root"]);
    assert_eq!(decoded.folders, [vec!["Imported", "Dawn"], vec!["Imported", "Dawn", "Soft"], vec!["Imported", "Dawn RGB"], vec!["Imported"]]);
}

#[test]
fn export_refuses_empty_or_unknown_selections() {
    let mut session = crate::session();
    session.presets_mut().gradients.push(Group::new("Empty", Vec::new()));
    for params in [
        json!({}),
        json!({"groups":[],"presets":[]}),
        json!({"groups":["Empty"]}),
        json!({"groups":["No such group"]}),
        json!({"presets":["No such preset"]}),
        json!({"groups":"not an array"}),
        json!({"groups":[[]]}),
        json!({"groups":[["Basics", 1]]}),
        json!({"groups":[["Basics", " "]]}),
        json!({"groups":[["Basics", "Missing folder"]]}),
    ] {
        assert!(session.execute(EXPORT_GRD, params.clone()).is_err(), "{params}");
    }
}

#[test]
fn export_refuses_invalid_paths_with_a_valid_preset_selected() {
    let mut session = crate::session();
    let name = session.presets().gradients.iter().flat_map(|group| &group.items).next().unwrap().name.clone();
    let selection = json!({"presets": [name]});
    let valid = session.execute(EXPORT_GRD, selection.clone()).unwrap();
    assert_eq!(valid["count"], 1);
    assert!(valid["data"].as_str().is_some_and(|data| !data.is_empty()));
    let mut null_path = selection.clone();
    null_path["path"] = serde_json::Value::Null;
    let null_result = session.execute(EXPORT_GRD, null_path).unwrap();
    assert_eq!(null_result["count"], valid["count"]);
    assert!(null_result["data"].as_str().is_some_and(|data| !data.is_empty()));
    assert!(null_result.get("path").is_none());

    for path in [json!(false), json!(""), json!(" ".repeat(1024))] {
        let mut params = selection.clone();
        params["path"] = path;
        let error = session.execute(EXPORT_GRD, params).unwrap_err();
        assert!(matches!(&error, crate::EngineError::BadParams { cmd, msg } if cmd == EXPORT_GRD && msg == "`path` must be a non-empty string"), "{error}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_export_writes_the_selection_without_a_history_state_or_damaging_an_existing_file() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let before = session.active().unwrap().history.past_len();
    let name = session.presets().gradients.iter().flat_map(|group| &group.items).next().unwrap().name.clone();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("export.grd");
    let path_arg = path.to_str().unwrap();
    let result = session.execute(EXPORT_GRD, json!({"path": path_arg, "presets": [name]})).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(result["bytes"], bytes.len());
    assert_eq!(craft_psd::grd::parse(&bytes).unwrap().len(), 1);
    assert_eq!(session.active().unwrap().history.past_len(), before);

    assert!(session.execute(EXPORT_GRD, json!({"path": path_arg, "groups": ["Missing group"]})).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "an invalid selection leaves the destination intact");

    let blocked = path.join("export.grd");
    assert!(session.execute(EXPORT_GRD, json!({"path": blocked, "presets": [name]})).is_err());
    assert!(!blocked.exists());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn grouped_import_makes_subgroups_and_keeps_deeper_paths_through_preferences_and_reexport() {
    use craft_psd::grd::{GrdGradient, GrdStop, parse, write_with_folders};

    let gradient = |name: &str| GrdGradient {
        name: name.into(),
        stops: vec![
            GrdStop { location: 0.0, midpoint: 0.5, color: GrdColor::Foreground },
            GrdStop { location: 1.0, midpoint: 0.5, color: GrdColor::Background },
        ],
        ..Default::default()
    };
    let mut nested = gradient("A sunset");
    nested.stops[0].midpoint = 0.25;
    nested.stops[1].midpoint = 0.7;
    nested.opacity = vec![(0.0, 1.0, 0.35), (1.0, 1.0, 0.8)];
    let source = [gradient("A chart"), nested, gradient("A foreground")];
    let folders = vec![vec!["Labels".into()], vec!["Sky".into(), "Dawn".into()], vec![]];
    let bytes = write_with_folders(&source, &folders).unwrap();

    // The chart and the foreground have no opacity stops: the file carries two opaque ones (an empty list makes
    // the reference application refuse the whole file); the sunset keeps its own midpoints.
    let opaque = [(0.0, 1.0, 0.5), (1.0, 1.0, 0.5)];
    let mut expected = source.clone();
    expected[0].opacity = opaque.to_vec();
    expected[2].opacity = opaque.to_vec();
    assert_eq!(parse(&bytes).unwrap(), expected);

    let mut session = crate::session();
    let data = photocraft_paint::tile::b64_encode(&bytes);
    let imported = session.execute("gradient.presets.importGrd", json!({"data": data, "group": "Imported"})).unwrap();
    assert_eq!(imported["count"], 3);
    let mut reopened = crate::session();
    reopened.load_presets_json(session.presets().to_json(&session));
    let group = reopened.presets().gradients.iter().find(|g| g.name == "Imported").unwrap();
    // One group named for the import, holding the file's top folders as subgroups.
    assert_eq!(group.items.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["A foreground"]);
    let subs: Vec<_> =
        group.subgroups.iter().map(|g| (g.name.as_str(), g.items.iter().map(|p| (p.name.as_str(), p.folder.clone())).collect::<Vec<_>>())).collect();
    assert_eq!(subs, [("Labels", vec![("A chart", vec![])]), ("Sky", vec![("A sunset", vec!["Dawn".to_string()])])]);

    let decoded = decode(&reopened.execute(EXPORT_GRD, json!({"groups": ["Imported"]})).unwrap());
    assert_eq!(decoded.gradients, expected);
    let paths: Vec<Vec<String>> = folders.into_iter().map(|path| std::iter::once("Imported".into()).chain(path).collect()).collect();
    assert_eq!(decoded.folders, paths);
}

#[test]
fn exporting_all_default_gradients_and_importing_them_again_keeps_names_stops_and_groups() {
    let mut source = crate::session();
    let defaults = source.presets().gradients.clone();
    let groups: Vec<_> = defaults.iter().map(|group| group.name.as_str()).collect();
    let expected: Vec<_> = defaults.iter().flat_map(|group| group.all_items().into_iter().map(move |preset| (group.name.as_str(), preset))).collect();
    assert!(!expected.is_empty());

    let exported = source.execute(EXPORT_GRD, json!({ "groups": groups })).unwrap();
    assert_eq!(exported["count"], expected.len());
    let data = exported["data"].as_str().unwrap();
    let decoded = decode(&exported);
    assert_eq!(decoded.gradients.len(), expected.len());
    for gradient in &decoded.gradients {
        assert!(gradient.stops.iter().all(|stop| stop.midpoint == 0.5), "{}", gradient.name);
        assert!(!gradient.opacity.is_empty(), "{} has no opacity stops", gradient.name);
        assert!(gradient.opacity.iter().all(|stop| stop.2 == 0.5), "{}", gradient.name);
    }

    // With no presets in the library the import keeps the original names.
    let mut reopened = crate::session();
    reopened.presets_mut().gradients.clear();
    let imported = reopened.execute("gradient.presets.importGrd", json!({ "data": data, "group": "Defaults" })).unwrap();
    assert_eq!(imported["count"], expected.len());
    let library = &reopened.presets().gradients;
    assert_eq!(library.len(), 1);
    assert_eq!(library[0].name, "Defaults");
    assert!(library[0].items.is_empty());
    assert_eq!(library[0].subgroups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), groups);
    let actual: Vec<_> = library[0].subgroups.iter().flat_map(|sub| sub.items.iter().map(move |preset| (sub.name.as_str(), preset))).collect();
    assert_eq!(actual.len(), expected.len());
    // GRD stores stop positions as integers from 0 through 4096.
    let position_matches = |original: f32, round_tripped: f32| (original - round_tripped).abs() <= 0.5 / 4096.0 + f32::EPSILON;
    for ((group, original), (sub, actual)) in expected.into_iter().zip(actual) {
        assert_eq!(actual.name, original.name);
        assert_eq!(sub, group, "{}", actual.name);
        assert_eq!(actual.stops.len(), original.stops.len(), "{}", actual.name);
        for (&(original_pos, original_color), &(actual_pos, actual_color)) in original.stops.iter().zip(&actual.stops) {
            assert!(position_matches(original_pos, actual_pos), "{}", actual.name);
            assert_eq!(actual_color, original_color, "{}", actual.name);
        }
        assert_eq!(actual.opacity.len(), original.opacity.len(), "{}", actual.name);
        for (&(original_pos, original_opacity), &(actual_pos, actual_opacity)) in original.opacity.iter().zip(&actual.opacity) {
            assert!(position_matches(original_pos, actual_pos), "{}", actual.name);
            assert_eq!(actual_opacity, original_opacity, "{}", actual.name);
        }
    }
}

#[test]
fn a_truncated_grd_hierarchy_warns_and_keeps_the_flat_presets() {
    use craft_psd::grd::{GrdGradient, GrdStop, write};

    let gradient = GrdGradient {
        name: "GRD hierarchy fallback sample".into(),
        stops: vec![
            GrdStop { location: 0.0, midpoint: 0.5, color: GrdColor::Foreground },
            GrdStop { location: 1.0, midpoint: 0.5, color: GrdColor::Background },
        ],
        ..Default::default()
    };
    let flat = write(&[gradient]);
    let mut damaged = flat.clone();
    damaged.extend_from_slice(b"8BIMphry");
    damaged.extend_from_slice(&1u32.to_be_bytes());

    let import = |bytes: &[u8]| {
        let mut session = crate::session();
        let result = session.execute("gradient.presets.importGrd", json!({ "data": photocraft_paint::tile::b64_encode(bytes), "group": "Fallback" })).unwrap();
        let group = session.presets().gradients.iter().find(|group| group.name == "Fallback").unwrap().clone();
        (result, group)
    };
    let (flat_result, flat_group) = import(&flat);
    let (damaged_result, damaged_group) = import(&damaged);
    assert_eq!(flat_result["warnings"], json!([]));
    assert_eq!(damaged_result["count"], 1);
    let warnings = damaged_result["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].as_str().unwrap().contains("folder information"));
    assert_eq!(damaged_group, flat_group);
    assert!(damaged_group.subgroups.is_empty());
}

#[test]
fn imported_color_and_opacity_midpoints_survive_preferences_and_reexport() {
    use craft_psd::grd::{GrdGradient, GrdStop, write};

    let original = GrdGradient {
        name: "Off-center ramp".into(),
        stops: vec![
            GrdStop { location: 0.0, midpoint: 0.25, color: GrdColor::Foreground },
            GrdStop { location: 1.0, midpoint: 0.7, color: GrdColor::Background },
        ],
        opacity: vec![(0.0, 1.0, 0.35), (1.0, 1.0, 0.8)],
        ..Default::default()
    };
    let mut source = crate::session();
    let data = photocraft_paint::tile::b64_encode(&write(std::slice::from_ref(&original)));
    let imported = source.execute("gradient.presets.importGrd", json!({"data": data, "group": "Midpoints"})).unwrap();
    assert_eq!(imported["count"], 1);
    assert!(imported["warnings"][0].as_str().unwrap().contains("preserved for export"));

    let mut reopened = crate::session();
    reopened.load_presets_json(source.presets().to_json(&source));
    let decoded = decode(&reopened.execute(EXPORT_GRD, json!({"groups": ["Midpoints"]})).unwrap());
    assert_eq!(decoded.gradients, [original]);
}

#[test]
fn older_gradient_json_still_loads_a_top_level_preset() {
    let preset: GradientPreset = serde_json::from_value(json!({
        "name":"Old gradient",
        "stops":[[0.0,"foreground"],[1.0,"background"]]
    }))
    .unwrap();
    assert!(preset.folder.is_empty());
    assert!(preset.color_midpoints.is_empty());
    assert!(preset.opacity_midpoints.is_empty());
    assert!(serde_json::to_value(preset).unwrap().get("folder").is_none());
}

// ------------------------------------------------------------------ editing keeps imported midpoints (#20678)

fn imported_gradient() -> GradientPreset {
    let mut gradient = GradientPreset::new("Imported", &["#aa0000", "#00bb00", "#0000cc"]);
    gradient.opacity = vec![(0.0, 0.25), (0.5, 0.625), (1.0, 1.0)];
    gradient.color_midpoints = vec![0.25, 0.75, 0.5];
    gradient.opacity_midpoints = vec![0.375, 0.625, 0.5];
    gradient
}

#[test]
fn individual_stop_edits_keep_imported_midpoints_until_their_stop_layout_changes() {
    let imported = imported_gradient();
    let mut session = crate::session();
    for (kind, value, is_color) in [
        ("color", json!({"action": "color", "kind": "color", "index": 1, "color": "#6699cc"}), true),
        ("opacity", json!({"action": "opacity", "kind": "opacity", "index": 1, "opacity": 50}), false),
    ] {
        session.presets_mut().gradient = imported.clone();
        session.execute(STOP, json!({"action": "move", "kind": kind, "index": 1, "location": 0.5})).unwrap();
        assert_eq!(session.presets().gradient, imported, "{kind}");
        session.execute(STOP, value).unwrap();
        let edited = &session.presets().gradient;
        assert_ne!(edited, &imported);
        assert_eq!(edited.color_midpoints, imported.color_midpoints);
        assert_eq!(edited.opacity_midpoints, imported.opacity_midpoints);

        for changed in [
            json!({"action": "move", "kind": kind, "index": 1, "location": 0.75}),
            json!({"action": "add", "kind": kind, "location": 0.75}),
            json!({"action": "delete", "kind": kind, "index": 1}),
        ] {
            session.presets_mut().gradient = imported.clone();
            session.execute(STOP, changed).unwrap();
            let edited = &session.presets().gradient;
            if is_color {
                assert!(edited.color_midpoints.is_empty());
                assert_eq!(edited.opacity_midpoints, imported.opacity_midpoints);
            } else {
                assert!(edited.opacity_midpoints.is_empty());
                assert_eq!(edited.color_midpoints, imported.color_midpoints);
            }
        }
    }

    let mut opaque = imported.clone();
    opaque.opacity.iter_mut().for_each(|stop| stop.1 = 1.0);
    session.presets_mut().gradient = opaque.clone();
    session.execute(STOP, json!({"action": "move", "kind": "opacity", "index": 1, "location": 0.5})).unwrap();
    assert_eq!(session.presets().gradient, opaque);

    let mut partly_transparent = opaque.clone();
    partly_transparent.opacity[1].1 = 0.625;
    let make_opaque = json!({"action": "opacity", "kind": "opacity", "index": 1, "opacity": 100});
    session.presets_mut().gradient = partly_transparent.clone();
    session.execute(STOP, make_opaque.clone()).unwrap();
    assert_eq!(session.presets().gradient, opaque, "a value edit keeps explicit imported stops and their midpoints");

    let mut collapsed = opaque.clone();
    collapsed.opacity.clear();
    collapsed.opacity_midpoints.clear();
    partly_transparent.opacity_midpoints.clear();
    session.presets_mut().gradient = partly_transparent;
    session.execute(STOP, make_opaque).unwrap();
    assert_eq!(session.presets().gradient, collapsed, "ordinary fully opaque stops collapse");

    session.presets_mut().gradient = opaque;
    session.execute(STOP, json!({"action": "move", "kind": "opacity", "index": 1, "location": 0.75})).unwrap();
    assert_eq!(session.presets().gradient, collapsed, "changing stop positions discards their midpoint mapping");
}

#[test]
fn editor_set_keeps_midpoints_for_each_unchanged_sorted_stop_layout() {
    let mut session = crate::session();
    let mut imported = imported_gradient();
    imported.stops.insert(2, (0.5, imported.stops[0].1));
    imported.color_midpoints.insert(2, 0.375);
    for (color_location, opacity_location, keep_color, keep_opacity) in [(0.5, 0.5, true, true), (0.75, 0.5, false, true), (0.5, 0.75, true, false)] {
        session.presets_mut().gradient = imported.clone();
        let result = session
            .execute(
                STOP,
                json!({
                    "action": "set",
                    "stops": [[1.0, "#0000cc"], [0.0, "#aa0000"], [0.5, "#6699cc"], [color_location, "#cc8844"]],
                    "transparency": [[1.0, 100], [0.0, 25], [opacity_location, 50]]
                }),
            )
            .unwrap();
        assert_eq!(result["current"]["stops"][1], json!([0.5, "#6699cc"]));
        assert_eq!(result["current"]["stops"][2], json!([color_location, "#cc8844"]));
        assert_eq!(result["current"]["transparency"][1][1], 50.0);
        let edited = &session.presets().gradient;
        assert_eq!(edited.color_midpoints.as_slice(), if keep_color { imported.color_midpoints.as_slice() } else { &[] });
        assert_eq!(edited.opacity_midpoints.as_slice(), if keep_opacity { imported.opacity_midpoints.as_slice() } else { &[] });
    }
}

#[test]
fn editor_set_keeps_hidden_opaque_opacity_stops_and_midpoints() {
    let mut session = crate::session();
    let mut imported = imported_gradient();
    imported.opacity.iter_mut().for_each(|stop| stop.1 = 1.0);
    session.presets_mut().gradient = imported.clone();
    let stops = json!({
        "action": "set",
        "stops": [[0.0, "#112233"], [0.5, "#445566"], [1.0, "#778899"]],
        "transparency": [[0.0, 100], [0.5, 100], [1.0, 100]]
    });
    session.execute(STOP, stops).unwrap();
    let edited = &session.presets().gradient;
    assert_eq!(edited.opacity, imported.opacity);
    assert_eq!(edited.opacity_midpoints, imported.opacity_midpoints);
}

#[test]
fn qualified_rows_select_edit_and_export_only_the_named_subgroup() {
    let mut session = crate::session();
    let mut first = Group::new("First", vec![plain("Shared", &[])]);
    first.subgroups = vec![Group::new("Legacy", vec![plain("Shared", &[])])];
    let mut second = Group::new("Second", Vec::new());
    second.subgroups = vec![Group::new("Legacy", vec![plain("Shared", &[])])];
    session.presets_mut().gradients = vec![first, second];
    let path = json!(["Second", "Legacy", "Shared"]);
    let params = json!({"preset": "Shared", "presetPath": path, "applyToLayer": false});
    session.execute("gradient.presets.select", params).unwrap();
    let exported = decode(&session.execute(EXPORT_GRD, json!({"presets": [path]})).unwrap());
    assert_eq!(names(&exported), ["Shared"]);
    assert_eq!(exported.folders, [vec!["Second", "Legacy"]]);
    session.execute("gradient.presets.edit", json!({"action": "rename", "preset": "Shared", "presetPath": path, "name": "Renamed"})).unwrap();
    session.execute("gradient.presets.edit", json!({"action": "delete", "preset": "Renamed", "presetPath": ["Second", "Legacy", "Renamed"]})).unwrap();
    let groups = &session.presets().gradients;
    assert_eq!(groups[0].items[0].name, "Shared");
    assert_eq!(groups[0].subgroups[0].items[0].name, "Shared");
    assert!(groups[1].subgroups[0].items.is_empty());
    assert!(session.execute("gradient.presets.select", json!({"preset": "Shared", "presetPath": path})).is_err());
}

#[test]
fn repeated_paths_and_mixed_names_consume_each_selector_once() {
    let mut session = crate::session();
    let mut first = Group::new("Legacy Gradients", vec![plain("Shared", &[])]);
    first.subgroups = vec![Group::new("Spectrums", vec![plain("Shared", &[])])];
    let second = first.clone();
    session.presets_mut().gradients = vec![first, second];

    let path = json!(["Legacy Gradients", "Spectrums", "Shared"]);
    for selectors in [json!([path, path]), json!(["Shared", path])] {
        let result = session.execute(EXPORT_GRD, json!({"presets": selectors})).unwrap();
        assert_eq!(result["count"], 1);
        assert_eq!(decode(&result).folders, [vec!["Legacy Gradients", "Spectrums"]]);
    }
    // A distinct top-level selector still includes its item alongside the legacy first match.
    let result = session.execute(EXPORT_GRD, json!({"presets": ["Shared", ["Shared"]]})).unwrap();
    assert_eq!(result["count"], 2);
    assert_eq!(decode(&result).folders, [vec!["Legacy Gradients", "Spectrums"], vec!["Legacy Gradients"]]);
}

#[test]
fn a_bare_top_level_path_exports_only_the_first_top_level_match() {
    let mut session = crate::session();
    let mut first = Group::new("First", vec![plain("Shared", &[])]);
    first.subgroups = vec![Group::new("Nested", vec![plain("Shared", &[])])];
    session.presets_mut().gradients = vec![first, Group::new("Second", vec![plain("Shared", &[])])];
    let result = session.execute(EXPORT_GRD, json!({"presets": [["Shared"]]})).unwrap();
    assert_eq!(result["count"], 1);
    assert_eq!(decode(&result).folders, [vec!["First"]]);
}

#[test]
fn a_group_qualified_top_level_path_exports_only_that_groups_preset() {
    let mut session = crate::session();
    let mut first =
        Group::new("First", vec![preset("Shared", &[], vec![(0.0, StopColor::Rgb([1.0, 0.0, 0.0])), (1.0, StopColor::Rgb([1.0, 1.0, 1.0]))], Vec::new())]);
    first.subgroups = vec![Group::new("Nested", vec![plain("Shared", &[])])];
    let second =
        Group::new("Second", vec![preset("Shared", &[], vec![(0.0, StopColor::Rgb([0.0, 0.0, 1.0])), (1.0, StopColor::Rgb([0.0, 1.0, 0.0]))], Vec::new())]);
    session.presets_mut().gradients = vec![first, second];

    let result = session.execute(EXPORT_GRD, json!({"presets": [["Second", "Shared"]]})).unwrap();
    assert_eq!(result["count"], 1);
    let decoded = decode(&result);
    assert_eq!(names(&decoded), ["Shared"]);
    assert_eq!(decoded.folders, [vec!["Second"]]);
    assert_eq!(decoded.gradients[0].stops[0].color, GrdColor::Rgb([0.0, 0.0, 1.0]));
    assert_eq!(decoded.gradients[0].stops[1].color, GrdColor::Rgb([0.0, 1.0, 0.0]));

    // Combining a bare top-level selector and a group-qualified selector for the first group consumes both once.
    let combined = session.execute(EXPORT_GRD, json!({"presets": [["Shared"], ["First", "Shared"]]})).unwrap();
    assert_eq!(combined["count"], 1);
    assert_eq!(decode(&combined).folders, [vec!["First"]]);

    // A group-qualified path for a group that lacks that top-level preset fails cleanly.
    assert!(session.execute(EXPORT_GRD, json!({"presets": [["Missing", "Shared"]]})).is_err());
    assert!(session.execute(EXPORT_GRD, json!({"presets": [["Nested", "Shared"]]})).is_err());
}

#[test]
fn moving_a_legacy_gradient_cannot_create_an_ambiguous_top_level_row() {
    let mut session = crate::session();
    let mut legacy = Group::new("Legacy", Vec::new());
    legacy.subgroups = vec![Group::new("Metals", vec![plain("Shared", &[]), plain("Unique", &[])])];
    session.presets_mut().gradients = vec![Group::new("First", vec![plain("Shared", &[])]), Group::new("Second", vec![]), legacy];
    let before = session.presets().gradients.clone();
    let result = session.execute("gradient.presets.edit", json!({"action": "move", "preset": "Shared", "group": "Metals", "to": "Second"}));
    let error = result.unwrap_err().to_string();
    assert!(error.contains("a top-level gradient named \"Shared\" already exists"), "{error}");
    assert_eq!(session.presets().gradients, before);
    let exported = session.execute(EXPORT_GRD, json!({"presets": [["Shared"]]})).unwrap();
    assert_eq!(exported["count"], 1);
    assert_eq!(decode(&exported).folders, [vec!["First"]]);
    session.execute("gradient.presets.edit", json!({"action": "move", "preset": "Unique", "group": "Metals", "to": "Fresh"})).unwrap();
    assert!(session.presets().gradients.iter().any(|group| group.name == "Fresh" && group.items.first().is_some_and(|item| item.name == "Unique")));
}
