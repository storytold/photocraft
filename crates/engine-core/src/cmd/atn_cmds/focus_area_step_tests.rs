use super::*;
use crate::actions_cmds::{ActionStep, ActionsExt};

fn focus_mask_event() -> &'static events::Event {
    EVENTS.iter().find(|e| e.name == "focusMask").expect("focusMask event missing")
}

fn default_focus_mask_desc(lambda: D, power_law: D) -> Descriptor {
    desc("null")
        .with("focusMaskUseAutoInFocusRadius", D::Boolean(true))
        .with("focusMaskUseAutoImageNoiseLevel", D::Boolean(true))
        .with("focusMaskBinarySegLambda", lambda)
        .with("focusMaskUseSoftMask", D::Boolean(false))
        .with("focusMaskUseAutoBinarySegSigma", D::Boolean(true))
        .with("focusMaskPowerLaw", power_law)
        .with("focusMaskOutput", enm("selectionOutput", "selectionOutputToSelection"))
}

fn default_with_override(key: &str, value: D) -> Descriptor {
    let mut d = default_focus_mask_desc(D::Double(500.0), D::Double(1.0));
    for (k, v) in &mut d.items {
        if trimmed(k) == key {
            *v = value;
            return d;
        }
    }
    panic!("key {key} not in default focusMask descriptor");
}

fn default_with_replaced_key(old_key: &str, new_key: &str, value: D) -> Descriptor {
    let mut d = default_focus_mask_desc(D::Double(500.0), D::Double(1.0));
    for (k, v) in &mut d.items {
        if trimmed(k) == old_key {
            *k = code(new_key);
            *v = value;
            return d;
        }
    }
    panic!("key {old_key} not in default focusMask descriptor");
}

fn mapped_step(d: &Descriptor) -> (String, Value) {
    let Mapped::Steps(mut steps) = (focus_mask_event().from)(d) else {
        panic!("expected focusMask step to map: {d:?}");
    };
    assert_eq!(steps.len(), 1);
    steps.remove(0)
}

fn is_unsupported(d: &Descriptor) -> bool {
    matches!((focus_mask_event().from)(d), Mapped::Unsupported { harmless: false })
}

#[test]
fn default_seven_key_focus_mask_imports_and_round_trips_in_exact_order() {
    let double_desc = default_focus_mask_desc(D::Double(500.0), D::Double(1.0));
    let (id, params) = mapped_step(&double_desc);
    assert_eq!(id, "select.focusArea");
    assert_eq!(params, json!({}));

    let saved = export_item(&id, &params, "Focus Area").expect("default focusArea should export").descriptor.expect("descriptor");
    assert_eq!(saved.items, double_desc.items, "saved keys/values must match exact 7-key reference order");

    // Until the recorded `focusMaskOutput` enum type name is measured (#27020), import accepts
    // any enumeration type whose exact value is `selectionOutputToSelection` (e.g. `refineEdgeOutput`,
    // which Select and Mask uses for the same value family in #31892).
    let alt_type = default_with_override("focusMaskOutput", enm("refineEdgeOutput", "selectionOutputToSelection"));
    let (alt_id, alt_params) = mapped_step(&alt_type);
    assert_eq!(alt_id, "select.focusArea");
    assert_eq!(alt_params, json!({}));
}

#[test]
fn empty_focus_mask_still_imports_and_exports_default_seven_keys() {
    let (id, params) = mapped_step(&desc("null"));
    assert_eq!(id, "select.focusArea");
    assert_eq!(params, json!({}));

    let saved = export_item(&id, &params, "Focus Area").expect("empty focusArea should export").descriptor.expect("descriptor");
    let expected = default_focus_mask_desc(D::Double(500.0), D::Double(1.0));
    assert_eq!(saved.items, expected.items);
}

#[test]
fn default_seven_key_and_empty_focus_mask_play_identically() {
    let make_scene = || {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 48, "height": 48})).unwrap();
        s.edit("paint", |doc, _| {
            let bg = doc.layers[0].surface_mut().unwrap();
            let (w, h) = (48_usize, 48_usize);
            let n = bg.channels();
            let mut data = Vec::with_capacity(w * h * n);
            for y in 0..h {
                for x in 0..w {
                    let c = if y < 24 {
                        [0.4, 0.6, 0.9]
                    } else {
                        let checker = if (x + y) % 2 == 0 { 0.85 } else { 0.15 };
                        [checker, checker * 0.8, 0.2]
                    };
                    data.extend_from_slice(&c[..n.min(3)]);
                    if n == 4 {
                        data.push(1.0);
                    }
                }
            }
            bg.write_region(photocraft_geom::Rect::new(0, 0, w as i32, h as i32), &data);
            Ok(())
        })
        .unwrap();
        s
    };

    let play_step = |d: Descriptor| {
        let mut s = make_scene();
        let (id, params) = mapped_step(&d);
        s.actions_mut().list.push(Action::new("Focus", vec![ActionStep::new(id, params)])).unwrap();
        let played = s.execute("actions.play", json!({"action": "Focus"})).unwrap();
        assert!(played.get("failed").is_none(), "{played}");
        assert_eq!(played["ran"], 1, "{played}");
        let mask = s.active().unwrap().doc.selection.as_ref().expect("Focus Area should produce a selection");
        let mut samples = Vec::new();
        for y in (4..48).step_by(8) {
            for x in (4..48).step_by(8) {
                samples.push(mask.sample_channel(x, y, 0));
            }
        }
        samples
    };

    let empty_samples = play_step(desc("null"));
    let seven_key_samples = play_step(default_focus_mask_desc(D::Double(500.0), D::Double(1.0)));
    assert_eq!(empty_samples, seven_key_samples, "default 7-key step must play identically to empty step");
}

#[test]
fn non_default_and_invalid_focus_mask_steps_stay_unsupported() {
    // Non-default dialog settings not yet on main (#27010, #27011, #27014).
    assert!(is_unsupported(&default_with_replaced_key("focusMaskUseAutoInFocusRadius", "focusMaskInFocusRadius", D::Double(5.25))));
    assert!(is_unsupported(&default_with_replaced_key("focusMaskUseAutoImageNoiseLevel", "focusMaskImageNoiseLevel", D::Double(0.05))));
    assert!(is_unsupported(&default_with_override("focusMaskUseAutoInFocusRadius", D::Boolean(false))));
    assert!(is_unsupported(&default_with_override("focusMaskUseAutoImageNoiseLevel", D::Boolean(false))));
    assert!(is_unsupported(&default_with_override("focusMaskUseSoftMask", D::Boolean(true))));
    assert!(is_unsupported(&default_with_override("focusMaskOutput", enm("selectionOutput", "selectionOutputToNewSheetAndMask"))));
    assert!(is_unsupported(&default_with_override("focusMaskOutput", enm("selectionOutput", "selectionOutputToUserMask"))));
    assert!(is_unsupported(&default_with_override("focusMaskOutput", enm("refineEdgeOutput", "selectionOutputToUserMask"))));

    // Non-default values of the three non-dialog keys.
    assert!(is_unsupported(&default_with_override("focusMaskBinarySegLambda", D::Double(250.0))));
    assert!(is_unsupported(&default_with_override("focusMaskBinarySegLambda", D::Integer(501))));
    assert!(is_unsupported(&default_with_override("focusMaskUseAutoBinarySegSigma", D::Boolean(false))));
    assert!(is_unsupported(&default_with_override("focusMaskPowerLaw", D::Double(2.0))));
    assert!(is_unsupported(&default_with_override("focusMaskPowerLaw", D::Integer(0))));

    // Partial key sets (missing each of the 7 keys one at a time).
    let full = default_focus_mask_desc(D::Double(500.0), D::Double(1.0));
    for drop_idx in 0..full.items.len() {
        let mut partial = full.clone();
        partial.items.remove(drop_idx);
        assert!(is_unsupported(&partial), "partial descriptor missing index {drop_idx} must stay unsupported");
    }
    assert!(is_unsupported(&desc("null").with("focusMaskUseAutoInFocusRadius", D::Boolean(true))));

    // Unknown extra key.
    assert!(is_unsupported(&full.clone().with("focusMaskExtra", D::Boolean(true))));

    // Duplicate key (even with 7 total items by duplicating one and dropping another).
    let mut dup = full.clone();
    dup.items.pop();
    dup.items.push(full.items[0].clone());
    assert!(is_unsupported(&dup));

    // Wrong value types.
    assert!(is_unsupported(&default_with_override("focusMaskUseAutoInFocusRadius", D::Integer(1))));
    assert!(is_unsupported(&default_with_override("focusMaskUseAutoImageNoiseLevel", text("true"))));
    assert!(is_unsupported(&default_with_override("focusMaskBinarySegLambda", px(500.0))));
    assert!(is_unsupported(&default_with_override("focusMaskBinarySegLambda", text("500"))));
    assert!(is_unsupported(&default_with_override("focusMaskBinarySegLambda", D::Double(f64::NAN))));
    assert!(is_unsupported(&default_with_override("focusMaskUseSoftMask", D::Integer(0))));
    assert!(is_unsupported(&default_with_override("focusMaskUseAutoBinarySegSigma", text("true"))));
    assert!(is_unsupported(&default_with_override("focusMaskPowerLaw", pct(1.0))));
    assert!(is_unsupported(&default_with_override("focusMaskPowerLaw", D::Double(f64::INFINITY))));
    assert!(is_unsupported(&default_with_override("focusMaskOutput", text("selectionOutputToSelection"))));
}

#[test]
fn integer_typed_values_and_padded_ids_stay_unsupported() {
    // Integer descriptors would load as the default but save back as doubles.
    assert!(is_unsupported(&default_focus_mask_desc(D::Integer(500), D::Double(1.0))));
    assert!(is_unsupported(&default_focus_mask_desc(D::Double(500.0), D::Integer(1))));
    assert!(is_unsupported(&default_focus_mask_desc(D::LargeInteger(500), D::Double(1.0))));
    assert!(is_unsupported(&default_focus_mask_desc(D::Double(500.0), D::LargeInteger(1))));

    // Keys and enum values compare byte for byte: trailing spaces make them different, unknown ids.
    assert!(is_unsupported(&default_with_replaced_key("focusMaskOutput", "focusMaskOutput ", enm("selectionOutput", "selectionOutputToSelection"))));
    assert!(is_unsupported(&default_with_replaced_key("focusMaskPowerLaw", "focusMaskPowerLaw ", D::Double(1.0))));
    assert!(is_unsupported(&default_with_override("focusMaskOutput", enm("selectionOutput", "selectionOutputToSelection "))));
}

#[test]
fn focus_area_export_accepts_default_mode_and_refuses_unsupported_params() {
    let expected = default_focus_mask_desc(D::Double(500.0), D::Double(1.0));
    for params in [json!({}), json!(null), json!({"mode": "replace"}), json!({"mode": "new"}), json!({"mode": null})] {
        let saved = export_item("select.focusArea", &params, "Focus Area").expect("default params should export").descriptor.expect("descriptor");
        assert_eq!(saved.items, expected.items, "params {params}");
    }

    for params in [
        json!({"mode": "add"}),
        json!({"mode": "subtract"}),
        json!({"mode": "intersect"}),
        json!({"mode": 1}),
        json!({"range": 0.3}),
        json!({"range": 0.5}),
        json!({"noise": 0.05}),
        json!({"sampleAllLayers": true}),
        json!({"sampleAllLayers": false}),
        json!({"softenEdge": true}),
        json!({"output": "newLayerWithMask"}),
    ] {
        assert!(export_item("select.focusArea", &params, "Focus Area").is_none(), "{params} must be refused");
    }
}
