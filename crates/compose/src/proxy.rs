//! Downsampled proxy documents: every pixel surface scaled down by an integer factor `k`, so a
//! composite of the proxy approximates the document's composite at 1/k resolution for ~1/k² of
//! the work. Used for interactive previews and for thumbnails of large documents (navigator,
//! channel thumbnails, histograms, file previews), where a full-resolution composite of a 200 MP
//! document would cost seconds and gigabytes.

use photocraft_doc::{BlendMode, Document, Effect, Layer, LayerContent, Size, SmartObject};
use photocraft_geom::{Affine, Rect, TILE_SIZE, TileCoord};
use photocraft_raster::{Surface, Tile};
use std::ops::Range;
use std::sync::Arc;

/// Render just the document pixels under the centres of `area`'s work pixels. Where every
/// layer works pixel by pixel, sampling its inputs first gives the same result as sampling
/// the full composite. Keep the original document coordinates for layout-dependent stacks
/// by returning `None` there, or when the sampled layers would exceed the scratch budget.
pub fn render_centres(doc: &Document, area: Rect, scale: f64) -> Option<crate::Buffer> {
    if !(scale > 0.0 && scale <= 0.5) || area.is_empty() || area.size().area() > crate::BAND_PIXELS {
        return None;
    }
    // A frame can draw a stroke in document coordinates even with its vector mask off.
    // Keep advanced blending (in particular knockouts) on the original layer geometry too.
    if crate::visible_layers(&doc.layers).iter().any(|l| l.frame.is_some() || !l.advanced.is_default()) {
        return None;
    }
    let source = |v: i32| ((f64::from(v) + 0.5) / scale).floor() as i32;
    let xs: Vec<_> = (area.x0..area.x1).map(source).collect();
    let ys: Vec<_> = (area.y0..area.y1).map(source).collect();
    // Charge the whole output tiles that hold a stored sample before starting any work, at most one RGBA band.
    // Tiles whose samples all miss the stored tiles are not built: they read as the surface default.
    crate::uniform::UniformAreas::new(doc)?.surfaces.iter().filter(|s| s.tile_count() != 0).try_fold(crate::BAND_PIXELS * 16, |left, s| {
        let hit = hit_tiles(s, area, &xs, &ys).len() as u64;
        left.checked_sub(photocraft_raster::stored_tiles_bytes(hit, &s.format()))
    })?;
    let sample = |s: &mut Surface| {
        if s.tile_count() != 0 {
            *s = sample_grid(s, area, &xs, &ys);
        }
    };
    fn visit(layers: &mut [Layer], sample: &impl Fn(&mut Surface)) {
        for l in layers.iter_mut().filter(|l| l.visible) {
            if let Some(m) = l.mask.as_mut().filter(|m| m.enabled) {
                sample(&mut m.surface);
            }
            match &mut l.content {
                LayerContent::Raster(s) => sample(s),
                LayerContent::Group(g) => visit(&mut g.children, sample),
                _ => {}
            }
        }
    }
    let mut proxy = doc.clone();
    visit(&mut proxy.layers, &sample);
    Some(crate::render(&proxy, area))
}

/// The columns and rows of `xs` and `ys` that the work pixels of output tile `tc` sample, and the pixels' rectangle.
fn tile_samples<'a>(tc: TileCoord, area: Rect, xs: &'a [i32], ys: &'a [i32]) -> (Rect, &'a [i32], &'a [i32]) {
    let r = tc.rect().intersect(&area);
    let cols = &xs[(r.x0 - area.x0) as usize..(r.x1 - area.x0) as usize];
    let rows = &ys[(r.y0 - area.y0) as usize..(r.y1 - area.y0) as usize];
    (r, cols, rows)
}

fn same_tile(a: &i32, b: &i32) -> bool {
    a.div_euclid(TILE_SIZE) == b.div_euclid(TILE_SIZE)
}

/// The output tiles of `area` where at least one sample lies in a stored tile of `s`.
fn hit_tiles(s: &Surface, area: Rect, xs: &[i32], ys: &[i32]) -> Vec<TileCoord> {
    area.tiles()
        .filter(|&tc| {
            let (_, cols, rows) = tile_samples(tc, area, xs, ys);
            rows.chunk_by(same_tile).any(|yy| cols.chunk_by(same_tile).any(|xx| s.tile(TileCoord::containing(xx[0], yy[0])).is_some()))
        })
        .collect()
}

/// Copy the selected samples as stored, taking each source tile once per output tile. Only output
/// tiles with a sample in a stored tile are built; the rest, like missing tiles, keep the surface
/// default, including the white outside a layer mask.
fn sample_grid(s: &Surface, area: Rect, xs: &[i32], ys: &[i32]) -> Surface {
    let mut out = Surface::with_default(s.format(), &s.default_pixel());
    let bpp = s.format().bytes_per_pixel();
    let at = |x: i32, y: i32| (y.rem_euclid(TILE_SIZE) * TILE_SIZE + x.rem_euclid(TILE_SIZE)) as usize * bpp;
    let tiles = super::par::map(&hit_tiles(s, area, xs, ys), |&tc| {
        let (r, cols, rows) = tile_samples(tc, area, xs, ys);
        let tile = out.filled_tile(|dst| {
            let mut y = r.y0;
            for yy in rows.chunk_by(same_tile) {
                let mut x = r.x0;
                for xx in cols.chunk_by(same_tile) {
                    if let Some(tile) = s.tile(TileCoord::containing(xx[0], yy[0])) {
                        let bytes = tile.bytes();
                        for (dy, &sy) in (y..).zip(yy) {
                            let mut to = at(x, dy);
                            for &sx in xx {
                                let from = at(sx, sy);
                                dst[to..to + bpp].copy_from_slice(&bytes[from..from + bpp]);
                                to += bpp;
                            }
                        }
                    }
                    x += xx.len() as i32;
                }
                y += yy.len() as i32;
            }
        });
        (tc, tile)
    });
    out.put_tiles(tiles);
    out
}

/// Nearest-neighbour downsample of a surface by integer factor `k` (document coordinates / k).
pub fn downsample(s: &Surface, k: u32) -> Surface {
    let mut out = Surface::with_default(s.format(), &s.default_pixel());
    let b = s.content_bounds();
    if b.is_empty() || k <= 1 {
        return if k <= 1 { s.clone() } else { out };
    }
    // Surfaces span at most ±2^30 px; larger factors reduce everything to one pixel anyway.
    let k = k.min(1 << 20) as i32;
    let bpp = s.format().bytes_per_pixel();
    let up = |v: i32| v.div_euclid(k) + i32::from(v.rem_euclid(k) != 0);
    let area = Rect::new(b.x0.div_euclid(k), b.y0.div_euclid(k), up(b.x1), up(b.y1));
    let (kk, side) = (i64::from(k), i64::from(TILE_SIZE));
    // The source pixel that result pixel `v` samples, kept on the surface: the first pixel of a surface at the
    // i32 limit would sample below it.
    let source = |v: i32| (i64::from(v) * kk).max(i64::from(i32::MIN));
    // The source tile that result pixel `from` samples, and where the pixels sampling it end.
    let run = |from: i32, end: i32| {
        let at = source(from);
        let tile = at.div_euclid(side);
        let next = (tile + 1) * side;
        // A pixel kept on the surface is a run of its own: the ones after it sample every `k`-th from their own place.
        let stop = if at == i64::from(from) * kk { next.div_euclid(kk) + i64::from(next.rem_euclid(kk) != 0) } else { i64::from(from) + 1 };
        (tile as i32, stop.min(i64::from(end)) as i32)
    };
    // One job per result tile and row of source tiles, holding each source tile while it picks
    // from it: a tile on the scratch disk is read back once, not once per row, and a result of a
    // tile or two (a thumbnail) still reads its rows of source tiles in parallel.
    let row_bytes = TILE_SIZE as usize * bpp;
    let fill_band = |(rows, xs, ys, ty): (&mut [u8], Range<i32>, Range<i32>, i32)| {
        let at = |x: i64, y: i64| y as usize * row_bytes + x.rem_euclid(side) as usize * bpp;
        let mut x = xs.start;
        while x < xs.end {
            let (tx, x_end) = run(x, xs.end);
            if let Some(src) = s.tile(TileCoord { tx, ty }) {
                let src = src.bytes();
                for y in ys.clone() {
                    let to = at(i64::from(x), i64::from(y - ys.start));
                    let from = at(source(x), source(y).rem_euclid(side));
                    pick(&mut rows[to..to + (x_end - x) as usize * bpp], &src[from..], bpp, k as usize);
                }
            }
            x = x_end;
        }
    };
    let fill = |dst: &mut [u8], a: Rect| {
        let mut rest = &mut dst[i64::from(a.y0).rem_euclid(side) as usize * row_bytes..];
        let mut bands = Vec::new();
        let mut y = a.y0;
        while y < a.y1 {
            let (ty, y_end) = run(y, a.y1);
            let (rows, below) = rest.split_at_mut((y_end - y) as usize * row_bytes);
            bands.push((rows, a.x0..a.x1, y..y_end, ty));
            (rest, y) = (below, y_end);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if super::par::multithreaded() {
            use rayon::prelude::*;
            bands.into_par_iter().for_each(fill_band);
            return;
        }
        bands.into_iter().for_each(fill_band);
    };
    let tile = |c: TileCoord| (c, out.filled_tile(|dst| fill(dst, c.rect().intersect(&area))));
    // Only result tiles that some stored source tile feeds are built: the gap between distant tiles stays the
    // default pixel (which is what the source holds there) instead of being visited tile by tile.
    let mut todo = std::collections::BTreeSet::new();
    for (c, _) in s.tiles() {
        let r = c.rect();
        let lower = |v: i32| if v == i32::MIN { v.div_euclid(k) } else { up(v) };
        todo.extend(Rect::new(lower(r.x0), lower(r.y0), up(r.x1), up(r.y1)).intersect(&area).tiles());
    }
    let tiles: Vec<(TileCoord, Arc<Tile>)> = super::par::map(&todo.into_iter().collect::<Vec<_>>(), |c| tile(*c));
    out.put_tiles(tiles);
    out
}

/// `s` reduced by `k` as [`downsample`], each pixel the average of the `k` × `k` it stands for, colour weighted by
/// alpha: fine texture keeps its look instead of turning to noise. `size` is the document's: a last column or row that
/// is only partly in the document averages that part, so an opaque layer stays opaque up to the edge.
pub fn downsample_average(s: &Surface, k: u32, size: Size) -> Surface {
    if k <= 1 {
        return s.clone();
    }
    let k = k.min(1 << 10) as i32;
    let small = reduced_bounds(s, k);
    let average = |r: Rect| average_cells(s, k, size, r);
    let tiles: Vec<Rect> = small.tiles().map(|c| c.rect().intersect(&small)).collect();
    let tiles: Vec<_> = super::par::map(&tiles, |r| average(*r)).into_iter().flatten().collect();
    let mut out = Surface::with_default(s.format(), &s.default_pixel());
    out.write_regions_par(&tiles.iter().map(|(r, px)| (*r, px.as_slice())).collect::<Vec<_>>());
    out
}

/// The cells `s` reduced by `k` covers.
fn reduced_bounds(s: &Surface, k: i32) -> Rect {
    let b = s.tile_bounds();
    let up = |v: i32| v.div_euclid(k) + i32::from(v.rem_euclid(k) != 0);
    Rect::new(b.x0.div_euclid(k), b.y0.div_euclid(k), up(b.x1), up(b.y1))
}

/// The averaged cells `r` of `s` reduced by `k` ([`downsample_average`]) and their samples; `None` where `s` has no
/// tile in them.
fn average_cells(s: &Surface, k: i32, size: Size, r: Rect) -> Option<(Rect, Vec<f32>)> {
    let (n, alpha) = (s.channels(), s.format().alpha);
    // How many of the pixels of column (or row) `at` lie before the document's `end`; all, off the document.
    let within = |at: i32, end: u32| match i64::from(end) - i64::from(at) * i64::from(k) {
        left if (1..i64::from(k)).contains(&left) => left as usize,
        _ => k as usize,
    };
    let from = Rect::new(r.x0.saturating_mul(k), r.y0.saturating_mul(k), r.x1.saturating_mul(k), r.y1.saturating_mul(k));
    if !s.has_tiles_in(from) {
        return None;
    }
    let w = r.width() as usize * n;
    let mut out = vec![0.0f32; w * r.height() as usize];
    let mut row = vec![0.0f32; from.width() as usize * n];
    let cols: Vec<usize> = (r.x0..r.x1).map(|x| within(x, size.width)).collect();
    for (line, at) in out.chunks_exact_mut(w).zip(r.y0..r.y1) {
        let rows = within(at, size.height);
        for y in (at.saturating_mul(k)..).take(rows) {
            row.fill(0.0);
            s.read_samples_into(Rect::new(from.x0, y, from.x1, y.saturating_add(1)), &mut row);
            for ((sum, cell), &cols) in line.chunks_exact_mut(n).zip(row.chunks_exact(n * k as usize)).zip(&cols) {
                for px in cell.chunks_exact(n).take(cols) {
                    let a = if alpha { px[n - 1] } else { 1.0 };
                    let (color, last) = sum.split_at_mut(n - usize::from(alpha));
                    color.iter_mut().zip(px).for_each(|(sum, v)| *sum += v * a);
                    last.iter_mut().for_each(|sum| *sum += a);
                }
            }
        }
        for (px, &cols) in line.chunks_exact_mut(n).zip(&cols) {
            let count = (cols * rows) as f32;
            let (color, last) = px.split_at_mut(n - usize::from(alpha));
            let weight = last.first().copied().unwrap_or(count);
            color.iter_mut().for_each(|v| *v = if weight > 0.0 { *v / weight } else { 0.0 });
            last.iter_mut().for_each(|v| *v /= count);
        }
    }
    Some((r, out))
}

/// `small`, the reduction of a surface by [`downsample_average`] at `k`, moved by (`dx`, `dy`) cells to stand for `s`,
/// that surface moved by about as many pixels as that. The document's last column and row, when `k` does not divide its
/// size, average only the part inside it: the cells there and those the old ones moved to are averaged again from
/// `s`, so the edge stays as opaque as in a fresh reduction.
pub fn translate_average(small: &Surface, s: &Surface, k: u32, size: Size, dx: i32, dy: i32) -> Surface {
    let mut out = small.translated(dx, dy, small.tile_bounds());
    let k = k.min(1 << 10) as i32;
    if k <= 1 {
        return out;
    }
    let area = reduced_bounds(s, k);
    // The partly covered cell of a side, and the one the moved copy holds the old partial cell in.
    let edge = |len: u32, by: i32| {
        let partly = by != 0 && !len.is_multiple_of(k as u32);
        partly.then(|| (len / k as u32) as i32).map(|e| [e, e.saturating_add(by)])
    };
    let mut strips = Vec::new();
    for x in edge(size.width, dx).into_iter().flatten() {
        strips.push(Rect::new(x, area.y0, x.saturating_add(1), area.y1));
    }
    for y in edge(size.height, dy).into_iter().flatten() {
        strips.push(Rect::new(area.x0, y, area.x1, y.saturating_add(1)));
    }
    for r in strips.into_iter().map(|r| r.intersect(&area)).filter(|r| !r.is_empty()) {
        match average_cells(s, k, size, r) {
            Some((r, px)) => out.write_regions_par(&[(r, px.as_slice())]),
            None => out.fill_rect(r, &s.default_pixel()),
        }
    }
    out
}

/// Fills `dst` with every `k`-th pixel of `src`. The common pixel sizes copy without a call per pixel.
fn pick(dst: &mut [u8], src: &[u8], bpp: usize, k: usize) {
    fn sized<const N: usize>(dst: &mut [u8], src: &[u8], k: usize) {
        for (d, s) in dst.as_chunks_mut::<N>().0.iter_mut().zip(src.as_chunks::<N>().0.iter().step_by(k)) {
            *d = *s;
        }
    }
    match bpp {
        1 => sized::<1>(dst, src, k),
        4 => sized::<4>(dst, src, k),
        8 => sized::<8>(dst, src, k),
        _ => dst.chunks_exact_mut(bpp).zip(src.chunks_exact(bpp).step_by(k)).for_each(|(d, s)| d.copy_from_slice(s)),
    }
}

fn shrink_layer(l: &mut Layer, k: u32, shrink: &mut dyn FnMut(&Surface, u32) -> Surface) {
    if let Some(f) = &mut l.frame {
        f.transform = Affine::scale(1.0 / f64::from(k)).mul(&f.transform);
        if let Some(s) = &mut f.stroke {
            s.width /= k as f32;
        }
        if let Some(mask) = &mut l.vector_mask {
            mask.path = f.outline();
        }
    }
    if let Some(m) = &mut l.mask {
        m.surface = shrink(&m.surface, k);
    }
    if let Some(fc) = &mut l.fill_cache {
        fc.surface = shrink(&fc.surface, k);
    }
    match &mut l.content {
        LayerContent::Raster(s) => *s = shrink(s, k),
        LayerContent::Group(g) => {
            if let Some(ab) = &mut g.artboard {
                let divisor = i64::from(k);
                // Pixel x samples source x*k: both half-open edges round up, including negatives.
                let edge = |v: i32| {
                    let v = i64::from(v);
                    (v.div_euclid(divisor) + i64::from(v.rem_euclid(divisor) != 0)) as i32
                };
                ab.rect = Rect::new(edge(ab.rect.x0), edge(ab.rect.y0), edge(ab.rect.x1), edge(ab.rect.y1));
            }
            for c in &mut g.children {
                shrink_layer(c, k, shrink);
            }
        }
        LayerContent::Text(t) => t.cache = t.cache.as_ref().map(|s| shrink(s, k)),
        LayerContent::Shape(sh) => sh.cache = sh.cache.as_ref().map(|s| shrink(s, k)),
        LayerContent::Smart(so) => shrink_smart(so, k, shrink),
        LayerContent::Adjustment(_) | LayerContent::Fill(_) | LayerContent::Filter(_) => {}
    }
}

/// Scales a smart object with its proxy: the cache and filter mask like any surface, and the
/// placement too. A preview that adds a smart filter re-renders the source through the placement;
/// left in full-size document coordinates, that render came out `k` times too large on the proxy
/// canvas, so the Curves preview on a smart object zoomed in (#5766).
fn shrink_smart(so: &mut SmartObject, k: u32, shrink: &mut dyn FnMut(&Surface, u32) -> Surface) {
    so.cache = so.cache.as_ref().map(|s| shrink(s, k));
    if let Some(m) = &mut so.filter_mask {
        m.surface = shrink(&m.surface, k);
    }
    let s = 1.0 / f64::from(k);
    so.transform = Affine::scale(s).mul(&so.transform);
    // Row-major source → document map: scaling the document side scales its first two rows.
    if let Some(h) = &mut so.perspective {
        for v in h.iter_mut().take(6) {
            *v *= s;
        }
    }
}

/// A copy of `doc` scaled down by `k` (same layer ids, so adjustments can be swapped in). The
/// selection scales with it, so a filter previewed on the proxy stays inside the (feathered)
/// selection exactly as the full-size result does.
pub fn proxy_document(doc: &Document, k: u32) -> Document {
    proxy_document_with(doc, k, &mut downsample)
}

/// [`proxy_document`] with every surface reduced by `shrink`.
pub fn proxy_document_with(doc: &Document, k: u32, shrink: &mut dyn FnMut(&Surface, u32) -> Surface) -> Document {
    let mut p = doc.clone();
    if k <= 1 {
        return p;
    }
    p.size = Size::new(doc.size.width.div_ceil(k), doc.size.height.div_ceil(k));
    for l in &mut p.layers {
        shrink_layer(l, k, shrink);
    }
    // Spot channels are printed under Multichannel composites.
    for c in &mut p.channels {
        c.surface = shrink(&c.surface, k);
    }
    p.selection = p.selection.as_ref().map(|s| shrink(s, k));
    if let Some(mask) = &mut p.quick_mask {
        mask.surface = shrink(&mask.surface, k);
    }
    p
}

// Grain samples document coordinates and resolves its noise scale against the original canvas.
fn needs_grain_grid(layer: &Layer, editing: Option<photocraft_doc::LayerId>) -> bool {
    matches!(&layer.content, LayerContent::Adjustment(photocraft_doc::Adjustment::Grain { amount, .. })
        if editing == Some(layer.id) || (amount.is_finite() && *amount > 0.0))
}

/// Whether `doc` shows a Grain layer that adds grain: a reduced copy would draw it coarser and stronger.
pub fn has_active_grain(doc: &Document) -> bool {
    crate::visible_layers(&doc.layers).iter().any(|l| needs_grain_grid(l, None))
}

/// A live edit can turn on Grain even if its committed amount is still zero.
pub fn grain_needs_full_preview(doc: &Document, editing: photocraft_doc::LayerId) -> bool {
    crate::visible_layers(&doc.layers).iter().any(|l| needs_grain_grid(l, Some(editing)))
}

/// Whether a proxy composite is a faithful reduction of `doc`: layer effects (whose sizes are in
/// document pixels), filter layers (whose filters' sizes are too) and nonempty vector masks (paths
/// in document coordinates) would not scale with it. Empty vector masks have constant coverage,
/// including inversion and density. Nonempty paths can still anchor fill layouts even when their
/// mask density is zero. Neither would a spatial adjustment layer's reach (Clarity and Dehaze, in
/// document pixels).
pub fn proxy_faithful(doc: &Document) -> bool {
    // Hidden layers (and what they hold) are not composited, so they don't count.
    crate::visible_layers(&doc.layers).iter().all(|l| {
        !needs_grain_grid(l, None)
            && !crate::effects::has_effects(l)
            && !crate::filter_layer::is_filter(l)
            && l.vector_mask.as_ref().is_none_or(|v| !v.enabled || v.path.is_empty())
            && !matches!(&l.content, LayerContent::Adjustment(a) if crate::adjust::spatial_reach(a) > 0)
    })
}

/// The blend modes an effect draws with.
fn effect_blends(e: &Effect) -> [BlendMode; 2] {
    let one = match e {
        Effect::DropShadow(s) | Effect::InnerShadow(s) => &s.common,
        Effect::OuterGlow(g) | Effect::InnerGlow(g) => &g.common,
        Effect::Stroke(s) => &s.common,
        Effect::ColorOverlay { common, .. } | Effect::GradientOverlay { common, .. } | Effect::PatternOverlay { common, .. } => common,
        Effect::Satin(s) => &s.common,
        Effect::BevelEmboss(b) => return [b.highlight.blend, b.shadow.blend],
    };
    [one.blend; 2]
}

/// Whether `doc` reduced by averaging ([`downsample_average`]), with its layer effects and vector masks scaled along,
/// looks like its composite reduced: not where a layer works on single pixels (Threshold, Posterize, Hard Mix,
/// Dissolve, Grain, an index into a palette) or reaches a distance that stays in document pixels (filter layers, Clarity
/// and Dehaze).
pub fn average_faithful(doc: &Document) -> bool {
    use photocraft_doc::{Adjustment, ColorMode};
    let by_pixel = |blend: BlendMode| matches!(blend, BlendMode::HardMix | BlendMode::Dissolve);
    doc.mode != ColorMode::Indexed
        && crate::visible_layers(&doc.layers).iter().all(|l| {
            !by_pixel(l.blend)
                && !(l.effects.enabled && l.effects.items.iter().filter(|e| e.enabled()).flat_map(effect_blends).any(by_pixel))
                && !needs_grain_grid(l, None)
                && !crate::filter_layer::is_filter(l)
                && !matches!(&l.content, LayerContent::Adjustment(a)
                    if crate::adjust::spatial_reach(a) > 0 || matches!(a, Adjustment::Threshold { .. } | Adjustment::Posterize { .. }))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downsampling_distant_tiles_builds_only_their_own_output_tiles() {
        // The rows between these pixels would be 2^30 wide and 2^29 tall at k = 2.
        let fmt = photocraft_color::PixelFormat::RGBA8;
        let mut s = Surface::new(fmt);
        s.write_pixel(-1_000_000_000, -1_000_000_000, &[1.0, 0.0, 0.0, 1.0]);
        s.write_pixel(1_000_000_000, 1_000_000_000, &[0.0, 1.0, 0.0, 1.0]);
        let small = downsample(&s, 2);
        assert_eq!(small.pixel(-500_000_000, -500_000_000), vec![1.0, 0.0, 0.0, 1.0]);
        assert_eq!(small.pixel(500_000_000, 500_000_000), vec![0.0, 1.0, 0.0, 1.0]);
        assert!(small.tile_count() <= 2);
        // A factor beyond the row-read limit samples pixel by pixel.
        s.write_pixel(0, 0, &[1.0, 0.0, 0.0, 1.0]);
        let huge = downsample(&s, 1 << 20);
        assert_eq!(huge.pixel(0, 0), s.pixel(0, 0));
    }

    #[test]
    fn downsampling_keeps_the_saturated_lower_edge() {
        let mut s = Surface::new(photocraft_color::PixelFormat::RGBA8);
        s.write_pixel(i32::MIN, i32::MIN, &[0.0, 1.0, 0.0, 1.0]);
        let k = i32::MIN.div_euclid(3);
        assert_eq!(downsample(&s, 3).pixel(k, k), vec![0.0, 1.0, 0.0, 1.0]);
    }
    use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
    use photocraft_doc::vector::{Knot, Path, Subpath, VectorMask};
    use photocraft_doc::{Fill, FxCommon, GradientStyle, LayerMask};

    #[test]
    fn centre_samples_match_the_composite_across_tiles_and_mask_edges() {
        let mut doc = two_colors(Size::new(860, 96), SampleType::U16);
        let top = &mut doc.layers[1];
        top.blend = BlendMode::Multiply;
        top.surface_mut().unwrap().fill_rect(Rect::new(-12, 4, 761, 66), &[0.8, 0.7, 0.5, 0.4]);
        let mut mask = Surface::with_default(PixelFormat::GRAY8, &[1.0]);
        mask.fill_rect(Rect::new(-5, -4, 270, 60), &[0.3]);
        top.mask = Some(LayerMask { surface: mask, enabled: true, density: 0.8, linked: true, feather: 0.0 });
        let top = doc.layers.pop().unwrap();
        doc.layers.push(Layer::group("group", vec![top]));
        let area = Rect::new(-9, -2, 290, 31);
        let scale = 0.37;
        let small = render_centres(&doc, area, scale).expect("pointwise blend");
        let full = crate::render(&doc, Rect::new(-30, -10, 800, 90));
        let centre = |p: i32| ((f64::from(p) + 0.5) / scale).floor() as i32;
        for y in area.y0..area.y1 {
            for x in area.x0..area.x1 {
                assert_eq!(small.get(x, y), full.get(centre(x), centre(y)), "{x}, {y}");
            }
        }
        // Tiles whose samples miss every stored tile are not charged or built, however wide the area.
        let wide = Rect::new(0, 0, 100_000, 1);
        let sparse = render_centres(&doc, wide, scale).expect("a few stored tiles under the samples");
        assert_eq!(sparse.get(5, 0), full.get(centre(5), centre(0)));
        doc.layers[0].blend = BlendMode::Dissolve;
        assert!(render_centres(&doc, area, scale).is_none(), "Dissolve needs the original coordinates");
        doc.layers[0].blend = BlendMode::Normal;
        doc.layers[1].advanced.knockout = photocraft_doc::Knockout::Deep;
        assert!(render_centres(&doc, area, scale).is_none(), "a knockout needs the original geometry");
        doc.layers[1].advanced.knockout = photocraft_doc::Knockout::None;
        // The same tile stored under every sample is charged for each output tile: over the budget.
        let LayerContent::Group(g) = &mut doc.layers[1].content else { panic!("a group") };
        let surface = g.children[0].surface_mut().unwrap();
        let tile = surface.tile(TileCoord { tx: 0, ty: 0 }).expect("the filled tile").clone();
        surface.put_tiles((0..1100).map(|tx| (TileCoord { tx, ty: 0 }, tile.clone())));
        assert!(render_centres(&doc, wide, scale).is_none(), "whole tiles with samples exceed the budget");
    }

    fn two_colors(size: Size, depth: SampleType) -> Document {
        let mut doc = Document::new("mask", size, ColorMode::Rgb, depth);
        let format = doc.pixel_format();
        for (name, color) in [("blue", [0.0, 0.0, 1.0, 1.0]), ("red", [1.0, 0.0, 0.0, 1.0])] {
            doc.layers.push(Layer::new(name, LayerContent::Raster(Surface::with_default(format, &color))));
        }
        doc
    }

    fn assert_same_pixels(actual: &crate::Buffer, expected: &crate::Buffer) {
        assert_same_pixels_within(actual, expected, 1e-6);
    }

    fn assert_same_pixels_within(actual: &crate::Buffer, expected: &crate::Buffer, tolerance: f32) {
        assert_eq!(actual.rect, expected.rect);
        assert_eq!(actual.px.len(), expected.px.len());
        for (a, b) in actual.px.iter().zip(&expected.px) {
            assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() <= tolerance), "{a:?} != {b:?}");
        }
    }

    fn u16_coverage(value: f32) -> f32 {
        // Feathered masks use the existing U16 combined-mask surface, including its default.
        (value.clamp(0.0, 1.0) * 65535.0 + 0.5).floor() / 65535.0
    }

    fn opacity_reference(doc: &Document, coverage: f32) -> Document {
        let mut reference = doc.clone();
        reference.layers[1].vector_mask = None;
        reference.layers[1].opacity *= coverage;
        reference
    }

    #[test]
    fn downsample_picks_every_kth_pixel() {
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(Rect::new(0, 0, 8, 8), &[1.0, 0.0, 0.0, 1.0]);
        s.write_pixel(4, 4, &[0.0, 0.0, 1.0, 1.0]);
        let d = downsample(&s, 4);
        assert_eq!(d.pixel(0, 0), vec![1.0, 0.0, 0.0, 1.0]);
        assert_eq!(d.pixel(1, 1), vec![0.0, 0.0, 1.0, 1.0]);
        assert_eq!(d.pixel(2, 2)[3], 0.0);
    }

    /// The copy is picked tile by tile: every pixel is still the one at `k` times its position, over
    /// tile borders, holes and pixel sizes, for factors that do and don't divide a tile.
    #[test]
    fn downsample_samples_the_same_pixels_across_tiles() {
        let formats = [
            PixelFormat::RGBA8,
            PixelFormat::GRAY8,
            PixelFormat::new(ColorMode::Cmyk, SampleType::U8, true),
            PixelFormat::new(ColorMode::Rgb, SampleType::U16, true),
            PixelFormat::new(ColorMode::Rgb, SampleType::F32, true),
        ];
        for format in formats {
            let bpp = format.bytes_per_pixel();
            let mut s = Surface::with_default(format, &vec![1.0; format.channels()]);
            // The tile between the two rectangles is missing and reads as the default.
            for r in [Rect::new(-301, -40, 200, 530), Rect::new(520, 3, 777, 300)] {
                let bytes: Vec<u8> = (0..r.width() as usize * r.height() as usize * bpp).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8 & 0x3f).collect();
                s.write_interleaved(r, &bytes);
            }
            let one = |s: &Surface, x: i32, y: i32| s.to_interleaved(Rect::new(x, y, x + 1, y + 1));
            for k in [2, 3, 4, 7, 300] {
                let d = downsample(&s, k as u32);
                for y in -40 / k - 2..530 / k + 2 {
                    for x in -301 / k - 2..777 / k + 2 {
                        assert_eq!(one(&d, x, y), one(&s, x * k, y * k), "{format:?} 1/{k} at {x}, {y}");
                    }
                }
            }
        }
    }

    #[test]
    fn downsample_handles_negative_coordinates() {
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(Rect::new(-8, -8, 0, 0), &[0.0, 1.0, 0.0, 1.0]);
        let d = downsample(&s, 4);
        assert_eq!(d.pixel(-1, -1), vec![0.0, 1.0, 0.0, 1.0]);
        assert_eq!(d.pixel(0, 0)[3], 0.0);
    }

    #[test]
    fn averaged_pixels_mix_colour_by_alpha_at_every_depth_and_side_of_the_origin() {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, depth, true));
            // Red over half of each 4 x 4 cell, a quarter as much blue, the rest clear.
            for x in [-4, 256] {
                s.fill_rect(Rect::new(x, 0, x + 2, 4), &[1.0, 0.0, 0.0, 1.0]);
                s.fill_rect(Rect::new(x + 2, 0, x + 3, 2), &[0.0, 0.0, 1.0, 1.0]);
            }
            let d = downsample_average(&s, 4, Size::new(512, 512));
            for x in [-1, 64] {
                let px = d.pixel(x, 0);
                let near = px.iter().zip([0.8, 0.0, 0.2, 0.625]).all(|(a, b)| (a - b).abs() < 0.003);
                assert!(near, "{depth:?} at {x}: {px:?}");
            }
            assert_eq!(d.pixel(0, 0)[3], 0.0, "{depth:?}");
        }
        let mask = LayerMask::reveal_all().surface;
        assert_eq!(downsample_average(&mask, 4, Size::new(512, 512)).pixel(3, 3), vec![1.0], "a missing tile stays the default");
    }

    #[test]
    fn averaging_keeps_a_document_s_edge_opaque_when_k_does_not_divide_its_size() {
        for (format, px) in [(PixelFormat::RGBA8, &[1.0, 0.0, 0.0, 1.0][..]), (PixelFormat::GRAY8, &[1.0])] {
            let mut s = Surface::new(format);
            s.fill_rect(Rect::new(0, 0, 10, 7), px);
            let d = downsample_average(&s, 4, Size::new(10, 7));
            for (x, y) in [(1, 0), (2, 0), (1, 1), (2, 1)] {
                assert_eq!(d.pixel(x, y), px, "at {x}, {y}");
            }
            assert_ne!(downsample_average(&s, 4, Size::new(12, 8)).pixel(2, 1), px, "inside the document the layer's own edge is soft");
        }
    }

    #[test]
    fn a_moved_copy_has_the_edge_coverage_of_a_fresh_reduction() {
        let size = Size::new(10, 7);
        let red = [1.0, 0.0, 0.0, 1.0];
        let layer = |r: Rect| {
            let mut s = Surface::new(PixelFormat::RGBA8);
            s.fill_rect(r, &red);
            s
        };
        let small = downsample_average(&layer(Rect::new(0, 0, 10, 7)), 4, size);
        // One cell right: the cells the old edge moved to, and the new edge, are as a fresh reduction has them.
        let moved = layer(Rect::new(4, 0, 14, 7));
        let right = translate_average(&small, &moved, 4, size, 1, 0);
        let fresh = downsample_average(&moved, 4, size);
        let naive = small.translated(1, 0, small.tile_bounds());
        for (x, y) in [(0, 0), (1, 0), (2, 0), (3, 0), (1, 1), (3, 1)] {
            assert_eq!(right.pixel(x, y), fresh.pixel(x, y), "at {x}, {y}");
        }
        assert_ne!(naive.pixel(3, 0), fresh.pixel(3, 0), "the plain move keeps the old edge's coverage");
        // One cell down.
        let moved = layer(Rect::new(0, 4, 10, 11));
        let down = translate_average(&small, &moved, 4, size, 0, 1);
        let fresh = downsample_average(&moved, 4, size);
        for (x, y) in [(0, 0), (0, 1), (0, 2), (1, 2), (2, 1), (2, 2)] {
            assert_eq!(down.pixel(x, y), fresh.pixel(x, y), "at {x}, {y}");
        }
    }

    #[test]
    fn a_blend_that_works_on_single_pixels_rules_out_averaging_in_layers_and_their_effects() {
        let doc = |layer, effect| {
            let mut doc = two_colors(Size::new(32, 16), SampleType::U8);
            let l = &mut doc.layers[1];
            l.blend = layer;
            l.effects.enabled = true;
            l.effects.items = vec![Effect::ColorOverlay { common: FxCommon::new(effect, 1.0), color: Color::BLACK }];
            doc
        };
        assert!(average_faithful(&doc(BlendMode::Normal, BlendMode::Multiply)));
        for by_pixel in [BlendMode::Dissolve, BlendMode::HardMix] {
            assert!(!average_faithful(&doc(by_pixel, BlendMode::Normal)));
            let mut overlay = doc(BlendMode::Normal, by_pixel);
            assert!(!average_faithful(&overlay));
            overlay.layers[1].effects.items[0].set_enabled(false);
            assert!(average_faithful(&overlay), "an effect switched off draws nothing");
        }
    }

    #[test]
    fn proxy_keeps_structure_and_ids() {
        let doc = Document::with_background("d", Size::new(4000, 3000), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let p = proxy_document(&doc, 4);
        assert_eq!((p.size.width, p.size.height), (1000, 750));
        assert_eq!(p.layers[0].id, doc.layers[0].id);
        assert_eq!(p.layers[0].surface().unwrap().pixel(999, 749), vec![1.0; 4]);
        assert!(proxy_faithful(&doc));
    }

    /// #5766: a smart object re-rendered on the proxy (a smart filter preview) goes through its
    /// placement, which must shrink with the canvas, cache and filter mask.
    #[test]
    fn proxy_scales_smart_object_placement() {
        use photocraft_doc::SmartSource;
        let mut doc = Document::new("smart", Size::new(64, 64), ColorMode::Rgb, SampleType::U8);
        let mut cache = Surface::new(doc.pixel_format());
        cache.fill_rect(Rect::new(16, 16, 32, 48), &[0.0, 0.0, 0.0, 1.0]);
        let source = SmartSource::Embedded { file_name: "s.png".into(), bytes: std::sync::Arc::new(Vec::new()) };
        let mut sm = SmartObject::new(source, Affine::translate(16.0, 16.0).mul(&Affine::scale(2.0)), Some(cache));
        let mut mask = LayerMask::hide_all();
        mask.surface.fill_rect(Rect::new(16, 16, 32, 32), &[1.0]);
        sm.filter_mask = Some(mask);
        sm.perspective = Some([2.0, 0.0, 16.0, 0.0, 2.0, 16.0, 0.0, 0.0, 1.0]);
        doc.layers.push(Layer::new("smart", LayerContent::Smart(sm)));
        let p = proxy_document(&doc, 4);
        let LayerContent::Smart(sm) = &p.layers[0].content else { panic!("a smart object") };
        assert_eq!(sm.transform, Affine { m: [0.5, 0.0, 0.0, 0.5, 4.0, 4.0] });
        assert_eq!(sm.perspective, Some([0.5, 0.0, 4.0, 0.0, 0.5, 4.0, 0.0, 0.0, 1.0]));
        assert_eq!(sm.cache.as_ref().unwrap().content_bounds(), Rect::new(4, 4, 8, 12));
        let mask = &sm.filter_mask.as_ref().unwrap().surface;
        assert_eq!((mask.pixel(4, 4)[0], mask.pixel(8, 8)[0]), (1.0, 0.0));
        // The document keeps its full-size placement.
        let LayerContent::Smart(orig) = &doc.layers[0].content else { panic!("a smart object") };
        assert_eq!(orig.transform.m[4], 16.0);
    }

    #[test]
    fn proxy_scales_the_selection() {
        let mut doc = Document::with_background("d", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let mut sel = Surface::new(PixelFormat::GRAY8);
        sel.fill_rect(Rect::new(0, 0, 32, 64), &[1.0]);
        doc.selection = Some(sel);
        let p = proxy_document(&doc, 4);
        let s = p.selection.as_ref().expect("selection kept");
        assert_eq!((s.pixel(7, 15)[0], s.pixel(8, 0)[0]), (1.0, 0.0));
        assert!(proxy_document(&Document::new("n", Size::new(8, 8), ColorMode::Rgb, SampleType::U8), 4).selection.is_none());
    }

    #[test]
    fn proxy_scales_quick_mask_at_every_depth() {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let mut doc = Document::new("mask", Size::new(16, 12), ColorMode::Rgb, depth);
            let mut surface = Surface::new(PixelFormat::new(ColorMode::Grayscale, depth, false));
            surface.fill_rect(Rect::new(0, 0, 8, 12), &[1.0]);
            let mut mask = photocraft_doc::AlphaChannel::new("Quick Mask", surface);
            mask.opacity = 0.25;
            doc.quick_mask = Some(mask);
            for k in [1, 2, 4] {
                let proxy = proxy_document(&doc, k);
                let mask = proxy.quick_mask.as_ref().unwrap();
                assert_eq!(mask.surface.pixel((8 / k - 1) as i32, 0), vec![1.0]);
                assert_eq!(mask.surface.pixel((8 / k) as i32, 0), vec![0.0], "depth {depth:?}, factor {k}");
                assert_eq!(mask.opacity, 0.25);
                assert_eq!(mask.surface.format().sample, depth);
            }
            assert_eq!(doc.quick_mask.as_ref().unwrap().surface.pixel(7, 0), vec![1.0], "source stays intact");
        }
    }

    #[test]
    fn visible_grain_uses_the_original_pixel_grid_even_during_the_first_drag() {
        let mut doc = two_colors(Size::new(32, 16), SampleType::U8);
        let grain = |amount| LayerContent::Adjustment(photocraft_doc::Adjustment::Grain { amount, size: 50.0, roughness: 50.0, seed: Some(3) });
        let layer = Layer::new("Grain", grain(0.0));
        let id = layer.id;
        let other = doc.layers[0].id;
        doc.layers.push(layer);
        assert!(proxy_faithful(&doc));
        assert!(!grain_needs_full_preview(&doc, other));
        assert!(grain_needs_full_preview(&doc, id));
        doc.layer_mut(id).unwrap().content = grain(40.0);
        assert!(!proxy_faithful(&doc));
        assert!(grain_needs_full_preview(&doc, other));
        doc.layer_mut(id).unwrap().visible = false;
        assert!(proxy_faithful(&doc));
        assert!(!grain_needs_full_preview(&doc, other));
    }

    #[test]
    fn proxy_accepts_empty_paths_but_keeps_geometry_and_effect_guards() {
        let mut doc = two_colors(Size::new(32, 16), SampleType::F32);
        doc.layers[1].vector_mask = Some(VectorMask::new(Path::new(vec![Subpath::default()])));
        assert!(proxy_faithful(&doc));
        // A lone knot has no fillable segments, but still carries document coordinates.
        doc.layers[1].vector_mask.as_mut().unwrap().path.subpaths[0].knots.push(Knot::corner(12.0, 8.0));
        assert!(!proxy_faithful(&doc));
        doc.layers[1].vector_mask.as_mut().unwrap().enabled = false;
        assert!(proxy_faithful(&doc));
        doc.layers[1].vector_mask = Some(VectorMask::new(Path::default()));
        doc.layers[1].effects.items.push(Effect::default_drop_shadow());
        doc.layers[1].effects.enabled = true;
        assert!(!proxy_faithful(&doc));
        doc.layers[1].effects.items[0].set_enabled(false);
        assert!(proxy_faithful(&doc));
    }

    #[test]
    fn a_hidden_layer_with_effects_does_not_rule_out_the_proxy_or_the_uniform_shortcut() {
        let mut doc = two_colors(Size::new(32, 16), SampleType::U8);
        doc.layers[1].effects.items.push(Effect::default_drop_shadow());
        doc.layers[1].effects.enabled = true;
        assert!(!proxy_faithful(&doc));
        assert!(crate::uniform::UniformAreas::new(&doc).is_none());
        doc.layers[1].visible = false;
        assert!(proxy_faithful(&doc));
        assert!(crate::uniform::UniformAreas::new(&doc).is_some());
        // Inside a hidden group too.
        doc.layers[1].visible = true;
        let group = Layer::group("g", vec![doc.layers.remove(1)]);
        doc.layers.push(group);
        assert!(!proxy_faithful(&doc));
        doc.layers[1].visible = false;
        assert!(proxy_faithful(&doc));
    }

    #[test]
    fn empty_vector_masks_keep_constant_coverage_at_every_depth() {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let mut doc = two_colors(Size::new(32, 16), depth);
            for path in [Path::default(), Path::new(vec![Subpath::default()])] {
                for inverted in [false, true] {
                    for density in [0.0, 0.25, 1.0] {
                        for feather in [0.0, 4.0] {
                            let mut mask = VectorMask::new(path.clone());
                            mask.path.inverted = inverted;
                            mask.density = density;
                            mask.feather = feather;
                            doc.layers[1].vector_mask = Some(mask);
                            assert!(proxy_faithful(&doc));
                            let coverage = if inverted { 1.0 - density } else { 1.0 };
                            let coverage = if feather > 0.0 { u16_coverage(coverage) } else { coverage };
                            let expected = [coverage, 0.0, 1.0 - coverage, 1.0];
                            let full = crate::render(&doc, doc.bounds());
                            for pixel in &full.px {
                                assert!(pixel.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6), "{depth:?} {inverted} {density} {feather}: {pixel:?}");
                            }
                            let proxy = proxy_document(&doc, 4);
                            assert_eq!(proxy.layers[1].vector_mask, doc.layers[1].vector_mask);
                            let reference = proxy_document(&opacity_reference(&doc, coverage), 4);
                            assert_same_pixels(&crate::render(&proxy, proxy.bounds()), &crate::render(&reference, reference.bounds()));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn empty_vector_mask_multiplies_a_feathered_pixel_mask_on_the_proxy() {
        let mut doc = two_colors(Size::new(32, 16), SampleType::F32);
        let mut surface = Surface::with_default(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false), &[0.25]);
        surface.fill_rect(Rect::new(0, 0, 16, 16), &[0.75]);
        doc.layers[1].mask = Some(LayerMask { surface, density: 0.5, feather: 2.0, ..LayerMask::reveal_all() });
        let mut mask = VectorMask::new(Path { inverted: true, ..Path::default() });
        mask.density = 0.75;
        mask.feather = 8.0;
        doc.layers[1].vector_mask = Some(mask);
        assert!(proxy_faithful(&doc));
        let reference = opacity_reference(&doc, 0.25);
        for k in [1, 2, 4] {
            let (actual, expected) = (proxy_document(&doc, k), proxy_document(&reference, k));
            // Q(0.25 * pixel) versus 0.25 * Q(pixel): U16 rounding differs by at most
            // 0.625 / 65535. Allow one U16 level plus a small float arithmetic allowance.
            assert_same_pixels_within(&crate::render(&actual, actual.bounds()), &crate::render(&expected, expected.bounds()), 1.0 / 65535.0 + 1e-6);
        }
    }

    #[test]
    fn empty_vector_masks_keep_the_pixel_mask_gradient_frame() {
        let mut doc = two_colors(Size::new(32, 16), SampleType::F32);
        doc.layers[1].content = LayerContent::Fill(Fill::gradient(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], 0.0, 1.0, GradientStyle::Linear, false));
        let mut pixel = LayerMask::hide_all();
        pixel.surface.fill_rect(Rect::new(8, 4, 24, 12), &[1.0]);
        doc.layers[1].mask = Some(pixel);
        for inverted in [false, true] {
            let mut mask = VectorMask::new(Path { inverted, ..Path::default() });
            mask.density = 0.5;
            mask.feather = 3.0;
            doc.layers[1].vector_mask = Some(mask);
            assert!(proxy_faithful(&doc));
            assert_eq!(crate::fill_frame(&doc.layers[1], doc.bounds()), Rect::new(8, 4, 24, 12));
            let actual = proxy_document(&doc, 4);
            assert_eq!(crate::fill_frame(&actual.layers[1], actual.bounds()), Rect::new(2, 1, 6, 3));
            let reference = proxy_document(&opacity_reference(&doc, u16_coverage(if inverted { 0.5 } else { 1.0 })), 4);
            assert_same_pixels(&crate::render(&actual, actual.bounds()), &crate::render(&reference, reference.bounds()));
        }
    }

    #[test]
    fn zero_density_geometry_still_blocks_the_proxy_and_anchors_a_gradient() {
        let mut doc = Document::new("gradient", Size::new(64, 32), ColorMode::Rgb, SampleType::F32);
        let fill = Fill::gradient(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], 0.0, 1.0, GradientStyle::Linear, false);
        let mut layer = Layer::new("gradient", LayerContent::Fill(fill));
        let path = Path::new(vec![Subpath::polygon(&[(16.0, 8.0), (48.0, 8.0), (48.0, 24.0), (16.0, 24.0)])]);
        let mut mask = VectorMask::new(path);
        mask.density = 0.0;
        layer.vector_mask = Some(mask);
        doc.layers.push(layer);
        assert!(!proxy_faithful(&doc));
        assert_eq!(crate::fill_frame(&doc.layers[0], doc.bounds()), Rect::new(16, 8, 48, 24));
        // Density zero reveals all pixels, but the unscaled path would still move the fill.
        let forced_proxy = proxy_document(&doc, 4);
        let exact = crate::render_reduced(&doc, 16, 8);
        let wrong = crate::render(&forced_proxy, forced_proxy.bounds());
        assert!(exact.px.iter().zip(&wrong.px).any(|(a, b)| (a[0] - b[0]).abs() > 0.1));
    }

    #[test]
    fn large_thumbnail_keeps_inverted_empty_mask_coverage() {
        // Default-only surfaces exercise the large-document branch without allocating 17 MP.
        let mut doc = two_colors(Size::new(4200, 4200), SampleType::F32);
        let mut mask = VectorMask::new(Path { inverted: true, ..Path::default() });
        mask.density = 0.75;
        mask.feather = 8.0;
        doc.layers[1].vector_mask = Some(mask);
        assert!(doc.size.area() > crate::PROXY_THUMBNAIL_PIXELS);
        assert!(proxy_faithful(&doc));
        let actual = crate::thumbnail_buffer(&doc, 4);
        assert_eq!(actual.rect, Rect::new(0, 0, 4, 4));
        let coverage = u16_coverage(0.25);
        assert_eq!(actual.px, vec![[coverage, 0.0, 1.0 - coverage, 1.0]; 16]);
    }
}
