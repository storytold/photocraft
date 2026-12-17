use crate::presets::{
    Group, PresetsExt,
    gradients::{GradientPreset, StopColor},
};
use craft_psd::grd::GrdColor;
use serde_json::json;

use super::EXPORT_GRD;

#[test]
fn selected_gradient_presets_export_in_library_order_with_folder_paths() {
    let mut session = crate::session();
    let item = |name: &str, gray| GradientPreset {
        name: name.into(),
        folder: Vec::new(),
        stops: vec![(0.0, StopColor::Foreground), (0.5, StopColor::Rgb([gray; 3])), (1.0, StopColor::Background)],
        opacity: vec![(0.0, 0.25), (1.0, 1.0)],
        color_midpoints: Vec::new(),
        opacity_midpoints: Vec::new(),
    };
    session.presets_mut().gradients =
        vec![Group::new("One", vec![item("Skip", 0.75), item("Keep", 0.25)]), Group::new("Two", vec![item("First", 0.5), item("Second", 0.75)])];
    let result = session.execute(EXPORT_GRD, json!({"groups":["Two"],"presets":["Second","Keep"]})).unwrap();
    assert_eq!(result["count"], 3);
    let data = photocraft_paint::tile::b64_decode(result["data"].as_str().unwrap()).unwrap();
    let decoded = craft_psd::grd::parse_with_folders(&data).unwrap();
    let names: Vec<_> = decoded.gradients.iter().map(|gradient| gradient.name.as_str()).collect();
    assert_eq!(names, ["Keep", "First", "Second"]);
    let folders = vec![vec![String::from("One")], vec![String::from("Two")], vec![String::from("Two")]];
    assert_eq!(decoded.folders, folders);
    let keep = &decoded.gradients[0];
    assert_eq!(keep.stops[0].color, GrdColor::Foreground);
    assert_eq!(keep.stops[1].color, GrdColor::Rgb([0.25; 3]));
    assert_eq!(keep.stops[2].color, GrdColor::Background);
    assert_eq!(keep.opacity, [(0.0, 0.25, 0.5), (1.0, 1.0, 0.5)]);
}

#[test]
fn selected_nested_gradient_groups_exclude_sibling_folders_and_deduplicate_presets() {
    let mut session = crate::session();
    let item = |name: &str, path: &[&str]| GradientPreset {
        name: name.into(),
        folder: path.iter().map(|part| (*part).into()).collect(),
        stops: vec![(0.0, StopColor::Foreground), (1.0, StopColor::Background)],
        opacity: Vec::new(),
        color_midpoints: Vec::new(),
        opacity_midpoints: Vec::new(),
    };
    session.presets_mut().gradients = vec![
        Group::new("Imported", vec![item("Root", &[]), item("Dawn preset", &["Dawn"]), item("Rose", &["Dawn", "Soft"]), item("Skip", &["Dawn RGB"])]),
        Group::new("Other", vec![item("Skip other", &["Dawn"])]),
    ];
    let params = json!({ "groups": [["Imported", "Dawn"], ["Imported", "Dawn", "Soft"]], "presets": ["Rose"] });
    let result = session.execute(EXPORT_GRD, params).unwrap();
    assert_eq!(result["count"], 2);
    let data = photocraft_paint::tile::b64_decode(result["data"].as_str().unwrap()).unwrap();
    let decoded = craft_psd::grd::parse_with_folders(&data).unwrap();
    let names: Vec<_> = decoded.gradients.iter().map(|gradient| gradient.name.as_str()).collect();
    assert_eq!(names, ["Dawn preset", "Rose"]);
    assert_eq!(decoded.folders, [vec!["Imported", "Dawn"], vec!["Imported", "Dawn", "Soft"]]);
}

#[test]
fn export_refuses_empty_or_unknown_selections() {
    let mut session = crate::session();
    for params in [
        json!({}),
        json!({"groups":[],"presets":[]}),
        json!({"groups":["No such group"]}),
        json!({"presets":["No such preset"]}),
        json!({"groups":"not an array"}),
        json!({"groups":[[]]}),
        json!({"groups":[["Default", 1]]}),
        json!({"groups":[["Default", " "]]}),
        json!({"groups":[["Default", "Missing folder"]]}),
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

    // The overlong whitespace name cannot be created as a file if validation regresses.
    for path in [json!(false), json!(""), json!(" ".repeat(1024))] {
        let mut params = selection.clone();
        params["path"] = path;
        let error = session.execute(EXPORT_GRD, params).unwrap_err();
        assert!(matches!(&error, crate::EngineError::BadParams { cmd, msg } if cmd == EXPORT_GRD && msg == "`path` must be a non-empty string"), "{error}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_export_writes_the_valid_selection_without_changing_history_or_damaging_an_existing_file() {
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
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "invalid selection leaves the destination intact");

    let blocked = path.join("export.grd");
    assert!(session.execute(EXPORT_GRD, json!({"path": blocked, "presets": [name]})).is_err());
    assert!(!blocked.exists());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn grouped_import_keeps_nested_paths_through_preferences_and_reexport() {
    use craft_psd::grd::{GrdGradient, GrdStop, parse, parse_with_folders, write_with_folders};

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

    // The chart and the foreground have no opacity stops in the source. GRD needs opaque
    // endpoints on the wire, while the sunset keeps its explicitly authored midpoints.
    let opaque = [(0.0, 1.0, 0.5), (1.0, 1.0, 0.5)];
    let mut expected = source.clone();
    expected[0].opacity = opaque.to_vec();
    expected[2].opacity = opaque.to_vec();
    assert_eq!(parse(&bytes).unwrap(), expected);
    let mut session = crate::session();
    let imported = session
        .execute(
            "gradient.presets.importGrd",
            json!({
                "data": photocraft_paint::tile::b64_encode(&bytes),
                "group": "Imported"
            }),
        )
        .unwrap();
    assert_eq!(imported["count"], 3);
    let saved = session.presets().to_json(&session);
    let mut reopened = crate::session();
    reopened.load_presets_json(saved);
    let group = reopened.presets().gradients.iter().find(|g| g.name == "Imported").unwrap();
    assert_eq!(group.items.len(), folders.len());
    for (preset, path) in group.items.iter().zip(&folders) {
        assert_eq!(&preset.folder, path);
    }
    let exported = reopened.execute(EXPORT_GRD, json!({"groups": ["Imported"]})).unwrap();
    let bytes = photocraft_paint::tile::b64_decode(exported["data"].as_str().unwrap()).unwrap();
    let decoded = parse_with_folders(&bytes).unwrap();
    assert_eq!(decoded.gradients, expected);
    let paths: Vec<Vec<String>> = folders.into_iter().map(|path| std::iter::once("Imported".into()).chain(path).collect()).collect();
    assert_eq!(decoded.folders, paths);
}

#[test]
fn exporting_all_default_gradients_round_trips_the_photo_library() {
    let mut source = crate::session();
    let defaults = source.presets().gradients.clone();
    let groups: Vec<_> = defaults.iter().map(|group| group.name.as_str()).collect();
    let expected = defaults.iter().flat_map(|group| group.items.iter().map(move |preset| (group, preset)));
    let count = expected.clone().count();
    assert!(count > 0);

    let exported = source.execute(EXPORT_GRD, json!({ "groups": groups })).unwrap();
    assert_eq!(exported["count"], count);
    let data = exported["data"].as_str().unwrap();
    let bytes = photocraft_paint::tile::b64_decode(data).unwrap();
    let decoded = craft_psd::grd::parse_with_folders(&bytes).unwrap();
    assert_eq!(decoded.gradients.len(), count);
    for gradient in &decoded.gradients {
        assert!(gradient.stops.iter().all(|stop| stop.midpoint == 0.5), "{}", gradient.name);
        assert!(gradient.opacity.iter().all(|stop| stop.2 == 0.5), "{}", gradient.name);
    }

    // With no existing presets the import can retain the original names.
    let mut reopened = crate::session();
    reopened.presets_mut().gradients.clear();
    let imported = reopened.execute("gradient.presets.importGrd", json!({ "data": data, "group": "Defaults" })).unwrap();
    assert_eq!(imported["count"], count);
    let library = &reopened.presets().gradients;
    assert_eq!(library.len(), 1);
    assert_eq!(library[0].name, "Defaults");
    assert_eq!(library[0].items.len(), count);
    // GRD stores stop positions as integers from 0 through 4096.
    let position_matches = |original: f32, round_tripped: f32| (original - round_tripped).abs() <= 0.5 / 4096.0 + f32::EPSILON;
    for ((group, original), actual) in expected.zip(&library[0].items) {
        assert_eq!(actual.name, original.name);
        let path: Vec<_> = std::iter::once(&group.name).chain(&original.folder).cloned().collect();
        assert_eq!(actual.folder, path, "{}", actual.name);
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
fn a_truncated_grd_hierarchy_warns_and_retains_the_flat_presets() {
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
        let items = session.presets().gradients.iter().find(|group| group.name == "Fallback").unwrap().items.clone();
        (result, items)
    };
    let (flat_result, flat_items) = import(&flat);
    let (damaged_result, damaged_items) = import(&damaged);
    assert_eq!(flat_result["warnings"], json!([]));
    assert_eq!(damaged_result["count"], 1);
    let warnings = damaged_result["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].as_str().unwrap().contains("folder information"));
    assert_eq!(damaged_items, flat_items);
    assert!(damaged_items[0].folder.is_empty());
}

#[test]
fn imported_color_and_opacity_midpoints_survive_preferences_and_reexport() {
    use craft_psd::grd::{GrdGradient, GrdStop, parse_with_folders, write};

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
    let result = reopened.execute(EXPORT_GRD, json!({"groups": ["Midpoints"]})).unwrap();
    let bytes = photocraft_paint::tile::b64_decode(result["data"].as_str().unwrap()).unwrap();
    let decoded = parse_with_folders(&bytes).unwrap();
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
