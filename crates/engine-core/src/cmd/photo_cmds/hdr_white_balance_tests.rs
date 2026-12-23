//! #18562: Merge to HDR Pro keeps a bracket's white balance at every source depth and every
//! output mode. The bracket comes from a camera whose tone curve has more contrast than sRGB, as
//! camera JPEGs do; the merge used to scale its radiance per channel and gave greys a colour cast.

use super::*;

const W: usize = 160;
const H: usize = 120;

fn srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn linear(v: f32) -> f32 {
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// The camera: sRGB with extra contrast.
fn camera(lin: f32) -> f32 {
    let d = srgb(lin.clamp(0.0, 1.0));
    d - 0.1 * (std::f32::consts::TAU * d).sin()
}

/// A grey ramp (x < 30) beside a blue sky over green-grey hills, in linear light.
fn scene() -> Vec<[f32; 3]> {
    (0..W * H)
        .map(|i| {
            let (x, y) = (i % W, i / W);
            let n = ((x * 7 + y * 13) % 11) as f32 / 110.0;
            if x < 30 {
                [linear(0.05 + 0.9 * y as f32 / H as f32); 3]
            } else if y < 60 {
                [linear(0.35 + n), linear(0.55 + n), linear(0.88)]
            } else {
                [linear(0.30 + n), linear(0.36 + n), linear(0.33 + n)]
            }
        })
        .collect()
}

fn source(name: &str, ev: f32, depth: SampleType) -> Document {
    let px: Vec<[f32; 4]> = scene().iter().map(|c| c.map(|v| (camera(v * 2f32.powf(ev)) * 255.0).round() / 255.0)).map(|[r, g, b]| [r, g, b, 1.0]).collect();
    let mut d = Document::new(name, Size::new(W as u32, H as u32), ColorMode::Rgb, depth);
    let fmt = d.pixel_format();
    let n = fmt.channels();
    let mut data = vec![0.0f32; W * H * n];
    for (q, o) in px.iter().zip(data.chunks_exact_mut(n)) {
        photocraft_raster::from_rgba_into(&fmt, *q, o);
    }
    let mut s = Surface::new(fmt);
    s.write_region(Rect::new(0, 0, W as i32, H as i32), &data);
    d.layers.push(Layer::new("Background", LayerContent::Raster(s)));
    d
}

/// Mean RGB of the grey ramp's middle rows in the active document.
fn grey_mean(s: &Session) -> [f64; 3] {
    let d = &s.active().unwrap().doc;
    let l = d.layers[0].surface().unwrap();
    let mut m = [0.0f64; 3];
    for y in 40..80 {
        for x in 0..30 {
            let q = l.rgba(x, y);
            for c in 0..3 {
                m[c] += f64::from(q[c]);
            }
        }
    }
    m.map(|v| v / (40.0 * 30.0))
}

#[test]
fn a_grey_ramp_stays_neutral_at_every_depth_and_mode() {
    for depth in [SampleType::U8, SampleType::U16] {
        let mut s = crate::session();
        for (k, ev) in [-2.0f32, 0.0, 2.0].into_iter().enumerate() {
            s.add_document(source(&format!("e{k}"), ev, depth), None);
        }
        for mode in ["8", "16", "32"] {
            let r = s.execute("file.automate.mergeToHdrPro", json!({"useOpenDocuments": true, "exposures": [-2, 0, 2], "mode": mode})).unwrap();
            let g = grey_mean(&s);
            let (lo, hi) = (g.iter().copied().fold(f64::MAX, f64::min), g.iter().copied().fold(f64::MIN, f64::max));
            if mode == "32" {
                // Linear radiance: channel ratios within 2 %.
                assert!(hi / lo.max(1e-9) < 1.02, "{depth:?} mode {mode}: grey radiance {g:?}");
            } else {
                // Tone mapped: channels within 1.5 levels of 255.
                assert!((hi - lo) * 255.0 < 1.5, "{depth:?} mode {mode}: grey {:?}", g.map(|v| v * 255.0));
            }
            s.close(r["document"].as_u64().unwrap() as usize);
        }
    }
}
