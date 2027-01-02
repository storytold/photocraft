//! #31306: Oil Paint's Angle runs from -360 to 360; one beyond half a turn is the same light one full turn away.

use serde_json::{Value, json};

use crate::actions_cmds::{Action, ActionStep, ActionsExt, round_legacy_oil_paint_angle};

const OIL_PAINT: &str = "filter.stylize.oilPaint";

/// The pixels of a picture with an edge, painted with the light from `angle`.
fn painted(depth: u32, angle: Value) -> Vec<u32> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white", "depth": depth})).unwrap();
    s.edit("Shape", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(photocraft_geom::Rect::from_xywh(6, 8, 18, 14), &[0.2, 0.4, 0.6, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute(OIL_PAINT, json!({"angle": angle, "shine": 5})).unwrap();
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    surface.read_region(photocraft_geom::Rect::new(0, 0, 32, 32)).into_iter().map(f32::to_bits).collect()
}

#[test]
fn an_angle_past_half_a_turn_is_the_light_one_full_turn_away() {
    for depth in [8, 32] {
        let light = painted(depth, json!(-60));
        assert!(painted(depth, json!(300)) == light, "300 at {depth} bits");
        assert!(painted(depth, json!(120)) != light, "the light comes from the other side");
        assert!(painted(depth, json!(-300)) == painted(depth, json!(60)), "-300 at {depth} bits");
        assert!(painted(depth, json!(360)) == painted(depth, json!(0)) && painted(depth, json!(-360)) == painted(depth, json!(0)));
    }
}

#[test]
fn the_command_refuses_an_angle_past_a_whole_turn() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    for angle in [361, -361, 999] {
        let steps = s.active().unwrap().history.entries().len();
        assert!(s.execute(OIL_PAINT, json!({"angle": angle})).is_err(), "{angle}");
        assert_eq!(s.active().unwrap().history.entries().len(), steps);
    }
}

#[test]
fn a_recording_rejects_non_whole_angles_and_round_trips_a_whole_angle() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.execute("actions.record", json!({"name": "Paint"})).unwrap();
    let steps = s.active().unwrap().history.entries().len();
    for angle in [json!(300.5), json!(-300.5), json!(12.5), json!("300"), Value::Null] {
        let err = s.execute(OIL_PAINT, json!({"angle": angle})).unwrap_err();
        assert!(err.to_string().contains("whole number"), "{angle}: {err}");
        assert_eq!(s.active().unwrap().history.entries().len(), steps);
    }
    s.execute(OIL_PAINT, json!({"angle": 300.0})).unwrap();
    assert_eq!(s.execute("actions.stop", json!({})).unwrap()["steps"], 1);
    let saved = s.execute("actions.save", json!({"action": "Paint"})).unwrap();
    let bytes = photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap();
    let imported = crate::atn_cmds::import(&bytes).unwrap();
    let steps = &imported.actions[0].steps;
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].params["angle"].as_f64(), Some(300.0));
}

#[test]
fn legacy_native_actions_and_droplets_with_fractional_angles_still_play() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let params = json!({"angle": 12.5});
    s.actions_mut().list.push(Action::new("Paint", vec![ActionStep::new(OIL_PAINT, params.clone())])).unwrap();
    let played = s.execute("actions.play", json!({"action": "Paint"})).unwrap();
    assert_eq!(played["ran"], 1, "{played}");
    assert_eq!(s.actions().list.action(0).unwrap().steps[0].params, params);

    let droplet = json!({"photocraftDroplet": 1, "action": {"steps": [[OIL_PAINT, params]]}});
    let steps = crate::automate_cmds::parse_action(&droplet, "batch --actions").unwrap();
    let (id, params) = &steps[0];
    assert_eq!(params["angle"].as_f64(), Some(13.0));
    s.execute(id, params.clone()).unwrap();
}

#[test]
fn a_saved_script_event_with_a_fractional_angle_runs_all_its_steps() {
    let mut s = crate::session();
    let steps = json!([[OIL_PAINT, {"angle": 12.5}], ["image.adjustments.invert", {}]]);
    s.execute("file.scripts.scriptEventsManager", json!({"add": {"event": "newDocument", "steps": steps}})).unwrap();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let log = s.file_menu.event_log.last().expect("the event ran");
    let results = log["results"].as_array().expect("results");
    assert!(results.len() == 2 && results.iter().all(|r| r.get("error").is_none()), "{log}");
}

#[test]
fn a_script_file_bound_to_an_event_runs_all_its_steps_with_a_fractional_angle() {
    let dir = tempfile::tempdir().unwrap();
    let json_path = dir.path().join("paint.json");
    std::fs::write(&json_path, json!([[OIL_PAINT, {"angle": 12.5}], ["image.adjustments.invert", {}]]).to_string()).unwrap();
    let text_path = dir.path().join("paint.txt");
    std::fs::write(&text_path, format!("{OIL_PAINT} {{\"angle\": 12.5}}\nimage.adjustments.invert\n")).unwrap();
    let browse = json!([["file.scripts.browse", {"steps": [[OIL_PAINT, {"angle": 12.5}], ["image.adjustments.invert", {}]]}]]);
    let text = format!("{OIL_PAINT} {{\"angle\": 12.5}}\nimage.adjustments.invert");
    let by_script = json!([["file.scripts.browse", {"script": text}]]);
    let by_path = json!([["file.scripts.browse", {"path": text_path}]]);
    let by_json_path = json!([{"command": "file.scripts.browse", "params": {"path": json_path}}]);
    for (name, binding) in [
        ("json", json!({"script": json_path})),
        ("text", json!({"script": text_path})),
        ("browse", json!({"steps": browse})),
        ("browse script", json!({"steps": by_script})),
        ("browse path", json!({"steps": by_path})),
        ("browse json path", json!({"steps": by_json_path})),
    ] {
        let mut s = crate::session();
        let mut add = binding.clone();
        add["event"] = json!("newDocument");
        s.execute("file.scripts.scriptEventsManager", json!({"add": add})).unwrap();
        s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
        let log = s.file_menu.event_log.last().expect("the event ran");
        let results = log["results"].as_array().unwrap_or_else(|| panic!("{name}: {log}"));
        assert!(results.iter().all(|r| r.get("error").is_none()), "{name}: {log}");
        if name.starts_with("browse") {
            assert_eq!(results[0]["result"]["steps"], 2, "{name}: {log}");
        } else {
            assert_eq!(results.len(), 2, "{name}: {log}");
        }
    }
}

#[test]
fn a_saved_browse_step_reads_its_script_text_and_file_at_whole_degrees_but_a_direct_call_stays_strict() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("paint.txt");
    let text = format!("{OIL_PAINT} {{\"angle\": 12.5}}\nimage.adjustments.invert");
    std::fs::write(&file, &text).unwrap();
    let by_script = json!({"script": text});
    let by_path = json!({"path": file});
    let mut s = crate::session();
    s.actions_mut()
        .list
        .push(Action::new("Run", vec![ActionStep::new("file.scripts.browse", by_script.clone()), ActionStep::new("file.scripts.browse", by_path.clone())]))
        .unwrap();
    let (_, action, _) = crate::actions_cmds::playback_plan(&s, &json!({"action": "Run"})).unwrap();
    let rounded = crate::automate_cmds::parse_script(action.steps[0].params["script"].as_str().unwrap()).unwrap();
    assert_eq!(rounded[0].1["angle"].as_f64(), Some(13.0));
    assert_eq!(rounded.len(), 2);
    assert_eq!(action.steps[1].params["path"], by_path["path"], "the path stays");
    // The stored list is not touched, and text that does not parse is left to Browse to report.
    assert_eq!(s.actions().list.action(0).unwrap().steps[0].params, by_script);
    let mut broken = json!({"script": "filter.stylize.oilPaint {"});
    round_legacy_oil_paint_angle("file.scripts.browse", &mut broken);
    assert_eq!(broken, json!({"script": "filter.stylize.oilPaint {"}));

    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    for (name, params) in [("script", by_script), ("path", by_path)] {
        let direct = s.execute("file.scripts.browse", params).unwrap();
        assert_eq!(direct["ok"], false, "{name}: {direct}");
        assert_eq!(direct["results"].as_array().map(Vec::len), Some(1), "{name}: {direct}");
    }
    let played = s.execute("actions.play", json!({"action": "Run"})).unwrap();
    assert_eq!(played["ran"], 2, "{played}");
}

#[test]
fn a_saved_action_is_read_alike_in_each_wrapper() {
    let angle = |v: &Value| crate::automate_cmds::parse_action(v, "batch --actions").unwrap()[0].1["angle"].as_f64();
    let steps = json!([[OIL_PAINT, {"angle": 12.5}]]);
    let named = json!({"name": "Paint", "steps": steps});
    for saved in [named.clone(), json!({"action": named}), json!({"name": "Paint", "action": {"steps": steps}}), json!({"name": "Paint", "action": steps})] {
        assert_eq!(angle(&saved), Some(13.0), "{saved}");
    }
    // Steps that no recorded action or droplet holds are taken as given.
    for given in [steps.clone(), json!({"steps": steps}), json!({"action": {"steps": steps}}), json!({"action": steps})] {
        assert_eq!(angle(&given), Some(12.5), "{given}");
    }
}

#[test]
fn a_saved_inline_batch_step_is_read_at_whole_degrees() {
    let mut s = crate::session();
    let inline = json!([[OIL_PAINT, {"angle": 12.5}], {"command": OIL_PAINT, "params": {"angle": -12.5}}]);
    let batches = [json!({"steps": inline}), json!({"action": inline}), json!({"steps": inline, "calledActions": []})];
    let steps = batches.iter().map(|p| ActionStep::new("file.automate.batch", p.clone())).collect();
    s.actions_mut().list.push(Action::new("Run", steps)).unwrap();
    let (_, action, _) = crate::actions_cmds::playback_plan(&s, &json!({"action": "Run"})).unwrap();
    for step in &action.steps {
        let inline = step.params.get("steps").or_else(|| step.params.get("action")).unwrap();
        assert_eq!(inline[0][1]["angle"].as_f64(), Some(13.0), "{inline}");
        assert_eq!(inline[1]["params"]["angle"].as_f64(), Some(-13.0), "{inline}");
    }
}

#[test]
fn a_newly_supplied_fraction_is_refused_by_record_again_and_inline_batch() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let stored = json!({"angle": 12.5});
    s.actions_mut().list.push(Action::new("Paint", vec![ActionStep::new(OIL_PAINT, stored.clone())])).unwrap();
    // The editor of the old step opens on what it plays.
    let target = crate::actions_edit_cmds::record_again_target(&s, &json!({"action": 0, "step": 0})).unwrap();
    assert_eq!(target.params["angle"].as_f64(), Some(13.0));

    let history = s.active().unwrap().history.entries().len();
    let revision = s.active().unwrap().revision;
    let error = s.execute("actions.recordAgain", json!({"action": 0, "step": 0, "params": {"angle": 20.5}})).unwrap_err();
    assert!(error.to_string().contains("whole number"), "{error}");
    let batch = s.execute("file.automate.batch", json!({"source": "open", "steps": [[OIL_PAINT, {"angle": 20.5}]]})).unwrap();
    assert!(batch["errors"][0]["error"].as_str().is_some_and(|e| e.contains("whole number")), "{batch}");
    assert_eq!((s.active().unwrap().history.entries().len(), s.active().unwrap().revision), (history, revision));
    assert_eq!(s.actions().list.action(0).unwrap().steps[0].params, stored);
}
