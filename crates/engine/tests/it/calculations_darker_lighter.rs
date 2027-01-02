//! Image > Calculations with Darker Color and Lighter Color (#14513).

use photocraft_engine::{EngineError, Result, Session};
use serde_json::json;

fn setup_reference_doc() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 300, "height": 30, "depth": 8, "name": "target"})).unwrap();

    // Wider than one raster tile (256 px). Background: left half x 0..150 RGB 200/100/50, right half x 150..300 RGB 50/150/250.
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 150, "height": 30, "mode": "replace"})).unwrap();
    s.execute("edit.fill", json!({"color": "#c86432"})).unwrap();
    s.execute("select.rect", json!({"x": 150, "y": 0, "width": 150, "height": 30, "mode": "replace"})).unwrap();
    s.execute("edit.fill", json!({"color": "#3296fa"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();

    // Layer "Top": 10x10 square at (145, 10) of 0/255/0 at alpha 128.
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.execute("select.rect", json!({"x": 145, "y": 10, "width": 10, "height": 10, "mode": "replace"})).unwrap();
    s.execute("edit.fill", json!({"color": "#00ff00", "opacity": 128.0 * 100.0 / 255.0})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();

    // Layer "Masked": solid red with a layer mask showing only the left half.
    s.execute("layer.new.layer", json!({"name": "Masked"})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 150, "height": 30, "mode": "replace"})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();

    // Alpha 1 mask: white rectangle (0,0)-(150,15), black elsewhere.
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 150, "height": 15, "mode": "replace"})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();

    s
}

fn sample_u8(s: &Session, chan_idx: usize) -> [u8; 4] {
    let ch = &s.active().unwrap().doc.channels[chan_idx].surface;
    let pts = [(5, 5), (290, 5), (5, 20), (152, 15)];
    pts.map(|(x, y)| (ch.sample_channel(x, y, 0).clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn run_calc(s: &mut Session, blending: &str, opacity: Option<f64>, mask_invert: Option<bool>) -> Result<[u8; 4]> {
    let mut p = json!({
        "source1": {"layer": "merged", "channel": "red"},
        "source2": {"layer": {"background": true}, "channel": "green"},
        "blending": blending,
        "result": "newChannel"
    });
    if let Some(op) = opacity {
        p["opacity"] = json!(op);
    }
    if let Some(inv) = mask_invert {
        p["mask"] = json!({"channel": "Alpha 1", "invert": inv});
    }
    let r = s.execute("image.calculations", p)?;
    let idx = r["channel"].as_u64().unwrap() as usize;
    Ok(sample_u8(s, idx))
}

#[test]
fn darker_and_lighter_color_match_normal_at_full_opacity() {
    let mut s = setup_reference_doc();

    assert_eq!(run_calc(&mut s, "normal", None, None).unwrap(), [255, 50, 255, 25]);
    assert_eq!(run_calc(&mut s, "darkerColor", None, None).unwrap(), [255, 50, 255, 25]);
    assert_eq!(run_calc(&mut s, "lighterColor", None, None).unwrap(), [255, 50, 255, 25]);
    assert_eq!(run_calc(&mut s, "Darker Color", None, None).unwrap(), [255, 50, 255, 25]);
    assert_eq!(run_calc(&mut s, "Lighter Color", None, None).unwrap(), [255, 50, 255, 25]);

    // Contrast with Darken and Lighten to prove it is Normal, not Darken/Lighten.
    assert_eq!(run_calc(&mut s, "darken", None, None).unwrap(), [100, 50, 100, 25]);
    assert_eq!(run_calc(&mut s, "lighten", None, None).unwrap(), [255, 150, 255, 150]);
}

#[test]
fn darker_and_lighter_color_match_normal_with_opacity_and_mask() {
    let mut s = setup_reference_doc();

    // 50% opacity
    let normal_50 = run_calc(&mut s, "normal", Some(50.0), None).unwrap();
    assert_eq!(normal_50, [178, 100, 178, 87]);
    assert_eq!(run_calc(&mut s, "darkerColor", Some(50.0), None).unwrap(), normal_50);
    assert_eq!(run_calc(&mut s, "lighterColor", Some(50.0), None).unwrap(), normal_50);

    // Mask "Alpha 1" (plain)
    let normal_mask = run_calc(&mut s, "normal", None, Some(false)).unwrap();
    assert_eq!(normal_mask, [255, 150, 100, 150]);
    assert_eq!(run_calc(&mut s, "darkerColor", None, Some(false)).unwrap(), normal_mask);
    assert_eq!(run_calc(&mut s, "lighterColor", None, Some(false)).unwrap(), normal_mask);

    // Mask "Alpha 1" (inverted)
    let normal_mask_inv = run_calc(&mut s, "normal", None, Some(true)).unwrap();
    assert_eq!(normal_mask_inv, [100, 50, 255, 25]);
    assert_eq!(run_calc(&mut s, "darkerColor", None, Some(true)).unwrap(), normal_mask_inv);
    assert_eq!(run_calc(&mut s, "lighterColor", None, Some(true)).unwrap(), normal_mask_inv);
}

#[test]
fn unknown_blending_still_errors_and_apply_image_unchanged() {
    let mut s = setup_reference_doc();

    let unsupported = |cmd: &str, name: &str| EngineError::BadParams { cmd: cmd.into(), msg: format!("unsupported blending `{name}`") };

    assert_eq!(run_calc(&mut s, "notABlendMode", None, None).unwrap_err(), unsupported("image.calculations", "notablendmode"));

    // Normal is Calculations' own reading: onto one channel Apply Image takes Darken and Lighten (#14478).
    s.execute("layer.select", json!({"layer": {"background": true}})).unwrap();
    let mut apply = |blending: &str| {
        let source = json!({"layer": "merged", "channel": "red", "invert": true});
        s.execute("image.applyImage", json!({"source": source, "blending": blending, "target": {"channel": 0}})).unwrap();
        let got = sample_u8(&s, 0);
        s.undo();
        got
    };
    let normal = apply("normal");
    for (blending, single) in [("darkerColor", "darken"), ("lighterColor", "lighten")] {
        let got = apply(blending);
        assert_eq!(got, apply(single), "{blending}");
        assert_ne!(got, normal, "{blending}");
    }
}

#[test]
fn darker_and_lighter_color_are_refused_for_unmeasured_sources() {
    let unsupported = |name: &str| EngineError::BadParams { cmd: "image.calculations".into(), msg: format!("unsupported blending `{name}`") };
    for (mode, depth) in [("rgb", 16), ("rgb", 32), ("gray", 16), ("cmyk", 8), ("lab", 8)] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
        for (blending, name) in [("darkerColor", "darkercolor"), ("lighterColor", "lightercolor")] {
            let p = json!({"source1": {}, "source2": {}, "blending": blending});
            assert_eq!(s.execute("image.calculations", p).unwrap_err(), unsupported(name), "{mode} {depth}-bit");
        }
        // Normal keeps working there.
        s.execute("image.calculations", json!({"source1": {}, "source2": {}, "blending": "normal"})).unwrap();
    }
}

#[test]
fn darker_and_lighter_color_are_refused_for_indexed_multichannel_duotone_and_bitmap() {
    let unsupported = |name: &str| EngineError::BadParams { cmd: "image.calculations".into(), msg: format!("unsupported blending `{name}`") };
    let converts = [
        ("rgb", "image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})),
        ("rgb", "image.mode.multichannel", json!({})),
        ("gray", "image.mode.duotone", json!({"type": "monotone"})),
        ("gray", "image.mode.bitmap", json!({"method": "threshold"})),
    ];
    for (mode, cmd, params) in converts {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": 8, "background": "white"})).unwrap();
        s.execute(cmd, params).unwrap();
        for (blending, name) in [("darkerColor", "darkercolor"), ("lighterColor", "lightercolor")] {
            let p = json!({"source1": {}, "source2": {}, "blending": blending});
            assert_eq!(s.execute("image.calculations", p).unwrap_err(), unsupported(name), "{cmd}");
        }
    }
}
