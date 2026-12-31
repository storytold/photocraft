// Frozen pre-optimization dab kernel. Keep independent of the optimized implementation.
use super::*;
/// Keep the allocation-heavy scalar kernel independent so optimizations cannot silently change pickup or blending.
fn reference(
    work: &mut crate::retouch::Region,
    fp: &crate::retouch::Footprint,
    fmt: photocraft_color::PixelFormat,
    sample: Option<&Surface>,
    m: &MixerSettings,
    state: &mut MixerState,
    lock_transparency: bool,
) {
    let n = fmt.channels();
    let a = alpha_index(&fmt);
    let nc = fmt.mode.color_channels();
    let native = |c: [f32; 4]| {
        let mut v = from_rgba(&fmt, c);
        if let Some(ai) = a {
            v[ai] = 1.0;
        }
        v
    };
    let res = state.reservoir.map(native);
    let mut amount = if res.is_some() { state.amount.clamp(0.0, 1.0) } else { 0.0 };
    let mut pickup: Option<Vec<f32>> = state.pickup.map(native);
    let mut next = None;
    let (wet, mix, flow, load) = (m.wet.clamp(0.0, 1.0), m.mix.clamp(0.0, 1.0), m.flow.clamp(0.0, 1.0), m.load.clamp(0.0, 1.0));
    // The supply drain (#11943) is shared with the optimized kernel; it is not pickup or blending.
    // The dab deposits what is left at its own distance, so the drain comes before the deposit.
    let fresh = state.last_dab.is_none_or(|index| fp.index > index);
    let before = if fresh && state.last_dab.is_some() { state.travelled } else { 0.0 };
    let after = if fresh && fp.dab.path.is_finite() { fp.dab.path.max(before) } else { before };
    let left = supply_left(load, before);
    amount = if left > 0.0 { amount * supply_left(load, after) / left } else { 0.0 };
    let mut acc = vec![0.0f32; n];
    let mut paint = vec![0.0f32; n];
    // Transfer › Wetness / Mix Jitter scale the settings per dab.
    let (wet, mix) = (wet * fp.dab.wet.clamp(0.0, 1.0), mix * fp.dab.mix.clamp(0.0, 1.0));
    // Sample the canvas under the dab.
    acc.iter_mut().for_each(|v| *v = 0.0);
    let (mut wsum, mut asum) = (0.0f32, 0.0f32);
    let r = fp.rect.intersect(&work.rect);
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            let w = fp.at(x, y);
            if w <= 0.0 {
                continue;
            }
            let w = pickup_weight(w);
            let px: Vec<f32> = match sample {
                Some(s) => {
                    let v = s.pixel(x, y);
                    if s.format() == fmt { v } else { from_rgba(&fmt, s.rgba(x, y)) }
                }
                None => work.px(x, y).to_vec(),
            };
            let al = a.map_or(1.0, |ai| px[ai]);
            for c in 0..nc {
                acc[c] += px[c] * w * al;
            }
            wsum += w;
            asum += w * al;
        }
    }
    if asum > 1e-6 && wet > 0.0 {
        let ca = asum / wsum.max(1e-6);
        let canvas: Vec<f32> = (0..n).map(|c| if c < nc { acc[c] / asum } else { 1.0 }).collect();
        // The dab paints with what was picked up before it, the first dab of a stroke with its own (#33481).
        let carried = pickup.clone().unwrap_or_else(|| canvas.clone());
        let moved: Vec<f32> = carried.iter().zip(&canvas).map(|(p, c)| p + (c - p) * (pickup_step(wet, mix) * ca)).collect();
        let first = state.last_dab.is_none_or(|index| fp.index <= index);
        pickup = Some(if first { moved.clone() } else { carried });
        next = Some(moved);
    }
    // The load's strength and its weight in the colour: the same while nothing is picked up (#11944), the colour
    // weight of the wet-mix model once something is (#11942).
    let (load_strength, wr) = match (&res, &pickup) {
        (None, _) => (0.0, 0.0),
        (Some(_), None) => (amount, amount),
        (Some(_), Some(_)) => (amount * (1.0 - mix * wet), amount * load_share(wet, mix)),
    };
    let (canvas_strength, wp) = if pickup.is_some() { (mix * wet, 1.0 - load_share(wet, mix)) } else { (0.0, 0.0) };
    let (strength, total) = (load_strength + canvas_strength, wr + wp);
    // The canvas paint that stays under its own pixel at a low Wet (#33481).
    let keep = |color: &mut [f32], under: &[f32], weight: f32| {
        if let Some(carried) = &pickup {
            for c in 0..nc {
                color[c] += (under[c] - carried[c]) * ((1.0 - drag_share(wet, mix)) * a.map_or(1.0, |ai| under[ai]) * wp / weight);
            }
        }
    };
    if total > 1e-6 && strength > 1e-6 {
        for c in 0..n {
            let rv = res.as_ref().map_or(0.0, |v| v[c]);
            let pv = pickup.as_ref().map_or(0.0, |v| v[c]);
            paint[c] = (rv * wr + pv * wp) / total;
        }
        let dep = strength.min(1.0) * flow;
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let k = fp.at(x, y) * dep;
                if k > 0.0 {
                    let under = match sample {
                        Some(s) if s.format() == fmt => s.pixel(x, y),
                        Some(s) => from_rgba(&fmt, s.rgba(x, y)),
                        None => work.px(x, y).to_vec(),
                    };
                    if let Some(load) = &state.spatial {
                        let loaded = load_at(load, &fp.dab, x as f32 + 0.5, y as f32 + 0.5);
                        let local = from_rgba(&fmt, loaded);
                        let local_wr = wr * loaded[3];
                        let local_total = local_wr + wp;
                        let local_strength = load_strength * loaded[3] + canvas_strength;
                        if local_total > 1e-6 && local_strength > 1e-6 {
                            let mut mixed = paint.clone();
                            for (c, value) in mixed.iter_mut().enumerate() {
                                *value = (local.get(c).copied().unwrap_or(0.0) * local_wr
                                    + pickup.as_ref().and_then(|p| p.get(c)).copied().unwrap_or(0.0) * wp)
                                    / local_total;
                            }
                            if let Some(ai) = a
                                && let Some(alpha) = mixed.get_mut(ai)
                            {
                                *alpha = 1.0;
                            }
                            keep(&mut mixed, &under, local_total);
                            over_native(&fmt, work.px_mut(x, y), &mixed, fp.at(x, y) * local_strength.min(1.0) * flow, lock_transparency);
                        }
                    } else {
                        let mut mixed = paint.clone();
                        keep(&mut mixed, &under, total);
                        over_native(&fmt, work.px_mut(x, y), &mixed, k, lock_transparency);
                    }
                }
            }
        }
    }
    state.travelled = after;
    state.last_dab = Some(fp.index);
    state.amount = amount;
    state.pickup = next.or(pickup).map(|p| to_rgba(&fmt, &p));
}

/// The incremental kernel matches the frozen reference across color models, bit depths and spatial loads.
#[test]
fn contiguous_mixer_matches_frozen_kernel_across_models_depths_and_spatial_loads() {
    use crate::retouch::Region;
    use crate::{BrushContext, BrushSettings, Stroke, StrokePoint};
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    let rect = Rect::new(-16, -16, 32, 32);
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for alpha in [false, true] {
                let fmt = PixelFormat::new(mode, depth, alpha);
                let mut surface = Surface::new(fmt);
                let values: Vec<_> = (0..rect.width() * rect.height()).flat_map(|i| from_rgba(&fmt, [(i % 31) as f32 / 30.0, 0.3, 0.7, 0.6])).collect();
                surface.write_region(rect, &values);
                let mut source = Surface::new(PixelFormat::RGBA32F);
                source.fill_rect(rect, &[0.8, 0.2, 0.1, 0.75]);
                let brush = BrushSettings { size: 24.0, angle: 33.0, roundness: 0.6, pressure_size: false, ..Default::default() };
                let dabs = crate::dabs(&Stroke { brush: brush.clone(), points: vec![StrokePoint::new(4.0, 4.0, 1.0)] });
                let ctx = BrushContext::new(&brush);
                for spatial in [false, true] {
                    for sample in [None, Some(&source), Some(&surface)] {
                        for lock in [false, true] {
                            let mut state = MixerState::default();
                            state.load([0.1, 0.8, 0.2, 1.0]);
                            if spatial {
                                state.spatial =
                                    Some((0..4096).map(|i| [if i % 64 < 32 { 1.0 } else { 0.0 }, 0.2, 0.8, if i % 7 == 0 { 0.0 } else { 1.0 }]).collect());
                            }
                            let mut expected_state = state.clone();
                            let mut actual = Region::read(&surface, rect);
                            let mut expected = actual.clone();
                            let settings = MixerSettings::default();
                            for (index, dab) in dabs.iter().enumerate() {
                                let fp = ctx.footprint(dab, index);
                                reference(&mut expected, &fp, fmt, sample, &settings, &mut expected_state, lock);
                                apply_mixer_dab(&mut actual, &fp, fmt, sample, &settings, &mut state, lock);
                            }
                            assert_eq!(actual, expected, "{mode:?} {depth:?} alpha={alpha} spatial={spatial} lock={lock}");
                            assert_eq!(state, expected_state);
                        }
                    }
                }
            }
        }
    }
}

/// Dry dabs must preserve both the painted pixels and the carried pickup across transitions.
#[test]
fn dry_and_wet_transitions_match_frozen_kernel() {
    use crate::retouch::Region;
    use crate::{BrushContext, BrushSettings, Dab};
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use photocraft_geom::Point;

    let rect = Rect::new(0, 0, 48, 48);
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for alpha in [false, true] {
                let fmt = PixelFormat::new(mode, depth, alpha);
                let mut surface = Surface::new(fmt);
                surface.fill_rect(rect, &from_rgba(&fmt, [0.25, 0.5, 0.75, 0.6]));
                let mut source = Surface::new(PixelFormat::RGBA32F);
                source.fill_rect(rect, &[0.7, 0.1, 0.3, 0.8]);
                let ctx = BrushContext::new(&BrushSettings { size: 16.0, ..Default::default() });
                for spatial in [false, true] {
                    for loaded in [false, true] {
                        for sample in [None, Some(&source)] {
                            for lock in [false, true] {
                                let mut actual = Region::read(&surface, rect);
                                let mut expected = actual.clone();
                                let mut state = MixerState::default();
                                if loaded {
                                    state.load([0.8, 0.2, 0.1, 1.0]);
                                }
                                if spatial {
                                    state.spatial = Some(vec![[0.2, 0.8, 0.4, 0.7]; 4096]);
                                }
                                let mut expected_state = state.clone();
                                for (i, (base_wet, dab_wet, mix)) in
                                    [(0.7, 1.0, 0.0), (0.0, 1.0, 0.7), (0.7, 0.0, 0.7), (0.7, 1.0, 0.7), (0.1, 1.0, 1.0)].into_iter().enumerate()
                                {
                                    let mut dab = Dab::round(Point::new(20.0 + i as f64, 20.0), 8.0, 1.0);
                                    dab.wet = dab_wet;
                                    let fp = ctx.footprint(&dab, i);
                                    let settings = MixerSettings { wet: base_wet, mix, ..Default::default() };
                                    reference(&mut expected, &fp, fmt, sample, &settings, &mut expected_state, lock);
                                    apply_mixer_dab(&mut actual, &fp, fmt, sample, &settings, &mut state, lock);
                                    assert_eq!(actual, expected, "{mode:?} {depth:?} alpha={alpha} spatial={spatial} loaded={loaded} lock={lock} dab={i}");
                                    assert_eq!(state, expected_state, "mixer state after dab {i}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A sample surface is read only under the dab: dabs that overhang the working rectangle or sit in
/// a corner of a much larger one still match the frozen kernel.
#[test]
fn sampled_dabs_clipped_by_the_working_rectangle_match_frozen_kernel() {
    use crate::retouch::Region;
    use crate::{BrushContext, BrushSettings, Dab};
    use photocraft_color::{PixelFormat, SampleType};
    use photocraft_geom::Point;

    let work_rect = Rect::new(10, 10, 60, 50);
    let fmt = PixelFormat::new(photocraft_color::ColorMode::Cmyk, SampleType::U16, true);
    let mut surface = Surface::new(fmt);
    surface.fill_rect(Rect::new(0, 0, 80, 80), &from_rgba(&fmt, [0.25, 0.5, 0.75, 0.9]));
    let mut source = Surface::new(PixelFormat::RGBA32F);
    for y in 0..80 {
        for x in 0..80 {
            source.fill_rect(Rect::new(x, y, x + 1, y + 1), &[x as f32 / 80.0, y as f32 / 80.0, 0.3, 0.8]);
        }
    }
    let ctx = BrushContext::new(&BrushSettings { size: 30.0, ..Default::default() });
    for sample in [&source, &surface] {
        let mut actual = Region::read(&surface, work_rect);
        let mut expected = actual.clone();
        let mut state = MixerState::default();
        state.load([0.8, 0.2, 0.1, 1.0]);
        let mut expected_state = state.clone();
        // Overhanging the left edge, a corner, and the middle.
        for (i, (x, y)) in [(8.0, 30.0), (62.0, 52.0), (30.0, 12.0), (35.0, 30.0)].into_iter().enumerate() {
            let fp = ctx.footprint(&Dab::round(Point::new(x, y), 12.0, 1.0), i);
            let settings = MixerSettings { wet: 0.8, mix: 0.7, ..Default::default() };
            reference(&mut expected, &fp, fmt, Some(sample), &settings, &mut expected_state, false);
            apply_mixer_dab(&mut actual, &fp, fmt, Some(sample), &settings, &mut state, false);
            assert_eq!(actual, expected, "dab {i}");
            assert_eq!(state, expected_state, "state after dab {i}");
        }
    }
}

/// A dab that has walked a path deposits the supply left at its own distance, as the frozen kernel
/// does: low Load, dabs along a growing path, one repeated index, and a first dab already far along.
#[test]
fn dabs_along_a_walked_path_match_frozen_kernel() {
    use crate::retouch::Region;
    use crate::{BrushContext, BrushSettings, Dab};
    use photocraft_color::PixelFormat;
    use photocraft_geom::Point;

    let rect = Rect::new(0, 0, 48, 48);
    let fmt = PixelFormat::RGBA8;
    let mut surface = Surface::new(fmt);
    surface.fill_rect(rect, &from_rgba(&fmt, [0.25, 0.5, 0.75, 0.6]));
    let ctx = BrushContext::new(&BrushSettings { size: 16.0, ..Default::default() });
    for load in [0.0, 0.01, 0.05] {
        for (wet, mix) in [(0.0, 0.0), (0.7, 0.7)] {
            let mut actual = Region::read(&surface, rect);
            let mut expected = actual.clone();
            let mut state = MixerState::default();
            state.load([0.8, 0.2, 0.1, 1.0]);
            let mut expected_state = state.clone();
            let settings = MixerSettings { wet, mix, load, ..Default::default() };
            for (i, (index, path)) in [(0, 300.0), (1, 450.0), (1, 700.0), (2, 380.0), (3, 900.0)].into_iter().enumerate() {
                let mut dab = Dab::round(Point::new(20.0 + i as f64, 20.0), 8.0, 1.0);
                dab.path = path;
                let fp = ctx.footprint(&dab, index);
                reference(&mut expected, &fp, fmt, None, &settings, &mut expected_state, false);
                apply_mixer_dab(&mut actual, &fp, fmt, None, &settings, &mut state, false);
                assert_eq!(actual, expected, "load={load} wet={wet} dab={i}");
                assert_eq!(state, expected_state, "mixer state after dab {i} at load={load} wet={wet}");
            }
        }
    }
}
