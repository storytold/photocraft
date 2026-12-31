//! #32018: Smart Sharpen's Remove (Gaussian Blur, Lens Blur, Motion Blur) and Motion Blur's angle through the command.
//! A call or a stored filter without `remove` is the Gaussian filter it was.

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::filters::params_for;
use crate::{EngineError, Session};

const SMART_SHARPEN: &str = "filter.sharpen.smartSharpen";
const CANVAS: Rect = Rect::new(0, 0, 32, 12);

/// A document of `depth` bits whose layer has a vertical edge from level 64 to level 192 of 255 at column 16.
fn session(depth: u32) -> Session {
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
                        64.0 / 255.0
                    } else {
                        192.0 / 255.0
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

/// The red channel of the middle row from six pixels left of the edge, in levels of 255.
fn across(s: &Session, len: usize) -> Vec<f32> {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let n = surface.format().channels();
    surface.read_region(Rect::new(10, 6, 10 + len as i32, 7)).chunks_exact(n).map(|px| (px[0] * 255.0).round()).collect()
}

/// The filter a run used, from the command's reply.
fn ran_with(reply: &Value) -> Value {
    reply["filter"].clone()
}

/// The filter stored params render with.
fn renders_with(params: &Value) -> Value {
    serde_json::to_value(params_for(SMART_SHARPEN, params).expect("Smart Sharpen reads any params")).unwrap()
}

fn gaussian(amount: f64, radius: f64, reduce_noise: f64) -> Value {
    json!({"filter": "smartSharpen", "amount": amount, "radius": radius, "reduceNoise": reduce_noise})
}

fn removing(blur: &str, amount: f64, radius: f64, reduce_noise: f64, angle: f64) -> Value {
    json!({"filter": "smartSharpenRemove", "amount": amount, "radius": radius, "reduceNoise": reduce_noise, "blur": blur, "angle": angle})
}

#[test]
fn the_remove_menu_lists_the_three_blurs_in_order_and_the_angle_runs_from_minus_360_to_360() {
    crate::install().unwrap();
    let spec = crate::commands::find(SMART_SHARPEN).expect("Smart Sharpen is a command");
    assert!(spec.params.contains(r#""remove":"gaussianBlur|lensBlur|motionBlur"="gaussianBlur""#), "{}", spec.params);
    assert!(spec.params.contains(r#""angle":-360..360=0"#), "{}", spec.params);
}

/// The measured rows of #32018 come out of the command within 2 levels at every depth.
#[test]
fn the_measured_edges_come_out_of_the_command_at_every_depth() {
    let rows: [(Value, &[f32]); 4] = [
        (
            json!({"amount": 100, "radius": 3, "reduceNoise": 0, "remove": "lensBlur"}),
            &[64., 64., 64., 63., 49., 26., 238., 210., 194., 191., 192., 192., 192.],
        ),
        (json!({"amount": 100, "radius": 3, "reduceNoise": 0, "remove": "motionBlur", "angle": 0}), &[64., 64., 64., 66., 55., 22., 222., 191., 192.]),
        (json!({"amount": 100, "radius": 3, "reduceNoise": 0, "remove": "motionBlur", "angle": 90}), &[64., 64., 64., 64., 64., 64., 192., 192., 192.]),
        (json!({"amount": 200, "radius": 1, "reduceNoise": 10, "remove": "lensBlur"}), &[64., 64., 64., 64., 67., 30., 251., 186., 192.]),
    ];
    for depth in [8, 16, 32] {
        for (params, want) in &rows {
            let mut s = session(depth);
            s.execute(SMART_SHARPEN, params.clone()).unwrap();
            let got = across(&s, want.len());
            let worst = got.iter().zip(*want).map(|(g, w)| (g - w).abs()).fold(0.0, |worst: f32, d: f32| if d.is_nan() { f32::INFINITY } else { worst.max(d) });
            assert!(worst <= 2.0, "{params} at {depth} bits: {got:?}, measured {want:?}");
        }
    }
}

#[test]
fn each_blur_runs_its_own_filter_and_undoes_in_one_step() {
    let mut s = session(8);
    let before = pixels(&s);
    let reply = s.execute(SMART_SHARPEN, json!({"amount": 150, "radius": 2, "remove": "lensBlur", "angle": 30})).unwrap();
    assert_eq!(ran_with(&reply), removing("lens", 150.0, 2.0, 10.0, 0.0), "the angle counts for Motion Blur alone");
    let lens = pixels(&s);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(pixels(&s), before, "one undo step");

    let reply = s.execute(SMART_SHARPEN, json!({"amount": 150, "radius": 2, "remove": "motionBlur", "angle": -30})).unwrap();
    assert_eq!(ran_with(&reply), removing("motion", 150.0, 2.0, 10.0, -30.0));
    let motion = pixels(&s);
    s.execute("edit.undo", json!({})).unwrap();

    let reply = s.execute(SMART_SHARPEN, json!({"amount": 150, "radius": 2, "remove": "gaussianBlur", "angle": 30})).unwrap();
    assert_eq!(ran_with(&reply), gaussian(150.0, 2.0, 10.0));
    let gaussian = pixels(&s);
    assert!(lens != before && motion != before && gaussian != before);
    assert!(lens != gaussian && motion != gaussian && lens != motion);
}

/// A call without `remove` is the Gaussian filter, pixel for pixel what it was with the setting named.
#[test]
fn a_call_without_remove_keeps_the_gaussian_filter() {
    for depth in [8, 16, 32] {
        let mut plain = session(depth);
        let reply = plain.execute(SMART_SHARPEN, json!({"amount": 120, "radius": 2.5, "reduceNoise": 5})).unwrap();
        assert_eq!(ran_with(&reply), gaussian(120.0, 2.5, 5.0));
        let mut named = session(depth);
        named.execute(SMART_SHARPEN, json!({"amount": 120, "radius": 2.5, "reduceNoise": 5, "remove": "gaussianBlur"})).unwrap();
        assert_eq!(pixels(&plain), pixels(&named), "{depth} bits");
    }
    assert_eq!(renders_with(&json!({})), gaussian(100.0, 1.0, 10.0));
    assert_eq!(renders_with(&Value::Null), gaussian(100.0, 1.0, 10.0));
    // A stored `remove` this version does not know reads as the Gaussian filter instead of failing the document.
    assert_eq!(renders_with(&json!({"remove": "boxBlur"})), gaussian(100.0, 1.0, 10.0));
    assert_eq!(renders_with(&json!({"remove": 3})), gaussian(100.0, 1.0, 10.0));
    // The stored forms of the two new blurs.
    assert_eq!(renders_with(&json!({"remove": "lensBlur", "angle": 30})), removing("lens", 100.0, 1.0, 10.0, 0.0));
    assert_eq!(renders_with(&json!({"remove": "motionBlur", "angle": 30})), removing("motion", 100.0, 1.0, 10.0, 30.0));
}

/// A smart filter stored before the setting existed renders as Gaussian; a new one stores what it was given.
#[test]
fn smart_filters_keep_their_blur() {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(SMART_SHARPEN, json!({"amount": 150, "radius": 2})).unwrap();
    s.execute(SMART_SHARPEN, json!({"amount": 150, "radius": 2, "remove": "motionBlur", "angle": 45})).unwrap();
    let st = s.active().unwrap();
    let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    assert_eq!(sm.smart_filters.len(), 2);
    let old = &sm.smart_filters[0].params;
    assert!(old.get("remove").is_none_or(|r| r == "gaussianBlur"), "{old}");
    assert_eq!(renders_with(old), gaussian(150.0, 2.0, 10.0));
    let new = &sm.smart_filters[1].params;
    assert_eq!((&new["remove"], &new["angle"]), (&json!("motionBlur"), &json!(45)), "{new}");
    assert_eq!(renders_with(new), removing("motion", 150.0, 2.0, 10.0, 45.0));
}

/// Values the command does not know are errors that leave the layer alone, not a crash or a silent Gaussian run.
#[test]
fn unknown_values_are_errors() {
    for bad in [
        json!({"remove": "no-such-blur"}),
        json!({"remove": "lens"}),
        json!({"remove": "LensBlur"}),
        json!({"remove": ""}),
        json!({"remove": 1}),
        json!({"remove": true}),
        json!({"remove": ["lensBlur"]}),
        json!({"remove": "motionBlur", "angle": 361}),
        json!({"remove": "motionBlur", "angle": -360.5}),
        json!({"remove": "motionBlur", "angle": 1e30}),
        json!({"remove": "motionBlur", "angle": "30"}),
        json!({"angle": []}),
        json!({"remove": "lensBlur", "radius": 1e9}),
        json!({"remove": "lensBlur", "amount": 0}),
        json!({"moreAccurate": "yes"}),
        json!({"blur": "lensBlur"}),
    ] {
        let mut s = session(8);
        let before = pixels(&s);
        let result = s.execute(SMART_SHARPEN, bad.clone());
        assert!(matches!(result, Err(EngineError::BadParams { .. })), "{bad}: {result:?}");
        assert_eq!(pixels(&s), before, "{bad} must leave the layer alone");
    }
    // The ends of every range run and stay finite.
    for good in [
        json!({"remove": "lensBlur", "radius": 64}),
        json!({"remove": "lensBlur", "radius": 0.1, "amount": 500}),
        json!({"remove": "motionBlur", "radius": 64, "angle": -360}),
        json!({"remove": "motionBlur", "radius": 0.1, "angle": 360}),
        json!({"remove": "motionBlur", "angle": 12.5}),
    ] {
        for depth in [8, 32] {
            let mut s = session(depth);
            s.execute(SMART_SHARPEN, good.clone()).unwrap();
            assert!(pixels(&s).iter().all(|v| v.is_finite()), "{good} at {depth} bits");
        }
    }
}
