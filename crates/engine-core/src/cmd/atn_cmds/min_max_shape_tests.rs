//! #30911: Minimum (`Mnm `) and Maximum (`Mxm `) actions-file `preserveShape` round-trip and playback.

use super::*;
use crate::actions_cmds::ActionStep;
use craft_psd::atn::{AtnAction, AtnEvent, AtnFile, AtnItem};
use craft_psd::descriptor::{Descriptor, Id, UnicodeString, Value as D};
use serde_json::json;

fn min_max_item(code: &str, label: &str, radius: f64, shape: Option<&str>) -> AtnItem {
    let [a, b, c, dd] = code.as_bytes() else { panic!("4-char code required: {code}") };
    let mut d = desc("null").with("Rds ", px(radius));
    if let Some(shape) = shape {
        d = d.with("preserveShape", enm("preserveShape", shape));
    }
    AtnItem { event: AtnEvent::Code([*a, *b, *c, *dd]), dictionary: label.as_bytes().to_vec(), descriptor: Some(d), ..Default::default() }
}

fn import_one(item: AtnItem) -> Imported {
    let file = AtnFile {
        name: UnicodeString::new_nul("MinMax"),
        actions: vec![AtnAction { name: UnicodeString::new_nul("Step"), items: vec![item], ..Default::default() }],
        ..Default::default()
    };
    import(&atn::write(&file).unwrap()).unwrap()
}

fn b64(bytes: &[u8]) -> String {
    photocraft_paint::tile::b64_encode(bytes)
}

fn pixel_r(s: &mut Session, x: u32, y: u32) -> f64 {
    s.execute("document.pixel", json!({"x": x, "y": y})).unwrap()[0].as_f64().unwrap()
}

#[test]
fn minimum_and_maximum_roundness_round_trip_with_preserve_shape() {
    for (id, code) in [("filter.other.minimum", "Mnm "), ("filter.other.maximum", "Mxm ")] {
        let action = Action::new("Round", vec![ActionStep::new(id, json!({"radius": 2.3, "preserve": "roundness"}))]);
        let (bytes, skipped) = export("Shape", &[&action], &[], false).unwrap();
        assert!(skipped.is_empty(), "{id}");

        let archive = atn::parse(&bytes).unwrap();
        let item = &archive.actions[0].items[0];
        assert!(item.event.is(code), "{id}: {:?}", item.event);
        let d = item.descriptor.as_ref().expect("descriptor");
        assert_eq!(d.get("Rds "), Some(&px(2.3)), "{id}: {d:?}");
        assert_eq!(d.get("preserveShape"), Some(&D::Enumerated { type_id: Id::new("preserveShape"), value: Id::new("roundness") }), "{id}: {d:?}");

        let imported = import(&bytes).unwrap();
        assert!(imported.unsupported.is_empty(), "{id}: {:?}", imported.unsupported);
        assert_eq!(imported.actions[0].steps, vec![ActionStep::new(id, json!({"radius": 2.3, "preserve": "roundness"}))], "{id}");
    }
}

#[test]
fn squareness_absent_and_other_preserve_values_export_radius_only() {
    for id in ["filter.other.minimum", "filter.other.maximum"] {
        for params in [
            json!({"radius": 2.3}),
            json!({"radius": 2.3, "preserve": "squareness"}),
            json!({"radius": 2.3, "preserve": "Roundness"}),
            json!({"radius": 2.3, "preserve": "invalid"}),
        ] {
            let action = Action::new("Square", vec![ActionStep::new(id, params.clone())]);
            let (bytes, skipped) = export("Shape", &[&action], &[], false).unwrap();
            assert!(skipped.is_empty(), "{id} {params}");

            let archive = atn::parse(&bytes).unwrap();
            let d = archive.actions[0].items[0].descriptor.as_ref().expect("descriptor");
            assert_eq!(d.get("Rds "), Some(&px(2.3)), "{id} {params}: {d:?}");
            assert!(d.get("preserveShape").is_none(), "{id} {params}: squareness writes radius only: {d:?}");

            let imported = import(&bytes).unwrap();
            assert!(imported.unsupported.is_empty(), "{id} {params}");
            assert_eq!(imported.actions[0].steps, vec![ActionStep::new(id, json!({"radius": 2.3}))], "{id} {params}");
        }
    }
}

#[test]
fn imported_maximum_preserve_shape_controls_round_vs_square_playback() {
    let run = |shape: Option<&str>| {
        let file = AtnFile {
            name: UnicodeString::new_nul("Shape"),
            actions: vec![AtnAction { name: UnicodeString::new_nul("Max5"), items: vec![min_max_item("Mxm ", "Maximum", 5.0, shape)], ..Default::default() }],
            ..Default::default()
        };
        let bytes = atn::write(&file).unwrap();
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 15, "height": 15, "mode": "rgb", "depth": 8, "background": "black"})).unwrap();
        s.edit("dot", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(7, 7, &[1.0, 1.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
        let loaded = s.execute("actions.load", json!({"data": b64(&bytes)})).unwrap();
        assert_eq!(loaded["unsupported"], json!([]), "{shape:?}: {loaded}");
        let played = s.execute("actions.play", json!({"action": "Max5"})).unwrap();
        assert!(played.get("failed").is_none(), "{shape:?}: {played}");
        (pixel_r(&mut s, 2, 2), pixel_r(&mut s, 7, 2))
    };

    let (round_corner, round_axis) = run(Some("roundness"));
    assert!(round_corner < 0.01, "roundness leaves corner (2,2) black: {round_corner}");
    assert!(round_axis > 0.99, "roundness fills axial pixel (7,2) white: {round_axis}");

    let (square_corner, _) = run(Some("squareness"));
    assert!(square_corner > 0.99, "squareness fills corner (2,2) white: {square_corner}");

    let (absent_corner, _) = run(None);
    assert!(absent_corner > 0.99, "absent preserveShape defaults to squareness and fills corner (2,2) white: {absent_corner}");
}

#[test]
fn imported_minimum_preserve_shape_controls_round_vs_square_playback() {
    let run = |shape: Option<&str>| {
        let file = AtnFile {
            name: UnicodeString::new_nul("Shape"),
            actions: vec![AtnAction { name: UnicodeString::new_nul("Min5"), items: vec![min_max_item("Mnm ", "Minimum", 5.0, shape)], ..Default::default() }],
            ..Default::default()
        };
        let bytes = atn::write(&file).unwrap();
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 15, "height": 15, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
        s.edit("dot", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(7, 7, &[0.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        let loaded = s.execute("actions.load", json!({"data": b64(&bytes)})).unwrap();
        assert_eq!(loaded["unsupported"], json!([]), "{shape:?}: {loaded}");
        let played = s.execute("actions.play", json!({"action": "Min5"})).unwrap();
        assert!(played.get("failed").is_none(), "{shape:?}: {played}");
        (pixel_r(&mut s, 2, 2), pixel_r(&mut s, 7, 2))
    };

    let (round_corner, round_axis) = run(Some("roundness"));
    assert!(round_corner > 0.99, "roundness leaves corner (2,2) white: {round_corner}");
    assert!(round_axis < 0.01, "roundness fills axial pixel (7,2) black: {round_axis}");

    let (square_corner, _) = run(Some("squareness"));
    assert!(square_corner < 0.01, "squareness fills corner (2,2) black: {square_corner}");

    let (absent_corner, _) = run(None);
    assert!(absent_corner < 0.01, "absent preserveShape defaults to squareness and fills corner (2,2) black: {absent_corner}");
}

/// An unknown or malformed `preserveShape` is ignored: the step imports as a plain radius-only
/// Minimum / Maximum (it plays as Squareness), not as a kept `actions.photoshopStep`.
#[test]
fn unknown_or_malformed_preserve_shape_stays_a_kept_photoshop_step() {
    for (code, label) in [(*b"Mnm ", "Minimum"), (*b"Mxm ", "Maximum")] {
        for bad_value in [enm("preserveShape", "diamond"), D::Enumerated { type_id: Id::new("otherType"), value: Id::new("roundness") }, D::Integer(1)] {
            let d = Descriptor::new("null").with("Rds ", px(3.0)).with("preserveShape", bad_value.clone());
            let item = AtnItem { event: AtnEvent::Code(code), dictionary: label.as_bytes().to_vec(), descriptor: Some(d), ..Default::default() };
            let imported = import_one(item);
            assert!(imported.unsupported.is_empty(), "{label} {bad_value:?}: {:?}", imported.unsupported);
            let step = &imported.actions[0].steps[0];
            let id = if label == "Minimum" { "filter.other.minimum" } else { "filter.other.maximum" };
            assert_eq!(step.command, id, "{label} {bad_value:?}");
            assert_eq!(step.params.as_object().map(|m| m.len()), Some(1), "{label} {bad_value:?}: {:?}", step.params);
            assert_eq!(step.params.get("radius").and_then(Value::as_f64), Some(3.0), "{label} {bad_value:?}");
        }
    }
}

#[test]
fn non_pixel_target_with_roundness_is_still_refused() {
    for id in ["filter.other.minimum", "filter.other.maximum"] {
        let action = Action::new("Mask", vec![ActionStep::new(id, json!({"radius": 2.3, "preserve": "roundness", "target": "mask"}))]);
        assert!(export("Shape", &[&action], &[], false).is_err(), "{id}");
    }
}
