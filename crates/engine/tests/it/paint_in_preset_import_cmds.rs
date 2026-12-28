//! Tests that run paint commands, moved from the engine-core `preset_import_cmds` tests: 5 test(s).

use craft_psd::abr::{AbrSample, LegacyBrush, LegacyTip, write_v6, write_v12};
use photocraft_engine::Session;
use serde_json::json;

use craft_psd::descriptor::{Descriptor, UnicodeString, Value as DV};

fn abr_v2() -> Vec<u8> {
    let tip = AbrSample { id: String::new(), width: 6, height: 4, depth: 8, data: vec![255; 24] };
    write_v12(
        2,
        &[
            LegacyBrush { name: "Hard Round".into(), spacing: 25, anti_alias: true, tip: LegacyTip::Sampled(tip) },
            LegacyBrush {
                name: String::new(),
                spacing: 10,
                anti_alias: true,
                tip: LegacyTip::Computed { diameter: 9, hardness: 100, angle: 0, roundness: 100 },
            },
        ],
        true,
    )
    .unwrap()
}

#[test]
fn import_adds_a_group_and_paints() {
    let mut s = Session::new();
    let before = s.tools.presets.len();
    let data = photocraft_paint::tile::b64_encode(&abr_v2());
    let r = s.execute("brush.presets.importAbr", json!({"data": data, "group": "Legacy", "select": true})).unwrap();
    assert_eq!(r["count"], 2);
    // The name clashing with the built-in Hard Round is made unique.
    assert_eq!(r["imported"], json!(["Hard Round 2", "9 px Round"]));
    assert_eq!(s.tools.presets.len(), before + 2);
    assert!(s.tools.presets.iter().filter(|p| p.group == "Legacy").all(|p| !p.builtin));
    assert!(matches!(*s.tools.brush.tip, photocraft_paint::TipShape::Sampled(_)));
    // Re-import with `replace` replaces the group.
    s.execute("brush.presets.importAbr", json!({"data": data, "group": "Legacy", "replace": true})).unwrap();
    assert_eq!(s.tools.presets.len(), before + 2);
    // Imported presets paint.
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("paint.stroke", json!({"points": [[5, 30], [60, 30]], "preset": "9 px Round"})).unwrap();
    // From a file on disk, the group defaults to the file name.
    let dir = std::env::temp_dir().join(format!("pc-abr-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("My Set.abr");
    let preset = Descriptor::new("brushPreset")
        .with("Nm  ", DV::Text(UnicodeString::new_nul("Speckle")))
        .with("Brsh", DV::Descriptor(Descriptor::new("sampledBrush").with("sampledData", DV::Text(UnicodeString::new_nul("$s")))));
    let tip = AbrSample { id: "$s".into(), width: 5, height: 5, depth: 16, data: vec![0x80; 50] };
    std::fs::write(&path, write_v6(2, &[tip], &[], &[preset], true).unwrap()).unwrap();
    let r = s.execute("brush.presets.importAbr", json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!((r["group"].as_str(), r["imported"][0].as_str(), r["version"].as_u64()), (Some("My Set"), Some("Speckle"), Some(6)));
    std::fs::remove_dir_all(&dir).ok();
}

/// #10433 review: a selected import becomes the current preset, so an unnamed Update Brush
/// targets it, including after a `replace` re-import dropped the group the old current preset was in.
#[test]
fn a_selected_import_is_the_current_preset() {
    let mut s = Session::new();
    let data = photocraft_paint::tile::b64_encode(&abr_v2());
    s.execute("brush.presets.importAbr", json!({"data": data, "group": "Legacy", "select": true})).unwrap();
    assert_eq!(s.tools.current_preset.as_deref(), Some("Hard Round 2"));
    s.execute("brush.presets.importAbr", json!({"data": data, "group": "Legacy", "select": true, "replace": true})).unwrap();
    assert_eq!(s.tools.current_preset.as_deref(), Some("Hard Round 2"), "the replacement, not None");
    s.execute("brush.presets.update", json!({})).unwrap();
}

/// #10433 review: re-importing a file with `replace` drops its group, so another tool's saved
/// reference to one of the old presets is dropped before the new presets (with the same names)
/// arrive; Update Brush on that tool can't then overwrite the re-imported preset.
#[test]
fn a_replaced_groups_presets_are_forgotten_by_other_tools() {
    let mut s = Session::new();
    let data = photocraft_paint::tile::b64_encode(&abr_v2());
    s.execute("brush.presets.importAbr", json!({"data": data, "group": "Legacy"})).unwrap();
    s.tools.tool_presets = vec![("Eraser".into(), "9 px Round".into(), 0), ("Pencil".into(), "Hard Round".into(), 0)];
    s.execute("brush.presets.importAbr", json!({"data": data, "group": "Legacy", "replace": true})).unwrap();
    assert!(photocraft_paint::presets::find(&s.tools.presets, "9 px Round").is_some(), "re-imported under the same name");
    let refs: Vec<_> = s.tools.tool_presets.iter().map(|(t, n, _)| format!("{t}:{n}")).collect();
    assert_eq!(refs, ["Pencil:Hard Round"], "the built-in Hard Round stays; the replaced 9 px Round is forgotten");
}

/// A version 1 brush with a computed tip and no name is named after its tip ("9 px Round"). The
/// import used to number each repeated name by searching the preset names once for every number
/// it tried, so importing 10,000 such brushes took minutes. The test fails when the import takes
/// more than 20 seconds.
#[test]
fn repeated_brush_names_are_numbered_in_linear_time() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = Session::new();
        s.execute("brush.presets.save", json!({"name": "9 PX ROUND 3"})).unwrap();
        let round = LegacyBrush {
            name: String::new(),
            spacing: 25,
            anti_alias: true,
            tip: LegacyTip::Computed { diameter: 9, hardness: 100, angle: 0, roundness: 100 },
        };
        let data = photocraft_paint::tile::b64_encode(&write_v12(1, &vec![round; 10_000], false).unwrap());
        let r = s.execute("brush.presets.importAbr", json!({"data": data})).unwrap();
        let names: Vec<String> = r["imported"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        let _ = tx.send(names);
    });
    let names = match rx.recv_timeout(std::time::Duration::from_secs(20)) {
        Ok(names) => names,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("importing the brushes did not finish"),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("the import thread panicked"),
    };
    // Numbering starts at 2 and skips the number a preset already uses, in any letter case.
    assert_eq!(names[..4], ["9 px Round", "9 px Round 2", "9 px Round 4", "9 px Round 5"]);
    assert_eq!(names.last(), Some(&format!("9 px Round {}", names.len() + 1)));
    assert_eq!(names.iter().collect::<std::collections::HashSet<_>>().len(), names.len());
}

#[test]
fn repeated_brush_names_take_the_first_free_number() {
    let mut s = Session::new();
    s.execute("brush.presets.save", json!({"name": "speckle 3"})).unwrap();
    let tip = AbrSample { id: String::new(), width: 6, height: 4, depth: 8, data: vec![255; 24] };
    let brush = |name: &str| LegacyBrush { name: name.into(), spacing: 25, anti_alias: true, tip: LegacyTip::Sampled(tip.clone()) };
    let file = write_v12(2, &["Speckle", "SPECKLE", "speckle", "Speckle 2", "Speckle", "hard round"].map(brush), true).unwrap();
    let r = s.execute("brush.presets.importAbr", json!({"data": photocraft_paint::tile::b64_encode(&file)})).unwrap();
    // Names that differ only in letter case count as the same name. The file's "Speckle 2" comes
    // after "SPECKLE" took that name, and "hard round" clashes with the built-in Hard Round.
    assert_eq!(r["imported"], json!(["Speckle", "SPECKLE 2", "speckle 4", "Speckle 2 2", "Speckle 5", "hard round 2"]));
}

/// #7450: a brush sent to another artist as an `.abr` paints there as it does here, from a group, a
/// folder of it or its own name, and an export changes no library.
#[test]
fn exported_brushes_import_into_another_library_unchanged() {
    let mut s = Session::new();
    let data = photocraft_paint::tile::b64_encode(&abr_v2());
    s.execute("brush.presets.importAbr", json!({"data": data, "group": "Kit", "select": true})).unwrap();
    s.execute("tools.setBrush", json!({"opacity": 0.5, "shapeDynamics": {"enabled": true, "size": {"control": "penPressure", "minimum": 0.25}}})).unwrap();
    s.execute("brush.presets.save", json!({"name": "Mine"})).unwrap();
    s.execute("brush.presets.move", json!({"name": "Mine", "group": "Kit", "folder": ["Wet", "Thin"]})).unwrap();
    let library = (*s.tools.presets).clone();
    let mut other = Session::new();
    let mut send = |params: serde_json::Value, group: &str| {
        let out = s.execute("brush.presets.exportAbr", params).unwrap();
        assert_eq!(out["warnings"], json!([]));
        other.execute("brush.presets.importAbr", json!({"data": out["data"], "group": group})).unwrap();
        let mut got: Vec<_> = other.tools.presets.iter().filter(|p| p.group == group).map(|p| (p.brush.clone(), p.folder.clone())).collect();
        got.sort_by_key(|(_, folder)| folder.len());
        got
    };
    let mine = library.iter().find(|p| p.name == "Mine").unwrap();
    let folder: Vec<String> = ["Kit", "Wet", "Thin"].map(String::from).to_vec();
    assert_eq!(send(json!({"presets": ["Mine"]}), "a"), [(mine.brush.clone(), folder.clone())]);
    assert_eq!(send(json!({"groups": [["Kit", "Wet"]]}), "b"), [(mine.brush.clone(), folder)]);
    let all = send(json!({"groups": ["Kit"], "presets": ["Mine"]}), "c");
    assert_eq!(all.len(), library.iter().filter(|p| p.group == "Kit").count(), "a brush chosen twice is written once");
    assert_eq!(*s.tools.presets, library);
}

/// Without a choice the current preset is written, and it alone: two presets can share a name, as
/// Define Brush Preset adds one under a name already in use.
#[test]
fn exporting_without_a_choice_writes_the_current_preset_among_namesakes() {
    let mut s = Session::new();
    for size in [11.0, 22.0] {
        let mut preset = s.tools.presets[0].clone();
        (preset.name, preset.builtin, preset.brush.size) = ("Leaf".into(), false, size);
        std::sync::Arc::make_mut(&mut *s.tools.presets).push(preset);
    }
    for (occurrence, size) in [(0, 11.0), (1, 22.0)] {
        (s.tools.current_preset, s.tools.current_preset_occurrence) = (Some("Leaf".into()), occurrence);
        let out = s.execute("brush.presets.exportAbr", json!({})).unwrap();
        let mut other = Session::new();
        other.execute("brush.presets.importAbr", json!({"data": out["data"], "group": "g"})).unwrap();
        let got: Vec<_> = other.tools.presets.iter().filter(|p| p.group == "g").map(|p| p.brush.size).collect();
        assert_eq!(got, [size]);
    }
}

/// #28360: a group export leaves out the brushes the format can't hold and says so; asking for one of
/// them alone is refused.
#[test]
fn a_group_export_leaves_out_erodible_brushes_with_a_warning() {
    let mut s = Session::new();
    let group = "Dry Media Brushes";
    let others: Vec<String> = s.tools.presets.iter().filter(|p| p.group == group && p.brush.tip.erodible().is_none()).map(|p| p.name.clone()).collect();
    let out = s.execute("brush.presets.exportAbr", json!({"groups": [group]})).unwrap();
    let warnings = out["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("Wearing Pencil")), "{warnings:?}");
    let back = Session::new().execute("brush.presets.importAbr", json!({"data": out["data"], "group": "g"})).unwrap();
    // The importing library has the built-ins of the same names, so each comes in numbered.
    assert_eq!(back["imported"], json!(others.iter().map(|n| format!("{n} 2")).collect::<Vec<_>>()));
    for params in [json!({"presets": ["Wearing Pencil"]}), json!({"groups": [group], "presets": ["Wearing Pencil"]})] {
        assert!(s.execute("brush.presets.exportAbr", params.clone()).is_err(), "{params}");
    }
    s.execute("tools.setBrush", json!({"preset": "Wearing Pencil"})).unwrap();
    s.execute("brush.presets.save", json!({"name": "Worn"})).unwrap();
    s.execute("brush.presets.move", json!({"name": "Worn", "group": "Kit"})).unwrap();
    assert!(s.execute("brush.presets.exportAbr", json!({"groups": ["Kit"]})).is_err(), "nothing left to write");
}

/// A stored preset can hold an erodible Dual Brush tip under an ordinary main tip: a group export leaves
/// it out with a warning like any other, instead of failing as a whole.
#[test]
fn a_group_export_leaves_out_a_brush_with_an_erodible_dual_tip() {
    let mut s = Session::new();
    let group = "Dry Media Brushes";
    let name = s.tools.presets.iter().find(|p| p.group == group && p.brush.tip.erodible().is_none()).unwrap().name.clone();
    for p in std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().filter(|p| p.name == name) {
        p.brush.dual_brush.tip = photocraft_paint::TipShape::Erodible(Default::default());
    }
    let out = s.execute("brush.presets.exportAbr", json!({"groups": [group]})).unwrap();
    let warnings = out["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains(name.as_str())), "{warnings:?}");
    // Asking for it by name, or as the current preset, is refused the same way.
    assert!(s.execute("brush.presets.exportAbr", json!({"presets": [name]})).is_err());
    s.tools.current_preset = Some(name.clone());
    assert!(s.execute("brush.presets.exportAbr", json!({})).is_err());
}

/// An unknown or empty choice is an error, not a file that silently misses brushes.
#[test]
fn exporting_brushes_that_do_not_exist_is_refused() {
    let mut s = Session::new();
    for params in [
        json!({}),
        json!({"presets": []}),
        json!({"presets": ["Hard Round", "No such brush"]}),
        json!({"groups": ["No such group"]}),
        json!({"presets": "Hard Round"}),
    ] {
        assert!(s.execute("brush.presets.exportAbr", params.clone()).is_err(), "{params}");
    }
}
