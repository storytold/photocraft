//! Magic Eraser: erase a wand [`Region`] to transparency (or, on a layer with locked transparency,
//! to a colour), tile by tile.
//!
//! Works in the surface's own channels at any depth and in any colour model: only the alpha
//! channel changes (or, under a transparency lock, the colour channels move toward `lock_color`).

use photocraft_color::{ColorMode, SampleType, read_sample, write_sample};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::selection::Region;

/// The strength (0–1) the Magic Eraser's Opacity `percent` erases with on a layer of `mode` at `depth`: the
/// `amount` of [`magic_erase`].
///
/// In 8-bit RGB the reference application steps it in 255ths, round(percent × 2.55) / 255, so 50 % is 128/255 and
/// three clicks on an opaque pixel leave alpha 127, 63, 31 (#18069). Other depths and colour modes are not measured
/// and keep percent / 100.
pub fn opacity_strength(percent: f32, mode: ColorMode, depth: SampleType) -> f32 {
    if mode == ColorMode::Rgb && depth == SampleType::U8 {
        // × 255 before ÷ 100, so that 50 % is exactly 127.5 and rounds up to the measured 128.
        (percent * 255.0 / 100.0).round() / 255.0
    } else {
        percent / 100.0
    }
}

/// Coverage (0–255) of an 8-bit RGB Magic Eraser anti-alias fringe pixel `p` just outside the
/// matched region around `target`, with whole-number tolerance `tol` (#11996).
///
/// For opaque colours, uses the Magic Eraser's spread distance (`max(0, dR, dG, dB) - min(0, dR, dG, dB)`,
/// #11995) with a linear fade past `tol`: a single-channel or opposite-sign step fades to zero over
/// `106 + 0.25 * tol` levels (106 at Tolerance 0, 114 at Tolerance 32), while same-direction
/// multi-channel steps widen smoothly up to 255 levels by the co-moving share
/// `clamp((|dR + dG + dB| - spread) / spread, 0, 1)`. Partly transparent seeds or neighbours were
/// not measured in #11996 and keep the wand's per-channel 216-level fade.
fn magic_eraser_fringe(p: [u8; 4], target: [u8; 4], tol: f32) -> u8 {
    if p[3] == 255 && target[3] == 255 {
        let d = [i32::from(p[0]) - i32::from(target[0]), i32::from(p[1]) - i32::from(target[1]), i32::from(p[2]) - i32::from(target[2])];
        let spread = d.iter().copied().fold(0, i32::max) - d.iter().copied().fold(0, i32::min);
        let over = (spread as f32 - tol).max(0.0);
        let sum = (d[0] + d[1] + d[2]).abs() as f32;
        let co = if spread > 0 { ((sum - spread as f32) / spread as f32).clamp(0.0, 1.0) } else { 0.0 };
        let single = 106.0 + 0.25 * tol;
        let width = single + (255.0 - single) * co;
        ((1.0 - over / width).clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        let largest = (0..3).map(|c| i32::from(p[c]).abs_diff(i32::from(target[c]))).max().unwrap_or(0) as f32;
        let over = (largest - tol).max(0.0);
        let alpha = f32::from(p[3].min(target[3]));
        let k = (1.0 - over / 216.0).clamp(0.0, 1.0) * (alpha / 255.0).clamp(0.0, 1.0);
        (k * 255.0).round() as u8
    }
}

/// Adds the 1-pixel anti-alias fringe to a hard 8-bit RGB Magic Eraser `region` (#11996).
///
/// Matched pixels keep full coverage (255) right up to the border; only the first non-matching
/// 8-neighbour outside the region receives partial coverage from [`magic_eraser_fringe`].
pub fn apply_anti_alias_fringe(img: &[[u8; 4]], area: Rect, seed: (i32, i32), tolerance: f32, region: &mut Region) {
    if area.is_empty() || region.bbox.is_empty() || !area.contains(seed.0, seed.1) {
        return;
    }
    let area_w = area.width() as usize;
    let Some(area_len) = area_w.checked_mul(area.height() as usize) else { return };
    if img.len() != area_len {
        return;
    }
    let old_bbox = region.bbox;
    let old_w = old_bbox.width() as usize;
    let Some(old_len) = old_w.checked_mul(old_bbox.height() as usize) else { return };
    if region.mask.len() != old_len {
        return;
    }
    let Some(seed_idx) = (seed.1.abs_diff(area.y0) as usize).checked_mul(area_w).and_then(|r| r.checked_add(seed.0.abs_diff(area.x0) as usize)) else {
        return;
    };
    let Some(&target) = img.get(seed_idx) else { return };
    let bbox = Rect::new(
        old_bbox.x0.saturating_sub(1).max(area.x0),
        old_bbox.y0.saturating_sub(1).max(area.y0),
        old_bbox.x1.saturating_add(1).min(area.x1),
        old_bbox.y1.saturating_add(1).min(area.y1),
    );
    if bbox.is_empty() {
        return;
    }
    let bw = bbox.width() as usize;
    let bh = bbox.height() as usize;
    let Some(new_len) = bw.checked_mul(bh) else { return };
    let tol = if tolerance.is_finite() { (tolerance + 1e-3).floor().max(0.0) } else { 0.0 };
    let old_mask = &region.mask;
    let old_at = |x: i32, y: i32| -> u8 {
        if !old_bbox.contains(x, y) {
            return 0;
        }
        (y.abs_diff(old_bbox.y0) as usize)
            .checked_mul(old_w)
            .and_then(|r| r.checked_add(x.abs_diff(old_bbox.x0) as usize))
            .and_then(|i| old_mask.get(i))
            .copied()
            .unwrap_or(0)
    };
    let touches_hard = |x: i32, y: i32| -> bool {
        (-1i32..=1).any(|dy| (-1i32..=1).any(|dx| (dx, dy) != (0, 0) && x.checked_add(dx).zip(y.checked_add(dy)).is_some_and(|(nx, ny)| old_at(nx, ny) != 0)))
    };
    let mut mask = vec![0u8; new_len];
    let fill_row = |yy: usize, out: &mut [u8]| {
        let y = bbox.y0 + yy as i32;
        let row_base = (y.abs_diff(area.y0) as usize).saturating_mul(area_w);
        for (xx, o) in out.iter_mut().enumerate() {
            let x = bbox.x0 + xx as i32;
            let v = old_at(x, y);
            if v != 0 {
                *o = v;
            } else if touches_hard(x, y)
                && let Some(&p) = img.get(row_base.saturating_add(x.abs_diff(area.x0) as usize))
            {
                *o = magic_eraser_fringe(p, target, tol);
            }
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        mask.par_chunks_mut(bw).enumerate().for_each(|(yy, row)| fill_row(yy, row));
    }
    #[cfg(target_arch = "wasm32")]
    mask.chunks_mut(bw).enumerate().for_each(|(yy, row)| fill_row(yy, row));
    region.bbox = bbox;
    region.mask = mask;
}

/// Whether `selection` covers any pixel of `region`: a Magic Eraser click whose region lies wholly
/// outside the selection erases nothing, and records no history step (#11997).
pub fn region_selected(region: &Region, selection: &Surface) -> bool {
    let bbox = region.bbox;
    let (bw, sc) = (bbox.width() as usize, selection.channels());
    bbox.tiles().map(|tc| tc.rect().intersect(&bbox)).filter(|r| !r.is_empty()).any(|r| {
        let (w, v) = (r.width() as usize, selection.read_region(r));
        (r.y0..r.y1).any(|y| {
            (r.x0..r.x1).any(|x| {
                let c = region.mask.get((y - bbox.y0) as usize * bw + (x - bbox.x0) as usize).copied().unwrap_or(0);
                c != 0 && v.get(((y - r.y0) as usize * w + (x - r.x0) as usize) * sc).is_some_and(|s| *s > 0.0)
            })
        })
    })
}

/// Erases `region` from `target` at `amount` (0–1, the tool's opacity), weighted by the selection's
/// coverage. With `lock_color` (native colour channels, e.g. the background colour converted to the
/// surface's model) the pixels are painted toward that colour instead and alpha is kept, as
/// Photoshop does on layers with locked transparency. Returns the damaged rectangle.
pub fn magic_erase(target: &mut Surface, region: &Region, amount: f32, selection: Option<&Surface>, lock_color: Option<&[f32]>) -> Rect {
    let amount = if amount.is_finite() { amount.clamp(0.0, 1.0) } else { 0.0 };
    let bbox = region.bbox;
    let bw = bbox.width() as usize;
    let Some(pixels) = bw.checked_mul(bbox.height() as usize) else { return Rect::EMPTY };
    if bbox.is_empty() || amount <= 0.0 || region.mask.len() != pixels {
        return Rect::EMPTY;
    }
    let fmt = target.format();
    let nc = fmt.mode.color_channels();
    let alpha = fmt.alpha.then_some(nc);
    // Without alpha and without a lock colour there is nothing an eraser can do.
    if alpha.is_none() && lock_color.is_none() {
        return Rect::EMPTY;
    }
    let lock: Option<Vec<f32>> = lock_color.map(|c| (0..nc).map(|i| c.get(i).copied().unwrap_or(0.0)).collect());
    let rects: Vec<Rect> = bbox.tiles().map(|tc| tc.rect().intersect(&bbox)).filter(|r| !r.is_empty()).collect();
    let src: &Surface = target;
    let (sample, bpp) = (fmt.sample, fmt.bytes_per_pixel());
    // Each tile is edited as encoded bytes (only the touched samples are decoded), in parallel;
    // the results are copied back serially.
    let work = |r: Rect| -> Option<(Rect, Vec<u8>)> {
        let w = r.width() as usize;
        let cov = |x: i32, y: i32| region.mask.get((y - bbox.y0) as usize * bw + (x - bbox.x0) as usize).copied().unwrap_or(0);
        // Skip tiles the region doesn't touch.
        if !(r.y0..r.y1).any(|y| (r.x0..r.x1).any(|x| cov(x, y) != 0)) {
            return None;
        }
        let mut bytes = src.to_interleaved(r);
        let sel = selection.map(|s| (s.channels(), s.read_region(r)));
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let c = cov(x, y);
                if c == 0 {
                    continue;
                }
                let i = (y - r.y0) as usize * w + (x - r.x0) as usize;
                let s = sel.as_ref().map_or(1.0, |(sc, v)| v.get(i * sc).copied().unwrap_or(0.0));
                let k = f32::from(c) / 255.0 * amount * s;
                if k <= 0.0 {
                    continue;
                }
                let Some(px) = bytes.get_mut(i * bpp..(i + 1) * bpp) else { continue };
                match (&lock, alpha) {
                    (Some(col), _) => {
                        for (ch, t) in col.iter().enumerate() {
                            let v = read_sample(px, sample, ch);
                            write_sample(px, sample, ch, v + (t - v) * k);
                        }
                    }
                    (None, Some(a)) => {
                        let v = read_sample(px, sample, a) * (1.0 - k);
                        if k >= 1.0 || v <= 0.0 {
                            // Fully erased pixels become the empty pixel, so tiles can be pruned.
                            px.fill(0);
                        } else {
                            write_sample(px, sample, a, v);
                        }
                    }
                    (None, None) => {}
                }
            }
        }
        Some((r, bytes))
    };
    #[cfg(not(target_arch = "wasm32"))]
    let done: Vec<(Rect, Vec<u8>)> = {
        use rayon::prelude::*;
        rects.into_par_iter().filter_map(work).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let done: Vec<(Rect, Vec<u8>)> = rects.into_iter().filter_map(work).collect();
    let mut dmg = Rect::EMPTY;
    for (r, bytes) in done {
        target.write_interleaved(r, &bytes);
        dmg = dmg.union(&r);
    }
    if lock.is_none() {
        target.prune();
    }
    dmg
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use photocraft_raster::from_rgba;

    fn region(bbox: Rect, v: u8) -> Region {
        Region { bbox, mask: vec![v; bbox.width() as usize * bbox.height() as usize] }
    }

    #[test]
    fn erases_alpha_in_every_format() {
        for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Grayscale, ColorMode::Lab] {
            for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
                let fmt = PixelFormat::new(mode, sample, true);
                let mut s = Surface::new(fmt);
                s.fill_rect(Rect::new(0, 0, 600, 300), &from_rgba(&fmt, [0.2, 0.5, 0.7, 1.0]));
                let before = s.pixel(10, 10);
                let d = magic_erase(&mut s, &region(Rect::new(0, 0, 300, 300), 255), 1.0, None, None);
                assert_eq!(d, Rect::new(0, 0, 300, 300));
                assert_eq!(s.rgba(10, 10)[3], 0.0, "{fmt:?}");
                assert_eq!(s.pixel(400, 10), before, "outside the region is untouched {fmt:?}");
                // Half opacity halves alpha and keeps colour.
                let mut h = Surface::new(fmt);
                h.fill_rect(Rect::new(0, 0, 10, 10), &from_rgba(&fmt, [0.2, 0.5, 0.7, 1.0]));
                magic_erase(&mut h, &region(Rect::new(0, 0, 10, 10), 255), 0.5, None, None);
                let p = h.pixel(5, 5);
                let a = fmt.mode.color_channels();
                assert!((p[a] - 0.5).abs() < 0.01, "{fmt:?} {p:?}");
                assert!((p[0] - before[0]).abs() < 1e-6, "colour kept {fmt:?}");
            }
        }
    }

    #[test]
    fn respects_selection_and_lock() {
        let fmt = PixelFormat::RGBA8;
        let mut s = Surface::new(fmt);
        s.fill_rect(Rect::new(0, 0, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
        let mut sel = Surface::new(PixelFormat::GRAY8);
        sel.fill_rect(Rect::new(0, 0, 10, 20), &[1.0]);
        magic_erase(&mut s, &region(Rect::new(0, 0, 20, 20), 255), 1.0, Some(&sel), None);
        assert_eq!(s.rgba(5, 5)[3], 0.0);
        assert_eq!(s.rgba(15, 5)[3], 1.0);
        // Locked transparency paints the lock colour, alpha kept.
        let mut l = Surface::new(fmt);
        l.fill_rect(Rect::new(0, 0, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
        magic_erase(&mut l, &region(Rect::new(0, 0, 20, 20), 255), 1.0, None, Some(&[1.0, 1.0, 1.0]));
        assert_eq!(l.rgba(5, 5), [1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn oversized_region_mask_is_rejected_without_overflow() {
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(Rect::new(0, 0, 1, 1), &[1.0, 0.0, 0.0, 1.0]);
        let before = s.pixel(0, 0);
        let oversized = Region { bbox: Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX), mask: vec![255] };
        assert_eq!(magic_erase(&mut s, &oversized, 1.0, None, None), Rect::EMPTY);
        assert_eq!(s.pixel(0, 0), before);
    }

    #[test]
    fn degenerate_inputs_do_nothing() {
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(Rect::new(0, 0, 4, 4), &[1.0, 0.0, 0.0, 1.0]);
        let orig = s.clone();
        // Mask length mismatch, zero/NaN amount, empty box.
        assert!(magic_erase(&mut s, &Region { bbox: Rect::new(0, 0, 4, 4), mask: vec![255; 3] }, 1.0, None, None).is_empty());
        assert!(magic_erase(&mut s, &region(Rect::new(0, 0, 4, 4), 255), f32::NAN, None, None).is_empty());
        assert!(magic_erase(&mut s, &region(Rect::EMPTY, 255), 1.0, None, None).is_empty());
        assert_eq!(s, orig);
        // No alpha channel and no lock colour: nothing to erase.
        let mut g = Surface::new(PixelFormat::GRAY8);
        assert!(magic_erase(&mut g, &region(Rect::new(0, 0, 4, 4), 255), 1.0, None, None).is_empty());
    }
}

#[cfg(test)]
#[path = "magic_eraser_opacity_strength_tests.rs"]
mod magic_eraser_opacity_strength_tests;
