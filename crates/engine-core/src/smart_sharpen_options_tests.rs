//! #32022 and #32024: Smart Sharpen's Shadows / Highlights fades, Use Legacy and More Accurate through the command.
//! A call or a stored filter without them is the filter it was.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::filters::params_for;
use crate::{EngineError, Session};

const SMART_SHARPEN: &str = "filter.sharpen.smartSharpen";
const CANVAS: Rect = Rect::new(0, 0, 32, 12);

/// A document of `depth` bits whose layer has a vertical edge from level `low` to level `high` of 255 at column 16.
fn session(depth: u32, low: f32, high: f32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({ "width": 32, "height": 12, "depth": depth })).unwrap();
    s.edit("edge", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let n = surface.format().channels();
        let data: Vec<f32> = (0..12)
            .flat_map(|_| 0..32)
            .flat_map(|x| {
                (0..n).map(move |c| {
                    if c == 3 {
                        1.0
                    } else if x < 16 {
                        low / 255.0
                    } else {
                        high / 255.0
                    }
                })
            })
            .collect();
        surface.write_region(CANVAS, &data);
        Ok(())
    })
    .unwrap();
    s
}

fn pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(CANVAS)
}

/// The red channel of the middle row from `before` pixels left of the edge, in levels of 255 as 8 bits hold them.
fn across(s: &Session, before: i32, len: usize) -> Vec<f32> {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let n = surface.format().channels();
    surface.read_region(Rect::new(16 - before, 6, 16 - before + len as i32, 7)).chunks_exact(n).map(|px| (px[0] * 255.0).round().clamp(0.0, 255.0)).collect()
}

/// The row the command leaves on an edge, at `depth` bits.
fn row(depth: u32, low: f32, high: f32, params: Value, before: i32, len: usize) -> Vec<f32> {
    let mut s = session(depth, low, high);
    s.execute(SMART_SHARPEN, params).unwrap();
    across(&s, before, len)
}

fn assert_row(params: Value, low: f32, high: f32, before: i32, want: &[f32]) {
    for depth in [8, 16, 32] {
        let got = row(depth, low, high, params.clone(), before, want.len());
        let worst = got.iter().zip(want).map(|(g, w)| (g - w).abs()).fold(0.0f32, f32::max);
        assert!(worst <= 2.0, "{params} on {low}/{high} at {depth} bits: {got:?} is {worst} levels from {want:?}");
    }
}

/// The filter stored params render with.
fn renders_with(params: &Value) -> Value {
    serde_json::to_value(params_for(SMART_SHARPEN, params).expect("Smart Sharpen reads any params")).unwrap()
}

/// The settings the issues' edges were measured with.
fn measured(more: Value) -> Value {
    let mut p = json!({"amount": 100, "radius": 3, "reduceNoise": 0, "remove": "lensBlur"});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    p
}

#[test]
fn the_params_doc_lists_the_settings_with_their_ranges_and_defaults() {
    crate::install().unwrap();
    let spec = crate::commands::find(SMART_SHARPEN).expect("Smart Sharpen is a command");
    for part in [
        r#""useLegacy":bool"#,
        r#""moreAccurate":bool"#,
        r#""shadowFade":0..100=0"#,
        r#""shadowWidth":0..100=50"#,
        r#""shadowRadius":1..100=1"#,
        r#""highlightFade":0..100=0"#,
        r#""highlightWidth":0..100=50"#,
        r#""highlightRadius":1..100=1"#,
    ] {
        assert!(spec.params.contains(part), "{part} in {}", spec.params);
    }
}

/// #32022's measured edges come out of the command at every depth.
#[test]
fn the_fades_meet_the_measured_edges_through_the_command() {
    assert_row(measured(json!({"shadowFade": 100, "shadowWidth": 50})), 20.0, 60.0, 2, &[19.0, 17.0, 67.0, 63.0, 61.0]);
    assert_row(measured(json!({"shadowFade": 100, "shadowWidth": 100})), 64.0, 192.0, 2, &[60.0, 54.0, 226.0, 205.0]);
    assert_row(measured(json!({"highlightFade": 100, "highlightWidth": 50})), 195.0, 235.0, 2, &[192.0, 189.0, 238.0, 236.0, 235.0]);
    assert_row(measured(json!({"highlightFade": 100, "highlightWidth": 100})), 64.0, 192.0, 2, &[53.0, 36.0, 204.0, 197.0]);
}

/// #32024's measured edges come out of the command at every depth.
#[test]
fn use_legacy_meets_the_measured_edges_through_the_command() {
    assert_row(measured(json!({"useLegacy": true})), 64.0, 192.0, 6, &[64.0, 64.0, 64.0, 53.0, 34.0, 12.0, 244.0, 222.0, 203.0, 192.0]);
    assert_row(
        measured(json!({"useLegacy": true, "moreAccurate": true})),
        64.0,
        192.0,
        6,
        &[64.0, 68.0, 74.0, 53.0, 13.0, 0.0, 255.0, 243.0, 203.0, 182.0, 188.0, 192.0, 192.0],
    );
    assert_row(
        json!({"amount": 100, "radius": 3, "remove": "gaussianBlur", "useLegacy": true}),
        20.0,
        60.0,
        6,
        &[19.0, 18.0, 15.0, 12.0, 8.0, 3.0, 77.0, 72.0, 68.0, 65.0, 62.0, 61.0, 60.0],
    );
}

/// Each Fade Amount at 0 is the filter without the section, for every blur; a fade changes the result, and one
/// undo takes the whole run back.
#[test]
fn fades_of_zero_change_nothing_and_a_fade_runs_in_one_step() {
    for remove in ["gaussianBlur", "lensBlur", "motionBlur"] {
        let base = json!({"amount": 150, "radius": 2, "remove": remove});
        let with = |more: Value| {
            let mut p = base.clone();
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            p
        };
        let run = |p: Value| {
            let mut s = session(8, 64.0, 192.0);
            s.execute(SMART_SHARPEN, p).unwrap();
            pixels(&s)
        };
        let plain = run(base.clone());
        let idle = with(json!({"shadowFade": 0, "shadowWidth": 100, "shadowRadius": 40, "highlightFade": 0, "highlightWidth": 0, "highlightRadius": 100}));
        assert!(run(idle) == plain, "{remove}: a Fade Amount of 0 changed the result");
        assert!(run(with(json!({"shadowFade": 0, "highlightFade": 0}))) == plain, "{remove}");

        let mut s = session(8, 64.0, 192.0);
        let before = pixels(&s);
        s.execute(SMART_SHARPEN, with(json!({"shadowFade": 100, "shadowWidth": 100}))).unwrap();
        let faded = pixels(&s);
        assert!(faded != plain && faded != before, "{remove}: the fade did nothing");
        s.execute("edit.undo", json!({})).unwrap();
        assert!(pixels(&s) == before, "{remove}: one undo takes the run back");
    }
}

/// A call without the settings renders with the filter it always did, and the settings reach the filter as given.
#[test]
fn stored_params_render_with_the_filter_they_had() {
    assert_eq!(
        renders_with(&json!({"amount": 150, "radius": 2, "reduceNoise": 20})),
        json!({"filter": "smartSharpen", "amount": 150.0, "radius": 2.0, "reduceNoise": 20.0})
    );
    assert_eq!(
        renders_with(&json!({"amount": 150, "radius": 2, "reduceNoise": 20, "remove": "lensBlur"})),
        json!({"filter": "smartSharpenRemove", "amount": 150.0, "radius": 2.0, "reduceNoise": 20.0, "blur": "lens", "angle": 0.0})
    );
    // The dialog sends every setting: with its start values the filter is the same one.
    let untouched = json!({"useLegacy": false, "moreAccurate": false, "shadowFade": 0, "shadowWidth": 50, "shadowRadius": 1, "highlightFade": 0, "highlightWidth": 50, "highlightRadius": 1});
    for base in
        [json!({"amount": 150, "radius": 2, "reduceNoise": 20}), json!({"amount": 150, "radius": 2, "reduceNoise": 20, "remove": "motionBlur", "angle": 30})]
    {
        let mut all = base.clone();
        all.as_object_mut().unwrap().extend(untouched.as_object().unwrap().clone());
        assert_eq!(renders_with(&all), renders_with(&base), "{base}");
    }
    // Use Legacy: no Reduce Noise; Gaussian Blur is the Gaussian filter without it.
    assert_eq!(
        renders_with(&json!({"amount": 150, "radius": 2, "reduceNoise": 20, "useLegacy": true})),
        json!({"filter": "smartSharpen", "amount": 150.0, "radius": 2.0, "reduceNoise": 0.0})
    );
    let older = renders_with(&json!({"amount": 150, "radius": 2, "reduceNoise": 20, "remove": "lensBlur", "useLegacy": true, "moreAccurate": true}));
    assert_eq!((&older["reduceNoise"], &older["options"]["legacy"], &older["options"]["moreAccurate"]), (&json!(0.0), &json!(true), &json!(true)));
    // More Accurate without Use Legacy is nothing, as the menu greys it.
    assert_eq!(
        renders_with(&json!({"remove": "lensBlur", "moreAccurate": true})),
        renders_with(&json!({"remove": "lensBlur"})),
        "More Accurate belongs to the older variant"
    );
    // The fades, with Gaussian Blur too.
    let faded = renders_with(&json!({"shadowFade": 35, "shadowWidth": 80, "shadowRadius": 7, "highlightFade": 100}));
    assert_eq!((&faded["filter"], &faded["blur"]), (&json!("smartSharpenRemove"), &json!("gaussian")));
    assert_eq!(faded["options"]["shadows"], json!({"amount": 35.0, "width": 80.0, "radius": 7.0}));
    assert_eq!(faded["options"]["highlights"], json!({"amount": 100.0, "width": 50.0, "radius": 1.0}));
}

/// Reduce Noise has no effect with Use Legacy, for every blur.
#[test]
fn reduce_noise_has_no_effect_with_use_legacy() {
    for remove in ["gaussianBlur", "lensBlur", "motionBlur"] {
        let run = |legacy: bool, noise: u32| {
            let mut s = session(8, 100.0, 104.0);
            s.execute(SMART_SHARPEN, json!({"amount": 300, "radius": 2, "remove": remove, "useLegacy": legacy, "reduceNoise": noise})).unwrap();
            pixels(&s)
        };
        assert!(run(true, 0) == run(true, 100), "{remove}");
        assert!(run(false, 0) != run(false, 100), "{remove}: the newer variant's Reduce Noise counts");
    }
}

/// A value outside a range or of the wrong type is an error and leaves the layer alone; the ends of the ranges run.
#[test]
fn values_outside_the_ranges_are_errors() {
    for bad in [
        json!({"useLegacy": "yes"}),
        json!({"useLegacy": 1}),
        json!({"moreAccurate": 0}),
        json!({"shadowFade": -1}),
        json!({"shadowFade": 101}),
        json!({"shadowWidth": 100.5}),
        json!({"shadowRadius": 0}),
        json!({"shadowRadius": 101}),
        json!({"highlightFade": "all"}),
        json!({"highlightWidth": -0.1}),
        json!({"highlightRadius": 1e9}),
        json!({"highlightRadius": []}),
        json!({"shadowsFade": 10}),
        json!({"legacy": true}),
    ] {
        let mut s = session(8, 64.0, 192.0);
        let before = pixels(&s);
        let result = s.execute(SMART_SHARPEN, bad.clone());
        assert!(matches!(result, Err(EngineError::BadParams { .. })), "{bad}: {result:?}");
        assert_eq!(pixels(&s), before, "{bad} must leave the layer alone");
    }
    for good in [
        json!({"useLegacy": true, "moreAccurate": true, "remove": "lensBlur", "radius": 64, "amount": 500}),
        json!({"useLegacy": true, "remove": "motionBlur", "angle": -360}),
        json!({"shadowFade": 100, "shadowWidth": 0, "shadowRadius": 100, "highlightFade": 100, "highlightWidth": 100, "highlightRadius": 1}),
        json!({"remove": "lensBlur", "shadowFade": 0.5, "shadowWidth": 99.5}),
    ] {
        for depth in [8, 32] {
            let mut s = session(depth, 64.0, 192.0);
            s.execute(SMART_SHARPEN, good.clone()).unwrap();
            assert!(pixels(&s).iter().all(|v| v.is_finite()), "{good} at {depth} bits");
        }
    }
}

/// A smart filter keeps the settings it was given and renders with them.
#[test]
fn smart_filters_keep_their_settings() {
    use photocraft_doc::LayerContent;
    let params = json!({"amount": 120, "radius": 3, "remove": "lensBlur", "useLegacy": true, "moreAccurate": true, "shadowFade": 40, "highlightWidth": 20});
    let mut s = session(8, 64.0, 192.0);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(SMART_SHARPEN, params.clone()).unwrap();
    let st = s.active().unwrap();
    let LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    assert_eq!(smart.smart_filters.len(), 1);
    let stored = &smart.smart_filters[0];
    assert_eq!(stored.command, SMART_SHARPEN);
    for (key, value) in params.as_object().unwrap() {
        assert_eq!(&stored.params[key], value, "{key}");
    }
    assert_eq!(stored.params["remove"], json!("lensBlur"));
    let renders = renders_with(&stored.params);
    assert_eq!(renders["options"]["legacy"], json!(true));
    assert_eq!(renders["options"]["shadows"]["amount"], json!(40.0));
}
