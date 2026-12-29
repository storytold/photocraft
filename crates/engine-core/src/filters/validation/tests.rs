use std::sync::Arc;

use photocraft_geom::Rect;
use serde_json::json;

use super::*;
use crate::Session;

fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":16,"height":12,"depth":depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 8, 12), &[0.2, 0.6, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn rejected(s: &mut Session, id: &str, key: &str, value: Value) {
    let doc = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.entries();
    let journal = s.journal.clone();
    let active = s.active().unwrap().active_layer;
    let error = s.execute(id, json!({key:value})).unwrap_err();
    assert!(matches!(error, EngineError::BadParams { .. }), "{id}: {error}");
    let error = error.to_string();
    assert!(error.contains(id) && error.contains(key), "{error}");
    assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{id}: {key}");
    assert_eq!(s.active().unwrap().history.entries(), history);
    assert_eq!(s.active().unwrap().active_layer, active);
    assert_eq!(s.journal, journal);
    assert!(s.jobs().is_empty());
}

#[test]
fn hue_saturation_accepts_colorize_hues_and_keeps_shift_bounds() {
    let id = "image.adjustments.hueSaturation";
    let mut s = session(8);
    let doc = s.active().unwrap().doc.clone();
    for (colorize, accepted, rejected) in [(false, [-180.0, 180.0], [-180.01, 189.0]), (true, [0.0, 360.0], [-0.01, 360.01])] {
        for hue in accepted {
            s.precheck(id, &json!({"hue":hue,"colorize":colorize})).unwrap();
        }
        for hue in rejected {
            let error = s.execute(id, json!({"hue":hue,"colorize":colorize})).unwrap_err();
            assert!(matches!(error, EngineError::BadParams { .. }) && error.to_string().contains("`hue`"), "{error}");
            assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc));
        }
    }
    rejected(&mut s, id, "hue", json!(189.0));
    let sample = |s: &Session| {
        let state = s.active().unwrap();
        state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(4, 4, 5, 5))
    };
    let before = sample(&s);
    s.execute(id, json!({"hue":189.0,"saturation":64.0,"lightness":28.0,"colorize":true})).unwrap();
    let after = sample(&s);
    assert_ne!(after, before);
    assert!(after[2] > after[1] && after[1] > after[0], "189 degrees yields a blue-leaning cyan: {after:?}");
}

#[test]
fn every_core_filter_rejects_unknown_keys_without_editing() {
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        for spec in crate::filters::specs().into_iter().filter(|s| s.id != "filter.lastFilter") {
            rejected(&mut s, spec.id, "radus", json!(3));
        }
    }
}

#[test]
fn core_filter_numbers_reject_wrong_types_and_documented_range_violations() {
    // Each numeric field in the core registry, independently of the validation table.
    let cases = [
        ("blur.gaussianBlur", "radius", 0.1, 1000.0),
        ("blur.motionBlur", "angle", -360.0, 360.0),
        ("blur.motionBlur", "distance", 1.0, 2000.0),
        ("blur.radialBlur", "amount", 1.0, 100.0),
        ("blur.radialBlur", "centerX", 0.0, 1.0),
        ("blur.radialBlur", "centerY", 0.0, 1.0),
        ("sharpen.smartSharpen", "amount", 1.0, 500.0),
        ("sharpen.smartSharpen", "radius", 0.1, 64.0),
        ("sharpen.smartSharpen", "reduceNoise", 0.0, 100.0),
        ("pixelate.mosaic", "cellSize", 2.0, 200.0),
        ("stylize.emboss", "angle", -360.0, 360.0),
        ("stylize.emboss", "height", 1.0, 100.0),
        ("stylize.emboss", "amount", 1.0, 500.0),
        ("distort.twirl", "angle", -999.0, 999.0),
        ("distort.pinch", "amount", -100.0, 100.0),
        ("distort.spherize", "amount", -100.0, 100.0),
        ("distort.wave", "generators", 1.0, 999.0),
        ("distort.wave", "wavelengthMin", 1.0, 998.0),
        ("distort.wave", "wavelengthMax", 2.0, 999.0),
        ("distort.wave", "amplitudeMin", 1.0, 998.0),
        ("distort.wave", "amplitudeMax", 1.0, 999.0),
        ("distort.ripple", "amount", -999.0, 999.0),
    ];
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        for (suffix, key, min, max) in cases {
            let id = format!("filter.{suffix}");
            for value in [json!("big"), json!(true), Value::Null, json!([]), json!({})] {
                rejected(&mut s, &id, key, value);
            }
            // A Wave value past its range runs with the closest allowed one (#32483).
            if suffix != "distort.wave" {
                for value in [min - 0.01, max + 0.01] {
                    if suffix == "blur.motionBlur" {
                        // Scripts accept these values. Filter layers still require the documented range.
                        let params = json!({key: value});
                        validate_params(&id, &params).unwrap();
                        assert!(validate_stored_params(&id, &params).is_err());
                    } else {
                        rejected(&mut s, &id, key, json!(value));
                    }
                }
            }
            // Large limits are validated without allocating a large blur kernel.
            for value in [min, max] {
                validate_params(&id, &json!({key:value})).unwrap();
            }
        }
        for key in ["amount", "radius", "threshold"] {
            for value in [json!("big"), json!(true), Value::Null, json!([]), json!({})] {
                rejected(&mut s, "filter.sharpen.unsharpMask", key, value);
            }
        }
        for key in ["horizontal", "vertical"] {
            rejected(&mut s, "filter.other.offset", key, json!("4"));
        }
    }
}

#[test]
fn median_limits_scripted_radii_and_keeps_type_errors_atomic() {
    const ID: &str = "filter.noise.median";
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        for value in [json!("big"), json!(true), json!(false), Value::Null, json!([]), json!({})] {
            rejected(&mut s, ID, "radius", value);
        }
        for radius in [0.99, 1.0, 500.0, 500.01] {
            validate_params(ID, &json!({"radius": radius})).unwrap();
            // Median is not offered in 32-bit documents, whatever the radius.
            let checked = s.precheck(ID, &json!({"radius": radius}));
            if depth == 32 {
                assert!(matches!(checked, Err(EngineError::Disabled(..))), "{checked:?}");
            } else {
                checked.unwrap();
            }
        }
    }

    // A small red patch survives the minimum radius but disappears at the maximum.
    let run = |params: Value| {
        let mut s = session(8);
        s.edit("patch", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(Rect::new(2, 4, 6, 8), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        let reply = s.execute(ID, params).unwrap();
        let d = s.active().unwrap();
        let pixels = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(d.doc.bounds());
        (reply["filter"]["radius"].as_f64().unwrap(), pixels)
    };
    let small = run(json!({"radius": 1}));
    let large = run(json!({"radius": 500}));
    assert_ne!(small.1, large.1);
    assert_eq!((small.0, large.0), (1.0, 500.0));
    assert_eq!(run(json!({})), small);
    for radius in [-3.0, 0.0, 0.5] {
        assert_eq!(run(json!({"radius": radius})), small);
    }
    assert_eq!(run(json!({"radius": 600})), large);
}

#[test]
fn core_filter_choices_booleans_seeds_and_shared_fields_are_validated() {
    let mut s = session(8);
    for (suffix, key, choices) in [
        ("blur.radialBlur", "method", "spin|zoom"),
        ("blur.radialBlur", "quality", "draft|good|best"),
        ("noise.addNoise", "distribution", "uniform|gaussian"),
        ("distort.spherize", "mode", "normal|horizontalOnly|verticalOnly"),
        ("distort.wave", "type", "sine|triangle|square"),
        ("distort.wave", "undefinedAreas", "wrap|repeat"),
        ("distort.ripple", "size", "small|medium|large"),
        ("distort.polarCoordinates", "mode", "rectangularToPolar|polarToRectangular"),
        ("other.minimum", "preserve", "squareness|roundness"),
        ("other.maximum", "preserve", "squareness|roundness"),
        ("other.offset", "undefinedAreas", "wrap|repeat|transparent"),
    ] {
        let id = format!("filter.{suffix}");
        for value in [json!("typo"), json!(false), json!(1), Value::Null] {
            rejected(&mut s, &id, key, value);
        }
        for value in choices.split('|') {
            validate_params(&id, &json!({key:value})).unwrap();
        }
    }
    for value in [json!("true"), json!(0), Value::Null] {
        rejected(&mut s, "filter.noise.addNoise", "monochromatic", value);
    }
    for id in ["filter.noise.addNoise", "filter.distort.wave"] {
        for value in [json!(-1), json!(4_294_967_296_u64), json!(0.5), json!("12")] {
            rejected(&mut s, id, "seed", value);
        }
        // A valid u32 seed must not be saturated through an i32 helper.
        let result = s.execute(id, json!({"seed":u32::MAX})).unwrap();
        assert_eq!(result["filter"]["seed"], json!(u32::MAX));
    }
    for (key, value) in [("layer", json!(false)), ("target", json!("typo")), ("target", json!({"channel":-1})), ("coalesce", json!(false))] {
        rejected(&mut s, "filter.blur.gaussianBlur", key, value);
    }
}

#[test]
fn extended_filter_choices_match_their_specs_and_reject_unlisted_values() {
    let mut s = session(8);
    let specs = crate::filters_ext::specs();
    let ids = [
        "filter.pixelate.mezzotint",
        "filter.stylize.diffuse",
        "filter.stylize.extrude",
        "filter.stylize.tiles",
        "filter.stylize.traceContour",
        "filter.stylize.wind",
        "filter.distort.displace",
        "filter.distort.shear",
        "filter.distort.zigZag",
        "filter.render.lensFlare",
        "filter.render.lightingEffects",
        "filter.blur.lensBlur",
        "filter.other.hsbHsl",
        "filter.video.deInterlace",
    ];
    for id in ids {
        let doc = specs.iter().find(|spec| spec.id == id).unwrap().params;
        let schema = crate::param_schema::of(crate::commands::find(id).unwrap()).unwrap();
        let mut seen = 0;
        for p in schema.params() {
            let [crate::param_schema::Kind::Choice(allowed)] = p.kinds.as_slice() else { continue };
            let (key, allowed) = (p.key(), allowed.join("|"));
            seen += 1;
            // The schema is read from the registry's params doc: there is no second copy.
            assert!(doc.contains(&format!("\"{key}\":\"{allowed}\"")), "{id}.{key}");
            for value in [json!("zzbogus"), json!(false), json!(1), Value::Null] {
                rejected(&mut s, id, key, value);
            }
            for value in allowed.split('|') {
                validate_params(id, &json!({key:value})).unwrap();
            }
        }
        assert!(seen > 0, "{id}: no choices");
    }
    // Keys `prepare` injects stay accepted.
    s.execute("filter.stylize.tiles", json!({"count":4,"foreground":[1,0,0,1]})).unwrap();
    s.execute("filter.stylize.wind", json!({"direction":"fromLeft"})).unwrap();
}

const STRICT_EXTENDED: [&str; 3] = ["filter.blur.smartBlur", "filter.blur.shapeBlur", "filter.noise.reduceNoise"];

/// Sides of the dialog range that Reduce Noise accepts in scripts (#31758).
fn clamped_in_script(id: &str, key: &str, v: f64) -> bool {
    id == "filter.noise.reduceNoise" && (key == "strength" || (key == "preserveDetails" && v > 100.0) || (key == "reduceColorNoise" && v < 0.0))
}

#[test]
fn reduce_noise_reports_and_renders_the_clamped_settings() {
    let run = |key: &str, value: i32| {
        let mut s = session(8);
        let reply = s.execute("filter.noise.reduceNoise", json!({key:value})).unwrap();
        let st = s.active().unwrap();
        let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        assert!(!reply["filter"].is_null());
        (reply["filter"].clone(), surface.read_region(st.doc.bounds()))
    };
    for (key, given, used) in [("strength", 99, 10), ("strength", -5, 0), ("preserveDetails", 300, 100), ("reduceColorNoise", -20, 0)] {
        assert_eq!(run(key, given), run(key, used), "{key}={given}");
    }
}

#[test]
fn strict_extended_filters_reject_bad_fields_without_editing() {
    let numbers = [
        ("filter.blur.smartBlur", "radius", 0.1, 100.0),
        ("filter.blur.smartBlur", "threshold", 0.1, 100.0),
        ("filter.blur.shapeBlur", "radius", 5.0, 1000.0),
        ("filter.noise.reduceNoise", "strength", 0.0, 10.0),
        ("filter.noise.reduceNoise", "preserveDetails", 0.0, 100.0),
        ("filter.noise.reduceNoise", "reduceColorNoise", 0.0, 100.0),
        ("filter.noise.reduceNoise", "sharpenDetails", 0.0, 100.0),
    ];
    let specs = crate::filters_ext::specs();
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        for (id, key, min, max) in numbers {
            let doc = specs.iter().find(|spec| spec.id == id).unwrap().params;
            assert!(doc.contains(&format!("\"{key}\":{min}..{max}=")), "{id}.{key}");
            for value in [json!("3"), json!(true), Value::Null, json!([]), json!({}), json!(min - 0.01), json!(max + 0.01), json!(1e300)] {
                if value.as_f64().is_some_and(|v| clamped_in_script(id, key, v)) {
                    validate_params(id, &json!({key:value})).unwrap();
                } else {
                    rejected(&mut s, id, key, value);
                }
            }
            // Validate large endpoints without allocating large blur kernels.
            for value in [min, max] {
                validate_params(id, &json!({key:value})).unwrap();
            }
        }
        for id in STRICT_EXTENDED {
            for (key, value) in [("radus", json!(3)), ("layer", json!(false)), ("target", json!("typo")), ("coalesce", json!(false))] {
                rejected(&mut s, id, key, value);
            }
            for value in [json!([]), json!(false), json!(3), json!("params")] {
                assert!(matches!(validate_params(id, &value), Err(EngineError::BadParams { .. })));
            }
        }
        for value in [json!("true"), json!(1), Value::Null, json!([]), json!({})] {
            rejected(&mut s, "filter.noise.reduceNoise", "removeJpegArtifact", value);
        }
    }
    for value in [false, true] {
        validate_params("filter.noise.reduceNoise", &json!({"removeJpegArtifact":value})).unwrap();
    }
    for (id, key, allowed) in [
        ("filter.blur.smartBlur", "quality", "low|medium|high"),
        ("filter.blur.smartBlur", "mode", "normal|edgeOnly|overlayEdge"),
        ("filter.blur.shapeBlur", "shape", "circle|ring|square|diamond|triangle|hexagon|star|heart|cross"),
    ] {
        let doc = specs.iter().find(|spec| spec.id == id).unwrap().params;
        assert!(doc.contains(&format!("\"{key}\":\"{allowed}\"")), "{id}.{key}");
        let mut s = session(8);
        for value in [json!("typo"), json!(false), json!(1), Value::Null] {
            rejected(&mut s, id, key, value);
        }
        for value in allowed.split('|') {
            validate_params(id, &json!({key:value})).unwrap();
        }
    }
}

#[test]
fn strict_extended_filters_validate_before_floating_selection_commit_and_jobs() {
    let mut s = session(16);
    s.execute("select.rect", json!({"x":0,"y":0,"width":4,"height":4})).unwrap();
    s.execute("select.float", json!({"dx":8})).unwrap();
    for id in STRICT_EXTENDED {
        rejected(&mut s, id, "radus", json!(3));
        let doc = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.entries();
        let journal = s.journal.clone();
        let params = json!({"radus":3});
        assert!(matches!(s.start(id, params.clone()), Err(EngineError::BadParams { .. })));
        let spec = crate::commands::find(id).unwrap();
        assert!(matches!((spec.run)(&mut s, &params), Err(EngineError::BadParams { .. })));
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
        assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc));
        assert_eq!(s.active().unwrap().history.entries(), history);
        assert_eq!(s.journal, journal);
        assert!(s.jobs().is_empty());
    }
}

#[test]
fn strict_extended_filters_keep_defaults_targets_history_and_last_filter() {
    for depth in [8, 16, 32] {
        for id in STRICT_EXTENDED {
            let mut s = session(depth);
            if id == "filter.blur.smartBlur" && depth != 8 {
                assert!(!s.is_enabled(id));
                continue;
            }
            let layer = s.active().unwrap().active_layer.unwrap();
            // Reduce Noise is refused on the pixels of an RGB 32-bit document (#31762); its alpha target below still runs.
            let pixels_refused = depth == 32 && id == "filter.noise.reduceNoise";
            for params in [Value::Null, json!({}), json!({"layer":layer.0,"target":"pixels","coalesce":"extended"})] {
                if pixels_refused {
                    assert!(s.execute(id, params).unwrap_err().to_string().contains("32-bit"));
                    continue;
                }
                let before = s.active().unwrap().doc.clone();
                let history = s.active().unwrap().history.past_len();
                s.execute(id, params).unwrap();
                assert_eq!(s.active().unwrap().history.past_len(), history + 1);
                let after = s.active().unwrap().doc.clone();
                s.undo();
                assert_eq!(*s.active().unwrap().doc, *before);
                s.redo();
                assert_eq!(*s.active().unwrap().doc, *after);
            }
            if !pixels_refused {
                s.execute("filter.lastFilter", json!({})).unwrap();
            }
            // The session injects this target when editing an alpha channel.
            s.execute("channel.new", json!({"fill":"white"})).unwrap();
            s.execute(id, json!({})).unwrap();
        }
    }
}

#[test]
fn stored_extended_filter_records_still_decode_tolerantly() {
    use photocraft_algo::{BlurQuality, BlurShape, FilterParams, SmartBlurMode};
    let smart = crate::filters::params_for("filter.blur.smartBlur", &json!({"radius":-2,"threshold":900,"quality":"old","mode":false,"extra":true})).unwrap();
    assert!(matches!(smart, FilterParams::SmartBlur { radius: 0.1, threshold: 100.0, quality: BlurQuality::High, mode: SmartBlurMode::Normal }));
    let shape = crate::filters::params_for("filter.blur.shapeBlur", &json!({"radius":2000,"shape":"old"})).unwrap();
    assert!(matches!(shape, FilterParams::ShapeBlur { radius: 1000.0, shape: BlurShape::Circle }));
    let noise = crate::filters::params_for("filter.noise.reduceNoise", &json!({"strength":-1,"preserveDetails":101,"removeJpegArtifact":"yes"})).unwrap();
    assert!(matches!(noise, FilterParams::ReduceNoise { strength: 0.0, preserve_details: 100.0, remove_jpeg_artifact: false, .. }));
}

#[test]
fn invalid_filters_leave_floating_selection_and_background_jobs_alone() {
    let mut s = session(16);
    s.execute("select.rect", json!({"x":0,"y":0,"width":4,"height":4})).unwrap();
    s.execute("select.float", json!({"dx":8})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.entries();
    for params in [json!({"radius":"big"}), json!({"radus":3}), json!({"radius":5000}), json!({"radius":-4})] {
        assert!(s.start("filter.blur.gaussianBlur", params.clone()).is_err());
        let spec = crate::commands::find("filter.blur.gaussianBlur").unwrap();
        assert!((spec.run)(&mut s, &params).is_err());
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
        assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc));
        assert_eq!(s.active().unwrap().history.entries(), history);
        assert!(s.jobs().is_empty());
    }
}

#[test]
fn valid_filters_keep_defaults_explicit_targets_and_undo_redo() {
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        let layer = s.active().unwrap().active_layer.unwrap();
        let pixels = |s: &Session| s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 16, 12));
        let before = pixels(&s);
        for params in [Value::Null, json!({})] {
            let result = s.execute("filter.blur.gaussianBlur", params).unwrap();
            assert_eq!(result["filter"]["radius"], json!(1.0));
            assert_ne!(pixels(&s), before);
            s.undo();
            assert_eq!(pixels(&s), before);
        }
        s.execute("layer.new.layer", json!({})).unwrap();
        let other = s.active().unwrap().active_layer.unwrap();
        let result = s.execute("filter.blur.gaussianBlur", json!({"radius":3,"layer":layer.0,"target":"pixels","coalesce":"blur"})).unwrap();
        assert_eq!(result["filter"]["radius"], json!(3.0));
        let after = pixels(&s);
        assert_ne!(after, before);
        assert_eq!(s.active().unwrap().doc.layer(other).unwrap().surface().unwrap().tile_count(), 0);
        s.undo();
        assert_eq!(pixels(&s), before);
        s.redo();
        assert_eq!(pixels(&s), after);
    }
}

#[test]
fn injected_channel_targets_and_extended_filter_colours_keep_working() {
    let mut s = session(8);
    s.execute("channel.new", json!({"fill":"white"})).unwrap();
    let pixels = s.active().unwrap().doc.layers.clone();
    s.execute("filter.noise.addNoise", json!({"amount":40,"seed":2})).unwrap();
    assert_eq!(s.active().unwrap().doc.layers, pixels);
    assert!(s.active().unwrap().doc.channels[0].surface.read_region(Rect::new(0, 0, 16, 12)).iter().any(|&v| v < 0.99));
    s.execute("channel.target", json!({"channel":"composite"})).unwrap();
    s.tools.foreground = [0.0, 0.0, 1.0, 1.0];
    s.tools.background = [1.0, 0.0, 0.0, 1.0];
    let params = crate::filters_ext::prepare(&s, "filter.render.fibers", &json!({}));
    assert_eq!(params["foreground"], json!(s.tools.foreground));
    assert_eq!(params["background"], json!(s.tools.background));
    s.execute("filter.render.fibers", params).unwrap();
}

/// The finite single-range top-level params of every checked command's schema.
fn documented_ranges() -> Vec<(&'static str, String, f64, f64)> {
    crate::install().unwrap();
    let mut out = Vec::new();
    for spec in crate::commands::command_specs().iter().filter(|c| checked(c.id)) {
        let Some(schema) = crate::param_schema::of(spec) else { continue };
        for p in schema.params().filter(|p| p.keys.len() == 1) {
            if let Some((min, max)) = p.range()
                && max.is_finite()
                && min < max
                && !DIALOG_RANGES.contains(&(spec.id, p.key()))
            {
                out.push((spec.id, p.key().to_string(), min, max));
            }
        }
    }
    out
}

#[test]
fn every_documented_filter_and_adjustment_range_is_enforced_at_dispatch() {
    // #7597: the bounds come from the params doc alone, for every filter and adjustment.
    let ranges = documented_ranges();
    assert!(ranges.iter().filter(|r| r.0.starts_with("image.adjustments.")).count() > 20);
    assert!(ranges.iter().filter(|r| r.0.starts_with("filter.")).count() > 150);
    for (id, key, min, max) in ranges {
        let step = ((max - min) / 1000.0).max(1e-6);
        for v in [min, max] {
            validate_params(id, &json!({ key.clone(): v })).unwrap_or_else(|e| panic!("{id}.{key}={v}: {e}"));
        }
        for v in [min - step, max + step] {
            let result = validate_params(id, &json!({ key.clone(): v }));
            if clamped_in_script(id, &key, v) {
                result.unwrap();
            } else {
                let err = result.expect_err(&format!("{id}.{key}={v}")).to_string();
                assert!(err.contains(&key), "{err}");
            }
        }
        assert!(validate_params(id, &json!({ key.clone(): "1" })).is_err(), "{id}.{key}");
    }
}

#[test]
fn the_run_path_never_clamps_inside_a_documented_range() {
    // A clamp tighter than the doc silently ran a documented value as another (#7597). Records
    // (smart filters, PSD imports) may still decode wider than the doc.
    let mut narrower = Vec::new();
    for (id, key, min, max) in documented_ranges() {
        if crate::filters::params_for(id, &json!({})).is_none() {
            continue;
        }
        let step = ((max - min) / 100.0).min(1.0);
        let run = |v: f64| format!("{:?}", crate::filters::params_for(id, &json!({ key.clone(): v })));
        if run(min) == run(min + step) || run(max) == run(max - step) {
            narrower.push(format!("{id}.{key} {min}..{max}"));
        }
    }
    assert!(narrower.is_empty(), "{narrower:#?}");
}

/// `layer` accepts the same selectors `explicit_layer` already reads, including a recorded
/// Action's `{"name":...}` object (#15255). A boolean is still rejected.
#[test]
fn layer_params_accept_recorded_name_selectors() {
    crate::install().unwrap();
    for id in ["filter.blur.gaussianBlur", "image.adjustments.levels"] {
        for layer in [json!("Receiver"), json!(1), json!({"name": "Receiver"}), json!({"background": true})] {
            validate_params(id, &json!({"layer": layer})).unwrap_or_else(|e| panic!("{id} {layer}: {e}"));
        }
        let err = validate_params(id, &json!({"layer": false})).unwrap_err().to_string();
        assert!(err.contains("layer"), "{err}");
    }
}

#[test]
fn high_pass_clamps_scripted_radii_but_still_rejects_non_numbers() {
    const ID: &str = "filter.other.highPass";
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        for value in [json!("big"), json!(true), json!(false), Value::Null, json!([]), json!({})] {
            rejected(&mut s, ID, "radius", value);
        }
        let run = |params: Value| {
            let mut s = session(depth);
            let result = s.execute(ID, params).unwrap();
            let d = s.active().unwrap();
            let pixels = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(d.doc.bounds());
            (result["filter"]["radius"].as_f64().unwrap() as f32, pixels)
        };
        let low = run(json!({"radius": 0.1}));
        let high = run(json!({"radius": 1000}));
        assert_eq!((low.0, high.0), (0.1, 1000.0));
        assert_ne!(low.1, high.1);
        for radius in [-3.0, 0.0, 0.05, 0.09] {
            assert_eq!(run(json!({"radius": radius})), low, "{depth}-bit, {radius}");
        }
        for radius in [1000.01, 1001.0, 5000.0] {
            assert_eq!(run(json!({"radius": radius})), high, "{depth}-bit, {radius}");
        }
        assert_eq!(run(json!({})), run(json!({"radius": 10})));
    }
}
