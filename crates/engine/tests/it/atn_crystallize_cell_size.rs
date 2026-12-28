//! #7669: strict ATN export must not change what a Crystallize step plays as.
use craft_psd::{atn, descriptor::Value as D};
use photocraft_engine::actions_cmds::ActionsExt;
use photocraft_engine::actions_cmds::{Action, ActionStep};
use photocraft_engine::{Session, atn_cmds};
use serde_json::{Value, json};

const CRYSTALLIZE: &str = "filter.pixelate.crystallize";

/// Procedural colours expose cell-boundary changes without relying on external images.
fn fixture(depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 24, "height": 18, "depth": depth})).unwrap();
    s.edit("procedural fixture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let format = surface.format();
        let bytes: Vec<_> =
            (0..432).flat_map(|i| photocraft_raster::from_rgba(&format, [(i % 11) as f32 / 10.0, (i % 7) as f32 / 6.0, (i % 5) as f32 / 4.0, 1.0])).collect();
        surface.write_region(photocraft_doc::Rect::from_xywh(0, 0, 24, 18), &bytes);
        Ok(())
    })
    .unwrap();
    s
}

/// Compare the actual flattened document rather than just the imported parameters.
fn pixels(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

/// `params` with a fixed seed: a run without one draws new cells (#27685).
fn seeded(params: &Value) -> Value {
    let mut params = params.clone();
    if params.is_null() {
        params = json!({});
    }
    params["seed"] = json!(7);
    params
}

/// Plays a one-step action with these params on a new fixture.
fn played(depth: u32, params: Value) -> Vec<[f32; 4]> {
    let mut s = fixture(depth);
    s.actions_mut().list.push(Action::new("Crystallize", vec![ActionStep::new(CRYSTALLIZE, params)])).unwrap();
    s.execute("actions.play", json!({"action": "Crystallize"})).unwrap();
    pixels(&s)
}

/// A fraction runs as the nearest whole size (#27718), so a saved step holds that size and plays the same.
#[test]
fn fractional_cell_sizes_run_and_export_as_the_nearest_whole_size() {
    // A nonzero seed keeps the cells of every run comparable (#27685).
    let run = |depth: u32, cell_size: &Value| {
        let mut s = fixture(depth);
        s.execute(CRYSTALLIZE, json!({"cellSize": cell_size, "seed": 7})).unwrap();
        pixels(&s)
    };
    for depth in [8, 16, 32] {
        assert_ne!(run(depth, &json!(5)), run(depth, &json!(6)), "fixture must expose 5 vs 6: {depth}");
        for (cell_size, written) in [(3.1, 3.0), (5.4, 5.0), (5.5, 6.0), (5.6, 6.0), (10.25, 10.0), (299.9, 300.0), (301.0, 301.0)] {
            let action = Action::new("Fractional Crystallize", vec![ActionStep::new(CRYSTALLIZE, json!({"cellSize": cell_size}))]);
            let (bytes, skipped) = atn_cmds::export("Crystallize", &[&action], &[], false).unwrap();
            let imported = atn_cmds::import(&bytes).unwrap();
            assert!(skipped.is_empty() && imported.unsupported.is_empty() && imported.warnings.is_empty());
            let step = &imported.actions[0].steps[0];
            assert_eq!((step.command.as_str(), step.params["cellSize"].as_f64()), (CRYSTALLIZE, Some(written)), "{cell_size}");
            let played = run(depth, &step.params["cellSize"]);
            assert_eq!(played, run(depth, &json!(cell_size)), "depth {depth}: {cell_size}");
            assert_eq!(played, run(depth, &json!(written.min(300.0))), "depth {depth}: {cell_size} plays within the range");
        }
    }
}

/// Integer sizes, bounds and omitted defaults retain their binary descriptor and playback.
#[test]
fn integer_cell_sizes_and_defaults_preserve_playback() {
    let cases = [Value::Null, json!({}), json!({"target": "pixels"}), json!({"cellSize": 5.0}), json!({"cellSize": 3}), json!({"cellSize": 300})];
    for (i, params) in cases.into_iter().enumerate() {
        let depth = [8, 16, 32][i % 3];
        let action = Action::new("Integer Crystallize", vec![ActionStep::new(CRYSTALLIZE, params.clone())]);
        let mut direct = fixture(depth);
        direct.execute(CRYSTALLIZE, seeded(&params)).unwrap();
        assert_eq!(played(depth, seeded(&params)), pixels(&direct));

        let (bytes, skipped) = atn_cmds::export("Crystallize", &[&action], &[], false).unwrap();
        assert!(skipped.is_empty());
        let file = atn::parse(&bytes).unwrap();
        let descriptor = file.actions[0].items[0].descriptor.as_ref().unwrap();
        if let Some(cell_size) = params.get("cellSize").and_then(Value::as_f64) {
            assert!(matches!(descriptor.get("ClSz"), Some(D::Integer(n)) if f64::from(*n) == cell_size));
        }
        let imported = atn_cmds::import(&bytes).unwrap();
        assert!(imported.unsupported.is_empty() && imported.warnings.is_empty());
        assert_eq!(imported.actions.len(), 1);
        assert_eq!(imported.actions[0].steps.len(), 1);
        // An exported step holds no seed, so its command and its size are compared, and its pixels at a fixed seed.
        let step = &imported.actions[0].steps[0];
        assert_eq!(step.command, CRYSTALLIZE);
        assert_eq!(step.params.get("cellSize").and_then(Value::as_f64), params.get("cellSize").and_then(Value::as_f64));
        assert_eq!(played(depth, seeded(&step.params)), pixels(&direct), "depth {depth}: {params}");
    }
}

/// Skipping is explicit and reports exactly which edits were lost, preserving supported order.
#[test]
fn skipping_cell_sizes_that_do_not_fit_reports_action_and_step() {
    let action = Action::new(
        "Mixed Crystallize",
        // Neither size fits the event's 32-bit integer.
        [5.0, 2_147_483_648.0, 10.0, -2_147_483_649.0].into_iter().map(|cell_size| ActionStep::new(CRYSTALLIZE, json!({"cellSize": cell_size}))).collect(),
    );
    let error = atn_cmds::export("Crystallize", &[&action], &[], false).unwrap_err();
    assert!(error.contains("step 2 of `Mixed Crystallize`"), "{error}");
    assert!(error.contains(CRYSTALLIZE) && error.contains("skipUnsupported"), "{error}");
    let (bytes, skipped) = atn_cmds::export("Crystallize", &[&action], &[], true).unwrap();
    assert_eq!(
        skipped,
        vec![
            atn_cmds::Skipped { action: "Mixed Crystallize".into(), step: 1, id: CRYSTALLIZE.into() },
            atn_cmds::Skipped { action: "Mixed Crystallize".into(), step: 3, id: CRYSTALLIZE.into() },
        ]
    );
    let imported = atn_cmds::import(&bytes).unwrap();
    assert!(imported.unsupported.is_empty() && imported.warnings.is_empty());
    assert_eq!(imported.actions.len(), 1);
    let steps = &imported.actions[0].steps;
    assert_eq!(steps.len(), 2);
    for (step, cell_size) in steps.iter().zip([5.0, 10.0]) {
        assert_eq!(step.command, CRYSTALLIZE);
        assert_eq!(step.params["cellSize"].as_f64(), Some(cell_size));
    }
}

/// The plain event still cannot carry mask/channel targets or nonnumeric cell sizes.
#[test]
fn non_pixel_targets_and_malformed_fields_are_still_refused() {
    for params in [
        json!({"cellSize": 5, "target": "mask"}),
        json!({"cellSize": 5, "target": "quickMask"}),
        json!({"cellSize": 5, "target": "channel"}),
        json!({"cellSize": 5, "target": null}),
        json!({"cellSize": null}),
        json!({"cellSize": "5.4"}),
        json!({"cellSize": 2147483648_i64}),
        json!({"cellSize": -2147483649_i64}),
        json!({"cellSize": 1e100}),
    ] {
        let action = Action::new("Unsupported Crystallize", vec![ActionStep::new(CRYSTALLIZE, params.clone())]);
        assert!(atn_cmds::export("Crystallize", &[&action], &[], false).is_err(), "{params}");
        let (bytes, skipped) = atn_cmds::export("Crystallize", &[&action], &[], true).unwrap();
        assert_eq!(skipped, vec![atn_cmds::Skipped { action: "Unsupported Crystallize".into(), step: 0, id: CRYSTALLIZE.into() }]);
        assert!(atn_cmds::import(&bytes).unwrap().actions[0].steps.is_empty());
    }
}
