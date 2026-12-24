//! Field Blur over the whole output area in row bands. Each level a band needs is blurred once
//! over the band plus one halo, instead of once per output tile with a halo of its own (1.5x the
//! tile area at blur 15, 3x at blur 50). The result matches the tiled kernel up to float rounding:
//! both read the same pixels, and every level's reach stays inside the halo.

use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

use super::{Blend, FieldMap, LEVELS, hat_weight, level_sigmas};
use crate::fxutil::{gauss_blur_n_par, unpremul_px};
use crate::image::{Image, premultiply};
use crate::photo_util::{par_map, par_rows};
use crate::{FilterParams, Halo};

/// Bytes one band may hold: its source window, one blurred level and the column pass's copy of
/// it, the σ map and the result.
pub(crate) const BAND_BUDGET: u64 = 256 << 20;

/// Samples per task when a band's source is read in parallel.
const COPY_SAMPLES: usize = 64 * 1024;

/// Below this many output rows per band the halo outweighs the band, so the tiled kernel runs.
const MIN_BAND_ROWS: u64 = 64;

/// The band layout for an output area: rows per band and the bytes one band holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bands {
    pub(crate) rows: u32,
    pub(crate) bytes: u64,
}

impl Bands {
    /// `None` when even [`MIN_BAND_ROWS`] rows exceed `budget` (very wide areas or halos).
    pub(crate) fn plan(area: Rect, halo: i32, channels: usize, budget: u64) -> Option<Self> {
        if area.is_empty() || channels == 0 || halo < 0 {
            return None;
        }
        let (w, h, n) = (u64::from(area.width()), u64::from(area.height()), channels as u64);
        let pad = 2 * u64::try_from(halo).ok()?;
        // f32 samples: window, level and column copy at (w + pad) × (rows + pad) × n; the
        // result at w × rows × n and the σ map at w × rows.
        let bytes = |rows: u64| -> Option<u64> {
            let window = w.checked_add(pad)?.checked_mul(rows.checked_add(pad)?)?.checked_mul(n)?.checked_mul(3)?;
            let output = w.checked_mul(rows)?.checked_mul(n + 1)?;
            // The per-row span table (`spans` in `apply`) is not f32 samples.
            let spans = rows.checked_mul(std::mem::size_of::<[(usize, usize); LEVELS + 1]>() as u64)?;
            window.checked_add(output)?.checked_mul(4)?.checked_add(spans)
        };
        let fixed = bytes(0)?;
        let per_row = bytes(1)?.checked_sub(fixed)?;
        let fit = budget.checked_sub(fixed)? / per_row.max(1);
        if fit < MIN_BAND_ROWS.min(h) {
            return None;
        }
        // Equal bands, so the last one is not a thin sliver with a full halo.
        let count = h.div_ceil(fit.min(h));
        let rows = h.div_ceil(count);
        Some(Self { rows: u32::try_from(rows).ok()?, bytes: bytes(rows)? })
    }
}

/// The layer a filter reads and writes: its pixels, the selection mixed into the result, and
/// the extent whose edge pixels repeat beyond it.
#[derive(Clone, Copy)]
pub(crate) struct Layer<'a> {
    pub(crate) surface: &'a Surface,
    pub(crate) selection: Option<&'a Surface>,
    pub(crate) extent: Option<Rect>,
}

/// Field Blur through [`Bands`] of at most `budget` bytes. `None` declines (another filter,
/// nothing to blur, or an area too wide for the budget): the caller runs the tiled kernel.
/// `Some(None)` is a cancellation.
pub(crate) fn apply(layer: Layer, params: &FilterParams, area: Rect, bounds: Rect, ctl: &Interrupt, budget: u64) -> Option<Option<Surface>> {
    let Layer { surface, selection, extent } = layer;
    let FilterParams::FieldBlur { pins } = params else { return None };
    let map = FieldMap::new(pins, bounds).filter(|m| m.smax >= 0.3)?;
    let Halo::Radius(halo) = params.halo_for(bounds) else { return None };
    // A window that misses the extent is read unclamped; keep that case on the tiled path.
    if area.is_empty() || extent.is_some_and(|e| area.intersect(&e) != area) {
        return None;
    }
    let fmt = surface.format();
    let n = fmt.channels();
    let plan = Bands::plan(area, halo, n, budget)?;
    let ctx = crate::Ctx { bounds, mode: fmt.mode, alpha: fmt.alpha };
    let lv = level_sigmas(map.smax);
    let bands: Vec<Rect> =
        (area.y0..area.y1).step_by(plan.rows as usize).map(|y| Rect::new(area.x0, y, area.x1, y.saturating_add(plan.rows as i32).min(area.y1))).collect();
    let read = |r: Rect| match extent {
        Some(e) => Image::read_clamped(surface, r, e),
        None => Image::read(surface, r),
    };
    let mut out = surface.clone();
    let ow = area.width() as usize;
    for (bi, &band) in bands.iter().enumerate() {
        if ctl.cancelled() {
            return Some(None);
        }
        let win = band.inflate(halo);
        let ww = win.width() as usize;
        let oh = band.height() as usize;
        let p = read_window(surface, win, extent, n, ctx.alpha);
        let mut sig = vec![0.0f32; ow * oh];
        par_rows(&mut sig, ow, 1, |row, s| {
            let y = band.y0 + row as i32;
            for (i, s) in s.iter_mut().enumerate() {
                *s = map.sigma((area.x0 + i as i32) as f32 + 0.5, y as f32 + 0.5).clamp(0.0, map.smax);
            }
        });
        // Per level, the output pixels that weigh it: each level is blurred only over their
        // bounding box plus the halo (a level covers a ring of the σ map, not the whole band).
        let spans: Vec<[(usize, usize); LEVELS + 1]> = par_map(oh, |row| {
            let mut spans = [(usize::MAX, 0); LEVELS + 1];
            for (i, &s) in sig[row * ow..][..ow].iter().enumerate() {
                for (k, span) in spans.iter_mut().enumerate() {
                    if hat_weight(&lv, k, s, Blend::Snapped) > 0.0 {
                        *span = (span.0.min(i), i + 1);
                    }
                }
            }
            spans
        });
        let needed: Vec<(usize, Rect)> = (0..=LEVELS)
            .filter_map(|k| {
                let rows: Vec<usize> = (0..oh).filter(|&row| spans[row][k].0 < spans[row][k].1).collect();
                let (&first, &last) = (rows.first()?, rows.last()?);
                let x0 = rows.iter().map(|&row| spans[row][k].0).min()?;
                let x1 = rows.iter().map(|&row| spans[row][k].1).max()?;
                Some((k, Rect::new(band.x0 + x0 as i32, band.y0 + first as i32, band.x0 + x1 as i32, band.y0 + last as i32 + 1)))
            })
            .collect();
        let mut acc = vec![0.0f32; ow * oh * n];
        let mut buf: Vec<f32> = Vec::new();
        for (li, &(k, used)) in needed.iter().enumerate() {
            if ctl.cancelled() {
                return Some(None);
            }
            let (level, lr): (&[f32], Rect) = if k == 0 {
                (&p, win)
            } else {
                let lr = used.inflate(halo).intersect(&win);
                let (lw, lh) = (lr.width() as usize, lr.height() as usize);
                // A fresh allocation: its pages are first touched by the parallel copy below.
                buf = vec![0.0; lw * lh * n];
                let skip = (lr.x0 - win.x0) as usize * n;
                par_rows(&mut buf, lw, n, |row, dst| {
                    dst.copy_from_slice(&p[((lr.y0 - win.y0) as usize + row) * ww * n + skip..][..lw * n]);
                });
                if !gauss_blur_n_par(&mut buf, lw, lh, n, lv[k], ctl) {
                    return Some(None);
                }
                (&buf, lr)
            };
            let lw = lr.width() as usize;
            let (ux0, uw) = ((used.x0 - band.x0) as usize, used.width() as usize);
            let rows = (used.y0 - band.y0) as usize..(used.y1 - band.y0) as usize;
            let used_acc = &mut acc[rows.start * ow * n..rows.end * ow * n];
            par_rows(used_acc, ow, n, |row, dst| {
                let row = row + rows.start;
                let s = &sig[row * ow + ux0..][..uw];
                let y = band.y0 + row as i32;
                let src = &level[((y - lr.y0) as usize * lw + (used.x0 - lr.x0) as usize) * n..][..uw * n];
                for ((dst, px), &s) in dst[ux0 * n..][..uw * n].chunks_exact_mut(n).zip(src.chunks_exact(n)).zip(s) {
                    let wk = hat_weight(&lv, k, s, Blend::Snapped);
                    if wk > 0.0 {
                        for (d, v) in dst.iter_mut().zip(px) {
                            *d += v * wk;
                        }
                    }
                }
            });
            ctl.progress(0.98 * (bi as f32 + (li + 1) as f32 / needed.len() as f32) / bands.len() as f32);
        }
        par_rows(&mut acc, ow, n, |_, dst| dst.chunks_exact_mut(n).for_each(|px| unpremul_px(px, ctx.alpha)));
        drop((p, buf, sig));
        if ctl.cancelled() {
            return Some(None);
        }
        if let Some(sel) = selection {
            // Row groups of about a tile, mixed in parallel against the original pixels.
            let rows = (crate::TILE as usize).min(oh).max(1);
            let groups: Vec<(Rect, &mut [f32])> = acc
                .chunks_mut(rows * ow * n)
                .enumerate()
                .map(|(g, data)| {
                    let y0 = band.y0 + (g * rows) as i32;
                    (Rect::new(band.x0, y0, band.x1, (y0 + rows as i32).min(band.y1)), data)
                })
                .collect();
            for_each_group(groups, |(t, data)| crate::mix_selection(data, t, sel, &read(t), ctx.alpha));
        }
        out.write_region_par(band, &acc);
    }
    out.prune();
    ctl.progress(1.0);
    Some(Some(out))
}

/// `win` of `surface`, premultiplied, read in parallel row strips. With an `extent` (which `win`
/// must meet), samples beyond it repeat its nearest pixel, as [`Image::read_clamped`] does.
fn read_window(surface: &Surface, win: Rect, extent: Option<Rect>, n: usize, alpha: bool) -> Vec<f32> {
    let ww = win.width() as usize;
    let inner = extent.map_or(win, |e| win.intersect(&e));
    let (left, iw) = ((inner.x0 - win.x0) as usize, inner.width() as usize);
    let rows = (COPY_SAMPLES / (ww * n).max(1)).max(1);
    let mut p = vec![0.0f32; ww * win.height() as usize * n];
    par_rows(&mut p, ww * rows, n, |task, chunk| {
        let y0 = win.y0 + (task * rows) as i32;
        let y1 = y0 + (chunk.len() / (ww * n)) as i32;
        let clamp = |y: i32| y.clamp(inner.y0, inner.y1 - 1);
        let (sy0, sy1) = (clamp(y0), clamp(y1 - 1) + 1);
        let mut src = Vec::new();
        surface.read_region_into(Rect::new(inner.x0, sy0, inner.x1, sy1), &mut src);
        for (y, row) in (y0..y1).zip(chunk.chunks_exact_mut(ww * n)) {
            let line = &src[(clamp(y) - sy0) as usize * iw * n..][..iw * n];
            let (head, rest) = row.split_at_mut(left * n);
            let (body, tail) = rest.split_at_mut(iw * n);
            body.copy_from_slice(line);
            for px in head.chunks_exact_mut(n) {
                px.copy_from_slice(&line[..n]);
            }
            for px in tail.chunks_exact_mut(n) {
                px.copy_from_slice(&line[(iw - 1) * n..]);
            }
        }
        premultiply(chunk, n, alpha);
    });
    p
}

fn for_each_group<T: Send>(groups: Vec<T>, f: impl Fn(T) + Sync + Send) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        groups.into_par_iter().for_each(f);
    }
    #[cfg(target_arch = "wasm32")]
    groups.into_iter().for_each(f);
}
