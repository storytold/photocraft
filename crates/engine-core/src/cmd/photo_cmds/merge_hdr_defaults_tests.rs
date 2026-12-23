//! Merge to HDR Pro's defaults and ranges (#14016): 16 Bit by default,
//! Local Adaptation Gamma up to 9.99, Exposure and Gamma's Gamma up to 9.

#![cfg(not(target_arch = "wasm32"))]

use super::*;

const W: usize = 48;
const H: usize = 32;

/// Three exposures (EV 0, 2, 4) of a ramp with texture, as 8-bit documents.
fn session() -> Session {
    let mut s = crate::session();
    for (k, dt) in [1.0f32, 4.0, 16.0].into_iter().enumerate() {
        let mut d = Document::new(format!("e{k}"), Size::new(W as u32, H as u32), ColorMode::Rgb, SampleType::U8);
        let fmt = d.pixel_format();
        let n = fmt.channels();
        let mut data = vec![0.0f32; W * H * n];
        for (i, o) in data.chunks_exact_mut(n).enumerate() {
            let (x, y) = ((i % W) as f32 / W as f32, (i / W) as f32);
            let r = 0.004 * 2f32.powf(x * 9.0) * (1.0 + 0.2 * (y * 0.5).sin());
            let v = (r * dt).min(1.0).powf(0.45);
            photocraft_raster::from_rgba_into(&fmt, [v, v * 0.9, v * 0.8, 1.0], o);
        }
        let mut surf = Surface::new(fmt);
        surf.write_region(Rect::new(0, 0, W as i32, H as i32), &data);
        d.layers.push(Layer::new("Background", LayerContent::Raster(surf)));
        s.add_document(d, None);
    }
    s
}

/// The merge with `extra` params on top of the exposures; the result's depth and 8-bit levels.
fn merged(extra: Value) -> (SampleType, Vec<i32>) {
    let mut s = session();
    let mut p = json!({"useOpenDocuments": true, "exposures": [0, 2, 4], "align": false});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    s.execute("file.automate.mergeToHdrPro", p).unwrap();
    let d = &s.active().unwrap().doc;
    let surf = d.layers[0].surface().unwrap();
    let levels = (0..W * H).flat_map(|i| surf.rgba((i % W) as i32, (i / W) as i32)).map(|v| (v * 255.0).round() as i32).collect();
    (d.depth, levels)
}

#[test]
fn the_mode_defaults_to_16_bit() {
    assert_eq!(merged(json!({"method": "exposureGamma"})).0, SampleType::U16);
    assert_eq!(merged(json!({"mode": "32"})).0, SampleType::F32);
}

#[test]
fn gamma_reaches_further_than_it_used_to() {
    // Local Adaptation: Gamma 5 is no longer cut to 2.
    let (_, five) = merged(json!({"gamma": 5}));
    let (_, two) = merged(json!({"gamma": 2}));
    assert_ne!(five, two, "gamma 5 differs from gamma 2");
    // Exposure and Gamma: up to 9, silently clamped past it.
    let eg = |g: f64| merged(json!({"method": "exposureGamma", "gamma": g})).1;
    assert_ne!(eg(5.0), eg(2.0));
    assert_eq!(eg(20.0), eg(9.0), "past 9 the value is clamped");
}

#[test]
fn the_documented_mode_is_three_choices_with_a_separate_default() {
    // `"mode":"32|16|8=16"` would read as choices 32, 16 and `8=16` with no default.
    let _ = crate::session();
    let schema = crate::param_schema::of(crate::commands::find("file.automate.mergeToHdrPro").unwrap()).unwrap();
    let mode = schema.params().find(|p| p.key() == "mode").expect("mode is documented");
    let [crate::param_schema::Kind::Choice(allowed)] = mode.kinds.as_slice() else { panic!("mode is a choice: {:?}", mode.kinds) };
    assert_eq!(allowed.as_slice(), ["32", "16", "8"]);
    assert!(mode.default().is_some(), "the default is declared outside the choices");
}
