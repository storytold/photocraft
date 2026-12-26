use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, Size};
use photocraft_raster::from_rgba;
use serde_json::json;
use std::time::Instant;

use super::*;

/// The single pass over the content bounds that the tiled `adjust_surface` replaced (#1772).
fn one_pass(s: &Surface, adj: &Adjustment, selection: Option<&Surface>, mode: ColorMode) -> Surface {
    let mut s = s.clone();
    let r = s.content_bounds();
    if !r.is_empty() {
        let out = adjusted(&s, r, adj, selection, mode);
        s.write_region(r, &out);
        photocraft_raster::scratch::give(out);
    }
    s
}

/// Two patches over a 3×3 tile grid, not tile-aligned, with partial alpha; the bottom-left tiles
/// inside the content bounds are never allocated.
fn layer(fmt: PixelFormat) -> Surface {
    let mut s = Surface::new(fmt);
    for r in [Rect::new(200, 240, 300, 300), Rect::new(530, 250, 560, 530)] {
        let mut data = Vec::new();
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let a = if fmt.alpha { 0.3 + 0.7 * ((x + y) % 7) as f32 / 6.0 } else { 1.0 };
                data.extend(from_rgba(&fmt, [x as f32 / 600.0, y as f32 / 540.0, 0.5 + 0.4 * (x as f32 * 0.05).sin(), a]));
            }
        }
        s.write_region(r, &data);
    }
    assert!(!s.has_tiles_in(Rect::new(200, 512, 256, 530)), "a hole inside the content bounds");
    s
}

/// Release-only comparison for the 5000×7073 px group-merge report (#1561). The reference path
/// models the old full-canvas composite plus a second converted float buffer; the optimized path
/// renders only the group's visible content bounds in bands.
#[test]
#[ignore = "manual 35 MP merge benchmark; run in release with --ignored --nocapture"]
fn benchmark_large_group_merge() {
    let fmt = PixelFormat::RGBA8;
    let mut doc = Document::new("merge benchmark", Size::new(5000, 7073), ColorMode::Rgb, SampleType::U8);
    let content = Rect::new(1700, 2200, 2700, 3200);
    let mut children = Vec::new();
    for i in 0..4 {
        let mut child = Layer::raster(format!("Layer {i}"), fmt);
        if let Some(surface) = child.surface_mut() {
            surface.fill_rect(content, &[(i as f32 + 1.0) / 5.0, 0.2, 0.4, 0.5]);
        }
        children.push(child);
    }
    doc.layers.push(Layer::group("Group", children));
    let expected_area = photocraft_compose::layer_bounds(&doc.layers[0], doc.bounds()).intersect(&doc.bounds());

    let start = Instant::now();
    let reference = photocraft_compose::flatten(&doc);
    let reference_data: Vec<f32> = reference.px.iter().flat_map(|p| photocraft_raster::from_rgba(&fmt, *p)).collect();
    let mut reference_surface = Surface::new(fmt);
    reference_surface.write_region(doc.bounds(), &reference_data);
    reference_surface.prune();
    let reference_time = start.elapsed();

    let start = Instant::now();
    let optimized = composite_layers(&doc, fmt, None).unwrap();
    let optimized_time = start.elapsed();
    assert_eq!(reference_surface.read_region(expected_area), optimized.read_region(expected_area));
    println!("#1561 5000x7073, 4x 1000x1000 layers: full-canvas {:?}, bounded/banded {:?}", reference_time, optimized_time);
}

#[test]
fn curves_preserve_shared_tiles_and_respect_local_coverage() {
    use photocraft_geom::TileCoord;
    use std::sync::Arc;

    let a = TileCoord::containing(0, 0);
    let b = TileCoord::containing(TILE_SIZE, 0);
    let canvas = Rect::new(-3, -2, 2 * TILE_SIZE + 7, TILE_SIZE + 5);
    for (mode, depth) in
        [(ColorMode::Rgb, SampleType::U8), (ColorMode::Cmyk, SampleType::U8), (ColorMode::Cmyk, SampleType::U16), (ColorMode::Rgb, SampleType::F32)]
    {
        let fmt = PixelFormat::new(mode, depth, true);
        let adj = crate::adjust_params::from_params("curves", &json!({"points": [[0, 0], [128, 176], [255, 248]]}), None, mode).unwrap();
        let mut source = Surface::new(fmt);
        source.fill_rect(canvas, &from_rgba(&fmt, [0.24, 0.65, 0.51, 0.75]));
        assert!(Arc::ptr_eq(source.tile(a).unwrap(), source.tile(b).unwrap()));
        // A nonuniform shared tile must preserve its pattern as well as its solid background.
        source.write_region(Rect::new(2, 3, 3, 4), &from_rgba(&fmt, [0.72, 0.3, 0.82, 0.25]));
        source.put_tiles([(b, source.tile(a).unwrap().clone())]);
        let mut mask = Surface::new(PixelFormat::GRAY8);
        mask.fill_rect(Rect::new(1, 1, TILE_SIZE, TILE_SIZE - 1), &[0.4]);
        for selection in [None, Some(&mask)] {
            let expected = one_pass(&source, &adj, selection, mode);
            let mut result = source.clone();
            adjust_surface(&mut result, &adj, selection, mode).unwrap();
            assert_eq!(result, expected);
            assert_eq!(Arc::ptr_eq(result.tile(a).unwrap(), result.tile(b).unwrap()), selection.is_none());
        }
    }
}

#[test]
fn tiled_adjustment_matches_one_pass_over_the_content() {
    let adjustments = [
        ("invert", json!({})),
        ("levels", json!({"inBlack": 20, "gamma": 1.3, "inWhite": 230})),
        ("curves", json!({"points": [[0, 10], [128, 160], [255, 240]]})),
        ("hueSaturation", json!({"hue": 40, "saturation": 20})),
        ("brightnessContrast", json!({"brightness": 30, "contrast": 20})),
        ("exposure", json!({"exposure": 0.8})),
        ("posterize", json!({"levels": 5})),
        ("threshold", json!({"level": 120})),
        ("colorBalance", json!({"midtones": [20, -10, 5]})),
        ("blackWhite", json!({"tint": true})),
        ("photoFilter", json!({"density": 50})),
        ("channelMixer", json!({"red": [80, 30, -10, 5]})),
        ("vibrance", json!({"vibrance": 40})),
        ("selectiveColor", json!({"reds": [10, -20, 30, 5]})),
        // Dithered kinds vary by position, so they show a tile's pixels kept their coordinates.
        ("gradientMap", json!({"stops": [[0, "#102030"], [1, "#f0e0a0"]], "dither": true})),
        ("colorLookup", json!({"lut": "warm", "dither": true})),
    ];
    // A soft selection that ends inside the content.
    let mut soft = Surface::new(PixelFormat::GRAY8);
    let sr = Rect::new(0, 0, 500, 400);
    soft.write_region(sr, &(0..sr.height()).flat_map(|_| (0..sr.width()).map(|x| x as f32 / 500.0)).collect::<Vec<_>>());

    for (mode, opaque_sample) in
        [(ColorMode::Rgb, Some(SampleType::U8)), (ColorMode::Cmyk, None), (ColorMode::Lab, None), (ColorMode::Grayscale, Some(SampleType::U16))]
    {
        // Parameter defaults depend on the color mode. Depth and alpha are covered by each surface.
        let parsed: Vec<_> = adjustments
            .iter()
            .map(|(kind, params)| (*kind, crate::adjust_params::from_params(kind, params, None, mode).unwrap_or_else(|e| panic!("{kind}: {e}"))))
            .collect();
        let formats = [SampleType::U8, SampleType::U16, SampleType::F32]
            .into_iter()
            .map(|sample| PixelFormat { mode, sample, alpha: true })
            .chain(opaque_sample.map(|sample| PixelFormat { mode, sample, alpha: false }));
        for fmt in formats {
            let s = layer(fmt);
            for (kind, adj) in &parsed {
                for sel in [None, Some(&soft)] {
                    let want = one_pass(&s, adj, sel, mode);
                    let mut got = s.clone();
                    adjust_surface(&mut got, adj, sel, mode).unwrap();
                    assert!(want != s, "{kind} {fmt:?}: the adjustment changes the layer");
                    assert!(got == want, "{kind} {fmt:?} selection {}: tiled result differs", sel.is_some());
                }
            }
        }
    }
}

/// Image › Adjustments › Gradient Map on an 8-bit layer writes what its preview, an adjustment
/// layer over that layer, shows: the slope-scaled dither, at the same document pixels (#14700).
#[test]
fn eight_bit_gradient_map_command_matches_its_adjustment_layer_preview() {
    let fmt = PixelFormat::RGBA8;
    let r = Rect::new(3, 5, 259, 13);
    let mut s = Surface::new(fmt);
    let ramp: Vec<f32> = (r.y0..r.y1)
        .flat_map(|_| {
            (r.x0..r.x1).flat_map(|x| {
                let v = (x - r.x0) as f32 / 255.0;
                from_rgba(&fmt, [v, v, v, 1.0])
            })
        })
        .collect();
    s.write_region(r, &ramp);
    // A steep ramp, where the slope-scaled noise moves pixels several levels.
    let adj = crate::adjust_params::from_params("gradientMap", &json!({"stops": [[0.4, "#000000"], [0.6, "#ffffff"]], "dither": true}), None, ColorMode::Rgb)
        .unwrap();

    let mut doc = Document::new("gradient map", Size::new(270, 20), ColorMode::Rgb, SampleType::U8);
    let mut base = Layer::raster("ramp", fmt);
    *base.surface_mut().unwrap() = s.clone();
    doc.layers.push(base);
    doc.layers.push(Layer::new("map", photocraft_doc::LayerContent::Adjustment(adj.clone())));
    let preview = photocraft_compose::render(&doc, r);

    adjust_surface(&mut s, &adj, None, ColorMode::Rgb).unwrap();
    let got = s.read_region(r);
    let level = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round();
    let mut worst = 0.0f32;
    for (p, q) in got.as_chunks::<4>().0.iter().zip(&preview.px) {
        for ch in 0..3 {
            worst = worst.max((level(p[ch]) - level(q[ch])).abs());
        }
    }
    assert!(worst <= 1.0, "command and preview differ by {worst} levels");
}

#[test]
fn an_empty_layer_is_left_alone() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    adjust_surface(&mut s, &Adjustment::Invert, None, ColorMode::Rgb).unwrap();
    assert_eq!(s.tile_count(), 0);
}

/// The whole-region float pass that the tiled Clear and background Fill replaced (#3463).
fn reference_fill_or_clear(s: &Surface, area: Rect, coverage: Option<&[f32]>, fill: Option<([f32; 4], bool)>) -> Surface {
    let mut s = s.clone();
    let fmt = s.format();
    let n = fmt.channels();
    if fill.is_none() && !fmt.alpha {
        return s;
    }
    let mut region = s.read_region(area);
    for (i, px) in region.chunks_exact_mut(n).enumerate() {
        let k = coverage.map_or(1.0, |samples| samples[i]);
        match fill {
            Some((color, lock)) => {
                if k > 0.0 {
                    fill_pixel(&fmt, px, color, k, lock);
                }
            }
            None => {
                px[n - 1] *= 1.0 - k;
                if px[n - 1] <= 0.0 {
                    px.fill(0.0);
                }
            }
        }
    }
    s.write_region(area, &region);
    s
}

/// [`layer`] plus a fully painted tile and a transparent pixel that still carries a colour.
fn clear_layer(fmt: PixelFormat) -> Surface {
    let mut s = layer(fmt);
    s.fill_rect(Rect::new(0, 0, 256, 256), &from_rgba(&fmt, [0.2, 0.7, 0.4, if fmt.alpha { 0.8 } else { 1.0 }]));
    s.write_pixel(260, 250, &from_rgba(&fmt, [0.9, 0.1, 0.1, 0.0]));
    s
}

#[test]
fn tiled_clear_and_fill_match_one_pass_over_the_area() {
    let mut formats = Vec::new();
    for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab, ColorMode::Grayscale] {
        for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
            formats.push(PixelFormat { mode, sample, alpha: true });
        }
    }
    formats.push(PixelFormat { mode: ColorMode::Rgb, sample: SampleType::U8, alpha: false });
    formats.push(PixelFormat { mode: ColorMode::Cmyk, sample: SampleType::U16, alpha: false });
    // A soft (feathered) selection: fully selected over the first tile, fading out across the next.
    let mut soft = Surface::new(PixelFormat::GRAY8);
    let sr = Rect::new(0, 0, 600, 400);
    soft.write_region(sr, &(0..sr.height()).flat_map(|_| (0..sr.width()).map(|x| (1.0 - (x as f32 - 256.0).max(0.0) / 300.0).max(0.0))).collect::<Vec<_>>());
    let canvas = Rect::new(0, 0, 700, 600);
    // Each reference pass uses the same decoded selection, in row-major order.
    let soft_area = soft.content_bounds();
    let mut soft_coverage = Vec::with_capacity(soft_area.width() as usize * soft_area.height() as usize);
    for y in soft_area.y0..soft_area.y1 {
        soft_coverage.extend((soft_area.x0..soft_area.x1).map(|x| soft.sample_channel(x, y, 0)));
    }
    // Pixel formats and fill settings are independent: a run takes a quarter of their combinations,
    // a different quarter each day.
    let sweep = photocraft_testkit::Sweep::new(4);
    let mut case = 0;
    let mut runs = || {
        case += 1;
        sweep.includes(case)
    };
    let mut actual_pixels = Vec::new();
    let mut reference_pixels = Vec::new();
    let mut same_pixels = |a: &Surface, b: &Surface| {
        let r = Rect::new(-10, -10, 800, 800);
        a.read_region_into(r, &mut actual_pixels);
        b.read_region_into(r, &mut reference_pixels);
        actual_pixels == reference_pixels
    };
    for fmt in formats {
        let s = clear_layer(fmt);
        for sel in [None, Some(&soft)] {
            let area = sel.map_or(canvas, |_| soft_area);
            let coverage = sel.map(|_| soft_coverage.as_slice());
            let what = format!("{fmt:?} selection {}", sel.is_some());
            if runs() {
                let mut got = s.clone();
                try_clear_surface(&mut got, area, sel).unwrap();
                assert!(same_pixels(&got, &reference_fill_or_clear(&s, area, coverage, None)), "clear {what}");
                if fmt.alpha {
                    assert!(!same_pixels(&got, &s), "clear {what} changes the layer");
                }
            }
            for color in [[1.0, 1.0, 1.0, 1.0], [0.3, 0.5, 0.9, 1.0], [0.3, 0.5, 0.9, 0.4]] {
                for lock in [true, false].into_iter().filter(|_| runs()) {
                    let mut got = s.clone();
                    try_fill_surface(&mut got, area, color, sel, lock).unwrap();
                    assert!(same_pixels(&got, &reference_fill_or_clear(&s, area, coverage, Some((color, lock)))), "fill {color:?} lock {lock} {what}");
                }
            }
        }
    }
}

#[test]
fn clear_leaves_unselected_tiles_shared_and_drops_cleared_ones() {
    let s = clear_layer(PixelFormat::RGBA8);
    let mut sel = Surface::new(PixelFormat::GRAY8);
    // Fully selects tile (0, 0) and part of (1, 0); the selection's bounds reach tile (2, 1),
    // whose pixels it leaves alone.
    sel.fill_rect(Rect::new(0, 0, 280, 256), &[1.0]);
    sel.write_pixel(600, 300, &[0.0]);
    sel.write_pixel(601, 301, &[0.5]);
    let mut got = s.clone();
    try_clear_surface(&mut got, Rect::new(0, 0, 602, 302), Some(&sel)).unwrap();
    let tile = |s: &Surface, tx, ty| s.tile(photocraft_geom::TileCoord::new(tx, ty)).cloned();
    assert!(tile(&got, 0, 0).is_none(), "a fully cleared tile is no tile");
    let (a, b) = (tile(&s, 2, 1).unwrap(), tile(&got, 2, 1).unwrap());
    assert!(std::sync::Arc::ptr_eq(&a, &b), "a tile the selection leaves alone is not copied");
    assert!(!std::sync::Arc::ptr_eq(&tile(&s, 1, 0).unwrap(), &tile(&got, 1, 0).unwrap()), "a partly cleared tile is copied");
}

/// Release-only timing for Edit › Clear on a 48 MP layer (#3463): about 2 s with the old
/// whole-region float pass, tens of milliseconds tiled.
#[test]
#[ignore = "benchmark; run with --release -- --ignored --nocapture"]
fn benchmark_clear_large_selection() {
    for (background, feather) in [(false, 0), (false, 200), (true, 0), (true, 200)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8000, "height": 6000, "background": "white"})).unwrap();
        if !background {
            s.execute("layer.new.layer", json!({})).unwrap();
            s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        }
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 7980, "height": 5980, "ellipse": feather > 0, "feather": feather})).unwrap();
        let t = Instant::now();
        s.execute("edit.clear", json!({})).unwrap();
        println!("#3463 clear 8000x6000, background {background}, feather {feather}: {:?}", t.elapsed());
    }
}

/// Image › Adjustments › Invert in a Lab document mirrors L, a and b, at every depth: 8-bit bytes
/// become 255 - v (a lands one step past the mirror), 16 bits mirror a and b around neutral.
#[test]
fn invert_in_a_lab_document_mirrors_l_a_and_b() {
    use photocraft_color::convert::{lab_to_srgb, srgb_to_lab};
    let c = lab_to_srgb([30.0, 12.0, -18.0]);
    for depth in SampleType::ALL {
        let fmt = PixelFormat { mode: ColorMode::Lab, sample: depth, alpha: true };
        let mut s = Surface::new(fmt);
        let r = Rect::new(0, 0, 2, 2);
        s.write_region(r, &(0..4).flat_map(|_| from_rgba(&fmt, [c[0], c[1], c[2], 1.0])).collect::<Vec<_>>());
        adjust_surface(&mut s, &Adjustment::Invert, None, ColorMode::Lab).unwrap();
        let px = s.read_region(Rect::new(1, 1, 2, 2));
        let rgba = photocraft_raster::to_rgba(&fmt, &px);
        let got = srgb_to_lab([rgba[0], rgba[1], rgba[2]]);
        let want = if depth == SampleType::U8 { [70.0, -13.0, 17.0] } else { [70.0, -12.0, 18.0] };
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.5), "{depth:?}: {got:?}");
    }
}

#[test]
fn mixing_through_a_selection_matches_sampling_it_per_pixel() {
    // A rectangle across tile edges (negative x included), a selection with fractional
    // coverage, untouched tiles (default coverage) and a 16-bit as well as an 8-bit layer.
    let r = Rect::new(-300, 200, 330, 290);
    let gray32 = PixelFormat { mode: ColorMode::Grayscale, sample: SampleType::F32, alpha: false };
    for sel_fmt in [PixelFormat::GRAY8, PixelFormat::GRAYA8, gray32] {
        let mut sel = Surface::new(sel_fmt);
        sel.fill_rect(Rect::new(-260, 210, 40, 280), &vec![0.6; sel_fmt.channels()]);
        for x in 0..120 {
            sel.write_pixel(x * 2, 230 + x % 40, &vec![x as f32 / 119.0; sel_fmt.channels()]);
        }
        for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16] {
            let n = (r.width() * r.height()) as usize;
            let orig: Vec<[f32; 4]> = (0..n).map(|i| [(i % 7) as f32 / 7.0, 0.5, (i % 13) as f32 / 13.0, 0.25 + (i % 3) as f32 / 4.0]).collect();
            let edited: Vec<[f32; 4]> = orig.iter().map(|p| [1.0 - p[0], p[1] * 0.5, p[2], 1.0]).collect();
            let w = r.width() as usize;
            let mut expected = Vec::new();
            for (i, (a, o)) in edited.iter().zip(&orig).enumerate() {
                let k = sel.sample_channel(r.x0 + (i % w) as i32, r.y0 + (i / w) as i32, 0);
                let mixed: [f32; 4] = std::array::from_fn(|c| o[c] * (1.0 - k) + a[c] * k);
                let mut enc = [0.0f32; 8];
                let m = photocraft_raster::from_rgba_into(&fmt, mixed, &mut enc);
                expected.extend_from_slice(&enc[..m]);
            }
            assert_eq!(mix_through_selection(&fmt, r, &orig, &edited, Some(&sel)), expected, "{sel_fmt:?} over {fmt:?}");
        }
    }
    // Without a selection the edit is taken whole; an empty rectangle mixes nothing.
    let px = [[0.1, 0.2, 0.3, 1.0]];
    let fmt = PixelFormat::RGBA8;
    let mut enc = [0.0f32; 8];
    let m = photocraft_raster::from_rgba_into(&fmt, px[0], &mut enc);
    assert_eq!(mix_through_selection(&fmt, Rect::new(0, 0, 1, 1), &[[0.0; 4]], &px, None), enc[..m].to_vec());
    assert!(mix_through_selection(&fmt, Rect::EMPTY, &[], &[], None).is_empty());
}

/// One `fmt` pixel holding `ch`, after `adj` through an optional `k`-strength selection.
fn adjusted_pixel(fmt: PixelFormat, ch: &[f32], adj: &Adjustment, k: Option<f32>) -> Vec<f32> {
    let unit = Rect::new(0, 0, 1, 1);
    let mut s = Surface::new(fmt);
    s.write_region(unit, ch);
    let mut sel = Surface::new(PixelFormat::GRAY8);
    if let Some(k) = k {
        sel.write_region(unit, &[k]);
    }
    adjust_surface(&mut s, adj, k.map(|_| &sel), fmt.mode).unwrap();
    s.read_region(unit)
}

fn assert_levels(got: &[f32], want_255: &[f32], what: &str) {
    let want: Vec<f32> = want_255.iter().map(|v| v / 255.0).collect();
    assert!(got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 1e-4), "{what}: got {:?}, want {want_255:?}", got.iter().map(|v| v * 255.0).collect::<Vec<_>>());
}

/// Image › Adjustments › Invert, Posterize and Threshold change a Lab or CMYK layer's stored
/// channels exactly as Photoshop's do (photoshop corpus lab8, lab16, cmyk8 and cmyk16 invert,
/// posterize-4 and threshold-128 follow these rules on every pixel), with no trip through RGB.
#[test]
fn invert_posterize_and_threshold_change_lab_and_cmyk_channels_as_stored() {
    let f = |v: [f32; 4]| v.map(|x| x / 255.0);
    let cmyk = PixelFormat::new(ColorMode::Cmyk, SampleType::U8, true);
    let ink = [51.0, 102.0, 153.0, 26.0, 255.0].map(|x| x / 255.0);
    assert_levels(&adjusted_pixel(cmyk, &ink, &Adjustment::Invert, None), &[204.0, 153.0, 102.0, 229.0, 255.0], "CMYK invert");
    assert_levels(&adjusted_pixel(cmyk, &ink, &Adjustment::Posterize { levels: 4 }, None), &[0.0, 85.0, 170.0, 0.0, 255.0], "CMYK posterize");
    // Threshold: the black ink alone, or paper.
    let dark = [200.0, 180.0, 180.0, 200.0, 255.0].map(|x| x / 255.0);
    assert_levels(&adjusted_pixel(cmyk, &dark, &Adjustment::Threshold { level: 0.5 }, None), &[0.0, 0.0, 0.0, 255.0, 255.0], "CMYK threshold dark");
    let paper = [0.0, 0.0, 0.0, 0.0, 1.0];
    assert_levels(&adjusted_pixel(cmyk, &paper, &Adjustment::Threshold { level: 0.5 }, None), &[0.0, 0.0, 0.0, 0.0, 255.0], "CMYK threshold paper");
    // A half-strength selection mixes the stored inks.
    let half = adjusted_pixel(cmyk, &paper, &Adjustment::Invert, Some(0.5));
    assert!(half.iter().take(4).all(|v| (v - 0.5).abs() < 0.01) && half[4] == 1.0, "{half:?}");

    let lab8 = PixelFormat::new(ColorMode::Lab, SampleType::U8, true);
    let lab16 = PixelFormat::new(ColorMode::Lab, SampleType::U16, true);
    let px = f([77.0, 128.0, 200.0, 255.0]);
    assert_levels(&adjusted_pixel(lab8, &px, &Adjustment::Invert, None), &[178.0, 127.0, 55.0, 255.0], "Lab 8-bit invert");
    assert_levels(&adjusted_pixel(lab16, &px, &Adjustment::Invert, None), &[178.0, 128.0, 56.0, 255.0], "Lab 16-bit invert");
    // A neutral grey posterizes warm: a and b step to +42.
    let grey = f([128.0, 128.0, 128.0, 255.0]);
    assert_levels(&adjusted_pixel(lab8, &grey, &Adjustment::Posterize { levels: 4 }, None), &[170.0, 170.0, 170.0, 255.0], "Lab posterize");
    // Threshold compares L alone and keeps black and white neutral.
    let level = Adjustment::Threshold { level: 128.0 / 255.0 };
    assert_levels(&adjusted_pixel(lab8, &f([128.0, 30.0, 220.0, 255.0]), &level, None), &[255.0, 128.0, 128.0, 255.0], "Lab threshold light");
    assert_levels(&adjusted_pixel(lab16, &f([127.0, 30.0, 220.0, 255.0]), &level, None), &[0.0, 128.0, 128.0, 255.0], "Lab threshold dark");
}

/// Image › Adjustments › Brightness/Contrast on a CMYK layer curves each stored ink value
/// (1 - ink) exactly, modern and legacy, and a selection mixes the stored inks.
#[test]
fn brightness_contrast_curves_cmyk_inks_as_stored() {
    let cmyk = PixelFormat::new(ColorMode::Cmyk, SampleType::U16, true);
    let ink = [0.2, 0.4, 0.6, 0.1, 1.0];
    for legacy in [false, true] {
        let adj = Adjustment::BrightnessContrast { brightness: 25.0, contrast: 30.0, legacy };
        let table = adjust::ink_brightness_contrast_lut(25.0, 30.0, legacy);
        let got = adjusted_pixel(cmyk, &ink, &adj, None);
        for c in 0..4 {
            let want = adjust::ink_through(&table, ink[c]);
            assert!((got[c] - want).abs() < 1e-4, "legacy {legacy} ink {c}: {} vs {want}", got[c]);
        }
        assert_eq!(got[4], 1.0);
        let half = adjusted_pixel(cmyk, &ink, &adj, Some(0.5));
        for c in 0..4 {
            let want = ink[c] + (adjust::ink_through(&table, ink[c]) - ink[c]) * 128.0 / 255.0;
            assert!((half[c] - want).abs() < 1e-3, "legacy {legacy} ink {c} through half a selection");
        }
    }
}

/// Image › Adjustments › Hue/Saturation and Color Balance on a CMYK layer work on its stored C, M
/// and Y as inverted RGB, keep its black ink exactly, and mix through a selection.
#[test]
fn hue_saturation_and_color_balance_keep_a_cmyk_layers_black() {
    let cmyk = PixelFormat::new(ColorMode::Cmyk, SampleType::U16, true);
    let ink = [0.2, 0.7, 0.1, 0.3, 1.0];
    let hue = Adjustment::HueSaturation {
        hue: 40.0,
        saturation: 25.0,
        lightness: -10.0,
        colorize: false,
        ranges: photocraft_doc::adjust::HueRange::defaults(),
        inactive: None,
    };
    let balance =
        Adjustment::ColorBalance { shadows: [20.0, -10.0, 0.0], midtones: [-15.0, 10.0, 30.0], highlights: [0.0, 0.0, -20.0], preserve_luminosity: true };
    for adj in [hue, balance] {
        let mut want = [[ink[0], ink[1], ink[2], ink[3]]];
        adjust::apply_cmy(&adj, &mut want);
        let got = adjusted_pixel(cmyk, &ink, &adj, None);
        assert!((0..4).all(|c| (got[c] - want[0][c]).abs() < 1e-4), "{}: {got:?} vs {want:?}", adj.label());
        assert!((got[3] - ink[3]).abs() < 1e-4 && got[4] == 1.0, "{}: black and alpha kept", adj.label());
        let half = adjusted_pixel(cmyk, &ink, &adj, Some(0.5));
        let k = 128.0 / 255.0;
        assert!((0..4).all(|c| (half[c] - (ink[c] + (want[0][c] - ink[c]) * k)).abs() < 1e-3), "{}: half a selection", adj.label());
    }
}

/// Layer › New Adjustment Layer › Channel Mixer in a CMYK document makes a mixer with cyan,
/// magenta, yellow and black outputs (#8047); its identity leaves the inks alone, the destructive
/// command mixes the ink amounts as Photoshop does, and a mix changes only the ink it targets.
#[test]
fn channel_mixer_in_a_cmyk_document_mixes_the_inks() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "mode": "cmyk", "background": "white"})).unwrap();
    s.execute("layer.newAdjustmentLayer.channelMixer", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    let adj = doc
        .layers
        .iter()
        .find_map(|l| match &l.content {
            photocraft_doc::LayerContent::Adjustment(a) => Some(a.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        matches!(adj, Adjustment::ChannelMixer { cmyk: Some(rows), monochrome: false, .. } if rows == photocraft_doc::adjust::CMYK_MIXER_IDENTITY),
        "{adj:?}"
    );
    let params = crate::adjust_params::to_params(&adj);
    assert!(params.get("cyan").is_some() && params.get("red").is_none(), "{params}");

    let cmyk = PixelFormat::new(ColorMode::Cmyk, SampleType::U16, true);
    let ink = [0.2, 0.4, 0.6, 0.1, 1.0];
    let same = adjusted_pixel(cmyk, &ink, &adj, None);
    assert!(same.iter().zip(&ink).all(|(g, w)| (g - w).abs() < 1e-4), "identity: {same:?}");
    // Magenta from itself plus a 20 % constant: 20 % more magenta ink, the rest untouched.
    let more_magenta = crate::adjust_params::from_params("channelMixer", &json!({"magenta": [0, 100, 0, 0, 20]}), None, ColorMode::Cmyk).unwrap();
    let got = adjusted_pixel(cmyk, &ink, &more_magenta, None);
    let want = [0.2, 0.6, 0.6, 0.1, 1.0];
    assert!(got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 1e-4), "magenta: {got:?}");
    // Black from cyan: the black ink becomes cyan's 20 %.
    let black_from_cyan = crate::adjust_params::from_params("channelMixer", &json!({"black": [100, 0, 0, 0, 0]}), None, ColorMode::Cmyk).unwrap();
    let got = adjusted_pixel(cmyk, &ink, &black_from_cyan, None);
    let want = [0.2, 0.4, 0.6, 0.2, 1.0];
    assert!(got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 1e-4), "black: {got:?}");
    // An imported monochrome mixer (the command refuses to make one): the mix goes to the black
    // ink alone.
    let mut rows = photocraft_doc::adjust::CMYK_MIXER_IDENTITY;
    rows[0] = [0.0, 0.0, 0.0, 1.0, 0.0];
    let Adjustment::ChannelMixer { matrix, .. } = &adj else { panic!("{adj:?}") };
    let mono = Adjustment::ChannelMixer { matrix: *matrix, monochrome: true, cmyk: Some(rows) };
    let got = adjusted_pixel(cmyk, &ink, &mono, None);
    let want = [0.0, 0.0, 0.0, 0.1, 1.0];
    assert!(got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 1e-4), "monochrome: {got:?}");
}

/// Two small blocks two billion pixels apart: the content bounds are a grid of 6·10¹³ tiles
/// that holds nothing, which no adjustment may materialize.
fn distant_blocks(fmt: PixelFormat, default: f32) -> Surface {
    let mut s = Surface::with_default(fmt, &vec![default; fmt.channels()]);
    s.fill_rect(Rect::new(0, 0, 10, 10), &vec![0.25; fmt.channels()]);
    s.fill_rect(Rect::new(2_000_000_000, 2_000_000_000, 2_000_000_010, 2_000_000_010), &vec![0.25; fmt.channels()]);
    s
}

#[test]
fn adjusting_a_layer_of_distant_blocks_visits_only_its_tiles() {
    let mut s = distant_blocks(PixelFormat::RGBA8, 0.0);
    adjust_surface(&mut s, &Adjustment::Invert, None, ColorMode::Rgb).unwrap();
    let p = s.read_region(Rect::new(2_000_000_005, 2_000_000_005, 2_000_000_006, 2_000_000_006));
    // Straight colour inverted, alpha untouched.
    assert!((p[0] - 0.75).abs() < 0.01 && (p[3] - 0.25).abs() < 0.01, "{p:?}");
    assert_eq!(s.tile_count(), 2);
}

#[test]
fn adjusting_a_mask_of_distant_blocks_visits_only_its_tiles() {
    let mut m = distant_blocks(PixelFormat::GRAY8, 1.0);
    adjust_mask(&mut m, &Adjustment::Invert, None).unwrap();
    assert!(m.default_pixel()[0] < 0.01, "the default is inverted: {:?}", m.default_pixel());
    let p = m.read_region(Rect::new(2_000_000_005, 2_000_000_005, 2_000_000_006, 2_000_000_006));
    assert!((p[0] - 0.75).abs() < 0.01, "{p:?}");
    // Through a selection of its own distant tiles, too.
    let mut sel = Surface::new(PixelFormat::GRAY8);
    sel.fill_rect(Rect::new(2_000_000_000, 2_000_000_000, 2_000_000_010, 2_000_000_010), &[1.0]);
    adjust_mask(&mut m, &Adjustment::Invert, Some(&sel)).unwrap();
    let p = m.read_region(Rect::new(2_000_000_005, 2_000_000_005, 2_000_000_006, 2_000_000_006));
    assert!((p[0] - 0.25).abs() < 0.01, "{p:?}");
}

#[test]
fn an_opaque_layer_of_distant_blocks_is_refused_not_half_adjusted() {
    let mut s = distant_blocks(PixelFormat::RGBA8, 1.0);
    let before = s.clone();
    assert!(adjust_surface(&mut s, &Adjustment::Invert, None, ColorMode::Rgb).is_err());
    assert!(s == before, "a refused adjustment leaves the layer as it was");
}

#[test]
fn a_selection_with_a_nonzero_default_over_distant_blocks_visits_only_stored_tiles() {
    let mut m = Surface::with_default(PixelFormat::GRAY8, &[0.2]);
    let sel = distant_blocks(PixelFormat::GRAY8, 1.0);
    adjust_mask(&mut m, &Adjustment::Invert, Some(&sel)).unwrap();
    // The infinite selected default changes without materializing the grid between the holes.
    assert!((m.default_pixel()[0] - 0.8).abs() < 0.01);
    assert!((m.pixel(2_000_000_005, 2_000_000_005)[0] - 0.35).abs() < 0.01);
    assert_eq!(m.tile_count(), 2);
}

/// #9483: a destructive edit with full coverage writes its result exactly, even over huge 32-bit
/// values (`o + (a − o)·k` gave 0 for a 0.5 result over 1e8, and 0.125 for 0.1 over 1e6).
#[test]
fn full_coverage_keeps_the_edit_over_huge_hdr_values() {
    let fmt = PixelFormat::RGBA32F;
    for (o, a) in [(1.0e8_f32, 0.5_f32), (1.0e6, 0.1), (-1.0e6, 0.9)] {
        let out = mix_through_selection(&fmt, Rect::new(0, 0, 1, 1), &[[o, o, o, 1.0]], &[[a, a, a, 1.0]], None);
        assert_eq!(out[..3], [a, a, a], "{a} over {o}");
    }
}

/// The same for an edit of a CMYK layer's own channels: a result of 0.5 over a stored cyan of
/// 2^26 came out as 0, the difference rounding the stored value away.
#[test]
fn full_coverage_keeps_a_stored_channel_edit_over_huge_hdr_values() {
    let fmt = PixelFormat::new(ColorMode::Cmyk, SampleType::F32, true);
    let mut s = Surface::new(fmt);
    let big = 67_108_864.0_f32;
    s.write_pixel(0, 0, &[big, 0.25, 0.25, 0.25, 1.0]);
    let out = adjusted_channels(&s, Rect::new(0, 0, 1, 1), None, |ch| ch.iter_mut().for_each(|v| *v = 0.5));
    assert_eq!(out[..4], [0.5, 0.5, 0.5, 0.5]);
}

/// Remapping walks the stored tiles, not the dense rectangle around them: two pixels a million
/// pixels apart (a ~4 TB rectangle) flip to their mirrored places.
#[test]
fn remap_surface_of_distant_tiles_does_not_densify_the_gap() {
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let mut s = Surface::new(fmt);
    let (a, b) = ([1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]);
    s.write_pixel(-500_000, 3, &from_rgba(&fmt, a));
    s.write_pixel(500_000, 9, &from_rgba(&fmt, b));
    let out = remap_surface(&s, |x, y| (-x - 1, y));
    assert_eq!(out.pixel(499_999, 3), from_rgba(&fmt, a));
    assert_eq!(out.pixel(-500_001, 9), from_rgba(&fmt, b));
}

/// A merge area one row tall but far wide (two small layers far apart) crosses whole tiles all
/// along it, which a render writes before it prunes: refused by their storage, not admitted by
/// its few pixels.
#[test]
fn a_thin_far_reaching_merge_area_is_refused_by_its_tiles() {
    let fmt = PixelFormat::RGBA8;
    assert!(super::check_render_area(Rect::new(0, 0, 4096, 4096), fmt).is_ok(), "an ordinary area renders");
    let err = super::check_render_area(Rect::new(0, 0, 100_000_001, 1), fmt).unwrap_err();
    assert!(err.to_string().contains("tiles"), "{err}");
}

#[test]
fn byte_adjustments_match_general_path_across_channel_and_alpha_values() {
    let r = Rect::new(-3, 5, 253, 7);
    let mut bytes = Vec::new();
    for alpha in [false, true] {
        for v in 0..=255u8 {
            bytes.extend([v, !v, v.rotate_left(3), if alpha { v } else { 255 }]);
        }
    }
    let source = Surface::from_interleaved(PixelFormat::RGBA8, r, &bytes);
    let soft = Surface::with_default(PixelFormat::GRAY8, &[0.4]);
    let mut levels = Adjustment::identity_levels();
    if let Adjustment::Levels { master, per_channel, .. } = &mut levels {
        master.gamma = 1.2;
        per_channel[0].out_black = 0.15;
        per_channel[2].in_white = 0.85;
    }
    let mut curves = Adjustment::identity_curves();
    if let Adjustment::Curves { per_channel, .. } = &mut curves {
        for (ch, mid) in per_channel.iter_mut().zip([0.2, 0.55, 0.8]) {
            *ch = [(0.0, 0.0), (0.5, mid), (1.0, 1.0)].map(|(input, output)| photocraft_doc::adjust::CurvePoint { input, output }).to_vec();
        }
    }
    for adj in [
        Adjustment::Invert,
        Adjustment::Posterize { levels: 7 },
        Adjustment::Threshold { level: 0.5 },
        levels,
        curves,
        Adjustment::HueSaturation {
            hue: 30.0,
            saturation: 25.0,
            lightness: -10.0,
            colorize: false,
            ranges: std::array::from_fn(photocraft_doc::adjust::HueRange::neutral),
            inactive: None,
        },
        Adjustment::HueSaturation {
            hue: -120.0,
            saturation: 100.0,
            lightness: 30.0,
            colorize: true,
            ranges: std::array::from_fn(photocraft_doc::adjust::HueRange::neutral),
            inactive: None,
        },
        Adjustment::HueSaturation {
            hue: -33.0,
            saturation: -17.0,
            lightness: 23.0,
            colorize: false,
            ranges: std::array::from_fn(|i| {
                let mut range = photocraft_doc::adjust::HueRange::neutral(i);
                range.lightness = i as f32 * 10.0;
                range.hue = i as f32 * -7.0;
                range
            }),
            inactive: None,
        },
        Adjustment::Exposure { exposure: -1.5, offset: 0.04, gamma: 1.6 },
        Adjustment::Exposure { exposure: 0.0, offset: 0.0, gamma: 1.0 },
        Adjustment::ColorBalance { shadows: [-45.0, 23.0, 0.0], midtones: [10.0, -18.0, 33.0], highlights: [40.0, 20.0, -10.0], preserve_luminosity: true },
        Adjustment::ColorBalance { shadows: [12.0, -3.0, 19.0], midtones: [-33.0, 23.0, 0.0], highlights: [0.0; 3], preserve_luminosity: false },
        Adjustment::BrightnessContrast { brightness: 23.0, contrast: -18.0, legacy: false },
        Adjustment::BrightnessContrast { brightness: -13.0, contrast: 34.0, legacy: true },
    ] {
        for fmt in [PixelFormat::GRAY8, PixelFormat::GRAYA8] {
            let gray: Vec<_> = bytes.as_chunks::<4>().0.iter().flat_map(|px| [px[0], px[3]].into_iter().take(fmt.channels())).collect();
            let original = Surface::from_interleaved(fmt, r, &gray);
            for selection in [None, Some(&soft)] {
                let expected = one_pass(&original, &adj, selection, fmt.mode);
                let mut actual = original.clone();
                adjust_surface(&mut actual, &adj, selection, fmt.mode).unwrap();
                assert_eq!(actual.to_interleaved(r), expected.to_interleaved(r));
                assert_eq!(actual.content_bounds(), expected.content_bounds());
            }
        }
        for selection in [None, Some(&soft)] {
            let expected = one_pass(&source, &adj, selection, ColorMode::Rgb);
            let mut actual = source.clone();
            adjust_surface(&mut actual, &adj, selection, ColorMode::Rgb).unwrap();
            assert_eq!(actual.to_interleaved(r), expected.to_interleaved(r));
        }
    }
}

#[test]
fn stored_byte_map_matches_general_storage_and_preserves_shared_clear_pixels() {
    let fmt = PixelFormat::RGBA8;
    let r = Rect::new(-5, 3, 3, 5);
    let mut source = Surface::with_default(fmt, &[0.2, 0.3, 0.4, 0.0]);
    source.write_region(r, &[0.6, 0.2, 0.4, 0.7].repeat((r.width() * r.height()) as usize));
    let far = Rect::new(800, 8, 802, 9);
    source.write_region(far, &[0.7, 0.4, 0.2, 0.0].repeat((far.width() * far.height()) as usize));
    let clear = photocraft_geom::TileCoord::new(4, 0);
    source.put_tiles([(clear, source.solid_tile(&source.default_pixel()))]);
    let mut result = source.clone();
    let bounds = source.tile_bounds();
    let before = source.to_interleaved(bounds);
    let expected = one_pass(&source, &Adjustment::Invert, None, ColorMode::Rgb);
    adjust_surface(&mut result, &Adjustment::Invert, None, ColorMode::Rgb).unwrap();
    assert_eq!(result.to_interleaved(bounds), expected.to_interleaved(bounds));
    assert_eq!(source.to_interleaved(bounds), before);
    assert!(expected.tiles().map(|(c, _)| c).eq(result.tiles().map(|(c, _)| c)));
    adjust_surface(&mut result, &Adjustment::Invert, None, ColorMode::Rgb).unwrap();
    assert_eq!(result.to_interleaved(bounds), before);
}

#[test]
fn adaptive_hue_matches_general_across_cached_and_direct_blocks() {
    let r = Rect::new(0, 0, TILE_SIZE, TILE_SIZE);
    let bytes: Vec<_> = (0..(TILE_SIZE * TILE_SIZE) as u32)
        .flat_map(|i| {
            let rgb = if i / 4096 % 2 == 0 { i.wrapping_mul(0x9e37_79b1) } else { (i % 4) * 0x244322 };
            let [red, green, blue, _] = rgb.to_le_bytes();
            [red, green, blue, (i % 256) as u8]
        })
        .collect();
    let source = Surface::from_interleaved(PixelFormat::RGBA8, r, &bytes);
    let adj = Adjustment::HueSaturation {
        hue: 30.,
        saturation: 25.,
        lightness: -10.,
        colorize: false,
        ranges: photocraft_doc::adjust::HueRange::defaults(),
        inactive: None,
    };
    let expected = one_pass(&source, &adj, None, ColorMode::Rgb);
    for mut actual in [source.clone(), Surface::from_interleaved(PixelFormat::RGBA8, r, &bytes)] {
        adjust_surface(&mut actual, &adj, None, ColorMode::Rgb).unwrap();
        assert_eq!(actual, expected);
    }
    assert_eq!(source.to_interleaved(r), bytes);
}
