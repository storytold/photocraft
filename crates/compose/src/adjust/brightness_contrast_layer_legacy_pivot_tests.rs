//! #25569: a legacy Brightness/Contrast adjustment layer pivots contrast around level 127,
//! cuts cleanly at Contrast 100 (<= 126 -> 0, >= 127 -> 255), and fills with 127 + Brightness
//! at Contrast -100. Modern layers, the unrounded/destructive path (`depth: None`), and 32-bit
//! legacy keep their existing results.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Adjustment, Document, Layer, LayerContent, Size};
use photocraft_raster::Surface;

use super::{Transfer, apply, apply_depth, apply_in, ink_brightness_contrast_lut, ink_through, legacy_brightness_contrast_params};
use crate::{Buffer, Rect, flatten};

/// Render a 256-level 8-bit RGB gray ramp through a Brightness/Contrast adjustment layer.
fn render_ramp_u8(brightness: f32, contrast: f32, legacy: bool) -> [u8; 256] {
    let mut doc = Document::new("ramp", Size::new(256, 1), ColorMode::Rgb, SampleType::U8);
    let fmt = doc.pixel_format();
    let mut base = Layer::raster("ramp", fmt);
    let mut surface = Surface::new(fmt);
    for x in 0..256 {
        let v = x as f32 / 255.0;
        surface.write_pixel(x, 0, &[v, v, v, 1.0]);
    }
    base.content = LayerContent::Raster(surface);
    doc.layers.push(base);
    doc.layers.push(Layer::new("bc", LayerContent::Adjustment(Adjustment::BrightnessContrast { brightness, contrast, legacy })));

    let flat = flatten(&doc);
    let mut out = [0u8; 256];
    for (x, slot) in out.iter_mut().enumerate() {
        *slot = (flat.px[x][0].clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    out
}

/// Reference 8-bit legacy Brightness/Contrast formula pivoting at level 127.
fn reference_level(x: i32, brightness: f32, contrast: f32) -> i32 {
    if contrast >= 100.0 {
        return if (x as f32 + brightness) >= 127.0 { 255 } else { 0 };
    }
    let l = (contrast.abs() * 255.0 / 100.0).floor();
    let y = if contrast >= 0.0 {
        (x as f32 + brightness - 127.0) * 255.0 / (255.0 - l) + 127.0
    } else {
        (x as f32 - 127.0) * (255.0 - l) / 255.0 + 127.0 + brightness
    };
    y.round().clamp(0.0, 255.0) as i32
}

#[test]
fn legacy_layer_matches_pivot_127_ramp_and_measured_points() {
    for (b, c) in [(0.0, 50.0), (0.0, -50.0), (50.0, 50.0), (50.0, -50.0), (-50.0, 30.0), (0.0, 75.0), (0.0, 99.0)] {
        let got = render_ramp_u8(b, c, true);
        for (x, &g) in got.iter().enumerate() {
            let want = reference_level(x as i32, b, c);
            assert!((i32::from(g) - want).abs() <= 1, "b={b} c={c} x={x}: got {g}, expected {want}");
        }
    }

    // Exact measured reference points from #25569.
    let p0_50 = render_ramp_u8(0.0, 50.0, true);
    assert_eq!((p0_50[64], p0_50[80], p0_50[127], p0_50[128]), (1, 33, 127, 129));

    let p0_m50 = render_ramp_u8(0.0, -50.0, true);
    assert_eq!((p0_m50[0], p0_m50[127], p0_m50[255]), (63, 127, 191));

    let p0_99 = render_ramp_u8(0.0, 99.0, true);
    assert_eq!((p0_99[126], p0_99[127], p0_99[128]), (42, 127, 212));
}

#[test]
fn legacy_layer_contrast_100_cuts_cleanly_at_level_127() {
    let ramp = render_ramp_u8(0.0, 100.0, true);
    for (x, &g) in ramp.iter().enumerate() {
        let want = if x <= 126 { 0 } else { 255 };
        assert_eq!(g, want, "0/100 at x={x}: got {g}, expected {want}");
    }

    // Brightness shifts the cut threshold before Contrast 100.
    for b in [-50.0, 50.0, -128.0] {
        let shifted = render_ramp_u8(b, 100.0, true);
        for (x, &g) in shifted.iter().enumerate() {
            let want = if (x as f32 + b) >= 127.0 { 255 } else { 0 };
            assert_eq!(g, want, "{b}/100 at x={x}: got {g}, expected {want}");
        }
    }

    // Half a level of Brightness leaves no level on the edge.
    let half = render_ramp_u8(0.5, 100.0, true);
    assert!(half.iter().all(|&g| g == 0 || g == 255), "0.5/100 leaves a grey");
}

#[test]
fn legacy_layer_contrast_minus_100_fills_every_channel_with_127_plus_brightness() {
    let samples = [[0u8, 64, 255], [126, 127, 128], [20, 180, 240], [255, 0, 12]];
    for brightness in [-150.0, -40.0, 0.0, 40.0, 150.0] {
        let mut doc = Document::new("rgb", Size::new(samples.len() as u32, 1), ColorMode::Rgb, SampleType::U8);
        let fmt = doc.pixel_format();
        let mut base = Layer::raster("rgb", fmt);
        let mut surface = Surface::new(fmt);
        for (x, &[r, g, b]) in samples.iter().enumerate() {
            surface.write_pixel(x as i32, 0, &[f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0]);
        }
        base.content = LayerContent::Raster(surface);
        doc.layers.push(base);
        doc.layers.push(Layer::new("bc", LayerContent::Adjustment(Adjustment::BrightnessContrast { brightness, contrast: -100.0, legacy: true })));

        let flat = flatten(&doc);
        let want = (127.0 + brightness).clamp(0.0, 255.0).round() as u8;
        for (x, px) in flat.px.iter().enumerate() {
            for (c, &ch) in px.iter().enumerate().take(3) {
                let got = (ch.clamp(0.0, 1.0) * 255.0).round() as u8;
                assert_eq!(got, want, "b={brightness} c=-100 px={x} ch={c}: got {got}, expected {want}");
            }
        }
    }
}

#[test]
fn legacy_layer_16_bit_pivots_at_127_and_cuts_at_contrast_100() {
    let mut b = Buffer { rect: Rect::new(0, 0, 3, 1), px: [126.0, 127.0, 128.0].map(|v| [v / 255.0, v / 255.0, v / 255.0, 1.0]).to_vec() };
    let mut cut = b.clone();
    apply_depth(&Adjustment::BrightnessContrast { brightness: 0.0, contrast: 100.0, legacy: true }, &mut cut, Transfer::Srgb, Some(SampleType::U16));
    assert_eq!(cut.px[0][0], 0.0);
    assert_eq!(cut.px[1][0], 1.0);
    assert_eq!(cut.px[2][0], 1.0);

    apply_depth(&Adjustment::BrightnessContrast { brightness: 0.0, contrast: -100.0, legacy: true }, &mut b, Transfer::Srgb, Some(SampleType::U16));
    for px in &b.px {
        assert!((px[0] - 127.0 / 255.0).abs() < 1e-6, "got {}", px[0]);
    }
}

#[test]
fn modern_destructive_and_32_bit_legacy_keep_existing_behaviour() {
    // Modern layer pins black and white even at Contrast 100.
    let modern = render_ramp_u8(0.0, 100.0, false);
    assert_eq!((modern[0], modern[255]), (0, 255));
    assert!(modern[127] > 0 && modern[127] < 255, "modern midtone stays smooth: {}", modern[127]);

    // Unrounded / destructive path (`depth: None`) keeps the 128 pivot.
    let mut destructive = Buffer::filled(Rect::new(0, 0, 1, 1), [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
    apply(&Adjustment::BrightnessContrast { brightness: 0.0, contrast: 80.0, legacy: true }, &mut destructive);
    assert_eq!((destructive.px[0][0] * 255.0).round() as u8, 128);

    // 32-bit legacy stays unclipped and keeps Contrast 100 clamped like 99.
    let mut hdr99 = Buffer::filled(Rect::new(0, 0, 1, 1), [0.8, 0.2, 1.5, 1.0]);
    let mut hdr100 = hdr99.clone();
    apply_depth(&Adjustment::BrightnessContrast { brightness: 25.0, contrast: 99.0, legacy: true }, &mut hdr99, Transfer::Gamma(1.0), Some(SampleType::F32));
    apply_depth(&Adjustment::BrightnessContrast { brightness: 25.0, contrast: 100.0, legacy: true }, &mut hdr100, Transfer::Gamma(1.0), Some(SampleType::F32));
    assert_eq!(hdr99.px[0], hdr100.px[0]);
    assert!(hdr100.px[0][2] > 1.0, "32-bit stays unclipped: {:?}", hdr100.px[0]);
}

#[test]
fn gpu_kernel_params_match_cpu_across_depths_and_extremes() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        for (brightness, contrast) in [
            (0.0, 50.0),
            (0.0, -50.0),
            (50.0, 50.0),
            (-50.0, 30.0),
            (0.0, 75.0),
            (0.0, 99.0),
            (0.0, 100.0),
            (50.0, 100.0),
            (-128.0, 100.0),
            (0.0, -100.0),
            (40.0, -100.0),
        ] {
            let [pre, k, pivot, post] = legacy_brightness_contrast_params(brightness, contrast, depth);
            let inputs: Vec<f32> = (0..=255).map(|x| x as f32 / 255.0).collect();
            let mut buf = Buffer { rect: Rect::new(0, 0, inputs.len() as i32, 1), px: inputs.iter().map(|&v| [v, v, v, 1.0]).collect() };
            apply_depth(&Adjustment::BrightnessContrast { brightness, contrast, legacy: true }, &mut buf, Transfer::Srgb, Some(depth));
            for (&v, px) in inputs.iter().zip(&buf.px) {
                let raw = (v + pre - pivot) * k + pivot + post;
                let gpu = if depth == SampleType::F32 { raw } else { raw.clamp(0.0, 1.0) };
                assert!((gpu - px[0]).abs() <= 1e-6, "{depth:?} b={brightness} c={contrast} v={v}: gpu {gpu} vs cpu {}", px[0]);
            }
        }
    }
}

/// The stored first channel of a 256-level ramp (every colour channel at the level) under a legacy
/// layer at Contrast `contrast`, in a CMYK or Lab document.
fn native_ramp(mode: ColorMode, depth: SampleType, contrast: f32) -> Vec<f32> {
    let mut doc = Document::new("ramp", Size::new(256, 1), mode, depth);
    let fmt = doc.pixel_format();
    let mut base = Layer::raster("ramp", fmt);
    let mut surface = Surface::new(fmt);
    for x in 0..256 {
        let mut px = vec![x as f32 / 255.0; fmt.channels()];
        if fmt.alpha {
            px[fmt.channels() - 1] = 1.0;
        }
        surface.write_pixel(x, 0, &px);
    }
    base.content = LayerContent::Raster(surface);
    doc.layers.push(base);
    doc.layers.push(Layer::new("bc", LayerContent::Adjustment(Adjustment::BrightnessContrast { brightness: 0.0, contrast, legacy: true })));
    let flat = crate::flatten_to_surface(&doc, PixelFormat::new(mode, depth, true), None);
    (0..256).map(|x| flat.pixel(x, 0)[0]).collect()
}

/// Contrast 100 leaves no tone between the two sides on CMYK inks and Lab lightness either. An ink
/// is stored as `1 - ink`: 127 stored is ink level 128.
#[test]
fn legacy_layer_cuts_cmyk_inks_and_lab_lightness() {
    for depth in [SampleType::U8, SampleType::U16] {
        for (mode, first_full) in [(ColorMode::Cmyk, 129), (ColorMode::Lab, 127)] {
            for (x, v) in native_ramp(mode, depth, 100.0).into_iter().enumerate() {
                assert_eq!(v, if x >= first_full { 1.0 } else { 0.0 }, "{mode:?} {depth:?} level {x}");
            }
        }
    }
    // The path through display colours, for a mask or a blend mode the inks can't carry.
    let adj = Adjustment::BrightnessContrast { brightness: 0.0, contrast: 100.0, legacy: true };
    for level in 0..=255u8 {
        let [r, g, b] = photocraft_color::convert::cmyk_to_rgb([0.0, 0.0, 0.0, f32::from(level) / 255.0]);
        let mut buf = Buffer::filled(Rect::new(0, 0, 1, 1), [r, g, b, 1.0]);
        apply_in(&adj, &mut buf, Transfer::Srgb, Some(SampleType::U8), ColorMode::Cmyk);
        let inks = photocraft_color::convert::rgb_to_cmyk([buf.px[0][0], buf.px[0][1], buf.px[0][2]]);
        let cut = photocraft_color::convert::rgb_to_cmyk([r, g, b]).map(|v| if v * 255.0 > 128.5 { 1.0 } else { 0.0 });
        let want = photocraft_color::convert::rgb_to_cmyk(photocraft_color::convert::cmyk_to_rgb(cut));
        assert!(inks.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3), "K {level}: {inks:?} vs {want:?}");
    }
}

/// The command on CMYK inks and 32-bit Lab keep Contrast 100 as 99 and their pivots.
#[test]
fn cmyk_command_and_32_bit_lab_keep_their_legacy_curve() {
    assert_eq!(ink_brightness_contrast_lut(0.0, 100.0, true), ink_brightness_contrast_lut(0.0, 99.0, true));
    let ink = ink_through(&ink_brightness_contrast_lut(0.0, 100.0, true), 127.5 / 255.0);
    assert!(ink > 0.1 && ink < 0.9, "the command keeps tones around the pivot: {ink}");

    let lightness = |contrast: f32| {
        let op = super::lab_stored_op(&Adjustment::BrightnessContrast { brightness: 0.0, contrast, legacy: true }, Some(SampleType::F32)).map(|op| {
            let mut ch = [128.0 / 255.0, 0.5, 0.5];
            op(&mut ch);
            ch[0]
        });
        op.expect("Lab evaluates it on L")
    };
    assert!((lightness(100.0) - 128.0 / 255.0).abs() < 1e-5 && (lightness(50.0) - 128.0 / 255.0).abs() < 1e-5);
}
