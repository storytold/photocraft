use super::content::RENDER_TILE;
use super::ctx::Ctx;
use super::render::{band_rows_for, render, render_bands, render_tiled_with};
use super::{Buffer, Document, Rect, Rgba8Image, pattern, proxy, uniform};
use photocraft_raster::{Interrupt, Surface};

/// Documents above this many pixels get thumbnails from a proxy (see [`proxy`]) when that is
/// faithful; smaller ones are reduced from the exact composite.
pub const PROXY_THUMBNAIL_PIXELS: u64 = 16 << 20;

/// Downscaled RGBA8 render of the document (area-averaged) for thumbnails, navigators and
/// histograms, at most `max_side` pixels on its longer side. Large documents are reduced from a
/// downsampled proxy (about twice the thumbnail's size), so a thumbnail of a 200 MP document
/// costs milliseconds and no full-size composite; the rest stream the exact composite in bands.
pub fn thumbnail(doc: &Document, max_side: u32) -> Rgba8Image {
    thumbnail_buffer(doc, max_side).to_rgba8()
}

/// Width and height of [`thumbnail`]`(doc, max_side)`.
pub fn thumbnail_size(doc: &Document, max_side: u32) -> (u32, u32) {
    let b = doc.bounds();
    let longest = b.width().max(b.height()).max(1);
    let scale = (max_side as f32 / longest as f32).min(1.0);
    (((b.width() as f32 * scale).round() as u32).max(1), ((b.height() as f32 * scale).round() as u32).max(1))
}

/// [`thumbnail`] as straight-alpha floats (for callers that colour-convert it first).
pub fn thumbnail_buffer(doc: &Document, max_side: u32) -> Buffer {
    let (w, h) = thumbnail_size(doc, max_side);
    match thumbnail_proxy(doc, max_side) {
        Some(proxy) => render_reduced(&proxy, w, h),
        None => render_reduced(doc, w, h),
    }
}

/// The downsampled proxy [`thumbnail`] reduces `doc` from (about twice the thumbnail's size), or
/// `None` when it reduces the document itself.
pub fn thumbnail_proxy(doc: &Document, max_side: u32) -> Option<Document> {
    let b = doc.bounds();
    let longest = b.width().max(b.height()).max(1);
    let k = longest / max_side.max(1).saturating_mul(2);
    (k >= 2 && doc.size.area() > PROXY_THUMBNAIL_PIXELS && proxy::proxy_faithful(doc)).then(|| proxy::proxy_document(doc, k))
}

/// The document's composite area-averaged (premultiplied) down to `w`×`h` (clamped to the
/// document size), rendered in bands so no full-size composite is held.
pub fn render_reduced(doc: &Document, w: u32, h: u32) -> Buffer {
    render_reduced_in_bands(doc, doc.bounds(), w, h, None, 0)
}

/// [`render_reduced`] of any area of the document plane, `rect`, which may lie past the canvas
/// (layer pixels there are kept until a crop deletes them). The buffer's rect is in output pixels
/// from (0, 0).
pub fn render_reduced_rect(doc: &Document, rect: Rect, w: u32, h: u32) -> Buffer {
    render_reduced_in_bands(doc, rect, w, h, None, 0)
}

/// The part of [`render_reduced`]`(doc, w, h)` that a change to `damage` (document pixels) can
/// affect: the output pixels whose source areas meet it, rendered from just those areas, with the
/// same values the whole reduction gives them. The buffer's rect is in output pixels (empty when
/// `damage` misses the document), so a reduced canvas texture can update only what a stroke touched.
pub fn render_reduced_damage(doc: &Document, w: u32, h: u32, damage: Rect) -> Buffer {
    render_reduced_in_bands(doc, doc.bounds(), w, h, Some(damage), 0)
}

/// The composite of area `rect` reduced by the whole `factor`: output pixel `t` is the premultiplied average of the
/// area's pixels `[t·factor, (t+1)·factor)` counted from the area's own origin, clipped to the area, so the result is
/// `rect`'s size divided by `factor`, rounded up. A canvas display reads its texture regions this way; the cells follow
/// the region, not multiples of `factor` in the document (a detail region need not start on one).
pub fn render_reduced_by(doc: &Document, rect: Rect, factor: u32) -> Buffer {
    match render_reduced_cells(doc, rect, Cells::Factor(factor), None, 0, true, &mut ReducedStats::default(), Interrupt::NONE) {
        Ok(buf) => buf,
        // Only an interrupt fails a reduction, and this one has none.
        Err(_) => Buffer::transparent(Rect::EMPTY),
    }
}

/// The composite of area `rect` sampled every whole `factor` pixels, on the cells of [`render_reduced_by`]: output pixel
/// `t` is the area's pixel `t·factor` counted from the area's own origin, unblended, so a picture of only black and
/// white pixels stays black and white (#9831). The canvas reads its reduced textures this way while View › Pixel Art
/// Preview is on.
///
/// A document whose composite is one colour over some areas (see [`uniform::UniformAreas`]) costs what the averaged
/// read does: those areas are composited once per colour, and the rest only over the document tiles that hold sampled
/// pixels. Any other document is composited in bands of whole rows, one band after another with one context, as
/// [`render_bands`] does: a spatial filter's halo and the layer effects' maps are built once per band (not once per
/// sampled row), and no two renders share the context's effect clip at the same time. Rows past the last sampled one
/// are not composited.
pub fn render_sampled_by(doc: &Document, rect: Rect, factor: u32) -> Buffer {
    render_sampled_with(doc, rect, factor, true, &mut ReducedStats::default())
}

/// [`render_sampled_by`]; `uniform` off composites the area in bands without looking for one-colour areas (the
/// reference in tests).
pub(crate) fn render_sampled_with(doc: &Document, rect: Rect, factor: u32, uniform: bool, stats: &mut ReducedStats) -> Buffer {
    let k = factor.max(1);
    let (w, h) = (rect.width().div_ceil(k), rect.height().div_ceil(k));
    let out = Rect::from_xywh(0, 0, w, h);
    if rect.is_empty() {
        return Buffer::transparent(out);
    }
    let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(doc);
    let cx = Ctx::for_doc(doc, &patterns);
    if let Some(areas) = uniform.then(|| uniform::UniformAreas::new(doc)).flatten() {
        stats.uniform = true;
        return Buffer { rect: out, px: sampled_tiles(doc, rect, k, &cx, &areas, stats) };
    }
    let (step, k64) = (k as usize, i64::from(k));
    // The last sampled row ends the composited area.
    let last = i64::from(rect.y0) + i64::from(h - 1) * k64;
    let bottom = i32::try_from(last + 1).unwrap_or(rect.y1).min(rect.y1);
    let rows = band_rows_for(rect.width(), 0);
    let mut px: Vec<[f32; 4]> = Vec::with_capacity(w as usize * h as usize);
    let mut y = rect.y0;
    while y < bottom {
        let y1 = y.saturating_add(rows).min(bottom);
        let band = render_tiled_with(doc, Rect::new(rect.x0, y, rect.x1, y1), RENDER_TILE, &cx);
        stats.composited += band.px.len() as u64;
        let bw = rect.width() as usize;
        for by in y..y1 {
            if (i64::from(by) - i64::from(rect.y0)) % k64 != 0 {
                continue;
            }
            let at = (by - y) as usize * bw;
            match band.px.get(at..at + bw) {
                Some(line) => px.extend(line.iter().step_by(step).copied()),
                // A band too large to render comes back empty: its rows stay transparent.
                None => px.extend(std::iter::repeat_n([0.0; 4], w as usize)),
            }
        }
        y = y1;
    }
    px.resize(w as usize * h as usize, [0.0; 4]);
    Buffer { rect: out, px }
}

/// A document tile of a sampled read: its part of the area (whose values decide whether it is one colour), the
/// output columns and rows it holds, and the area it is composited over when it is not one colour (from its first
/// sampled pixel to its last).
struct SampledTile {
    whole: Rect,
    part: Rect,
    cols: (usize, usize),
    rows: (usize, usize),
}

/// The texels of [`render_sampled_with`] for a document whose composite at each pixel depends only on the surfaces'
/// values there (`areas`): a one-colour tile is composited once per colour, any other only over its sampled pixels, a
/// tile holding none is skipped. Tiles lie on the document's tile grid, in bands of tile rows.
fn sampled_tiles(doc: &Document, rect: Rect, k: u32, cx: &Ctx<'_>, areas: &uniform::UniformAreas<'_>, stats: &mut ReducedStats) -> Vec<[f32; 4]> {
    let photo = plain_background(doc);
    let (w, h) = (rect.width().div_ceil(k) as usize, rect.height().div_ceil(k) as usize);
    let (k, t) = (i64::from(k), i64::from(RENDER_TILE));
    // The texels sampled from document coordinates [a, b) of an axis whose area starts at `o`.
    let texels = |a: i64, b: i64, o: i64| {
        let first = (a - o + k - 1).div_euclid(k);
        (first as usize, (b - o + k - 1).div_euclid(k).max(first) as usize)
    };
    // The tile spans of an axis from `a` to `b`, on the document's tile grid, clipped to it.
    let spans = |a: i32, b: i32| {
        let (a, b) = (i64::from(a), i64::from(b));
        (a.div_euclid(t) * t..b).step_by(t as usize).map(move |g| (g.max(a), (g + t).min(b))).collect::<Vec<_>>()
    };
    let columns: Vec<((i64, i64), (usize, usize))> =
        spans(rect.x0, rect.x1).into_iter().map(|(x0, x1)| ((x0, x1), texels(x0, x1, i64::from(rect.x0)))).filter(|(_, (c0, c1))| c0 < c1).collect();
    let band_tiles = (band_rows_for(rect.width(), 0) / RENDER_TILE).max(1) as usize;
    let mut px = vec![[0.0f32; 4]; w * h];
    for band in spans(rect.y0, rect.y1).chunks(band_tiles) {
        let tiles: Vec<SampledTile> = band
            .iter()
            .map(|&(y0, y1)| ((y0, y1), texels(y0, y1, i64::from(rect.y0))))
            .filter(|(_, (r0, r1))| r0 < r1)
            .flat_map(|((y0, y1), rows)| {
                columns.iter().map(move |&((x0, x1), cols)| {
                    let at = |v: usize, o: i32| o + (v as i64 * k) as i32;
                    SampledTile {
                        whole: Rect::new(x0 as i32, y0 as i32, x1 as i32, y1 as i32),
                        part: Rect::new(at(cols.0, rect.x0), at(rows.0, rect.y0), at(cols.1 - 1, rect.x0) + 1, at(rows.1 - 1, rect.y0) + 1),
                        cols,
                        rows,
                    }
                })
            })
            .collect();
        let one = |tile: &SampledTile| -> Part {
            let render = |r: Rect| render_tiled_with(doc, r, RENDER_TILE, cx);
            match areas.color(tile.whole, |r| render(r).px.first().copied()) {
                Some(p) => Part::Solid(p),
                None => Part::read(photo, tile.part, render),
            }
        };
        let parts = super::par::map(&tiles, one);
        for (tile, part) in tiles.iter().zip(&parts) {
            let (c0, c1) = tile.cols;
            for ty in tile.rows.0..tile.rows.1 {
                let row = &mut px[ty * w + c0..ty * w + c1];
                let at = (ty - tile.rows.0) * k as usize * tile.part.width() as usize;
                match part {
                    Part::Solid(p) => row.fill(*p),
                    Part::Opaque8(bytes) => {
                        for (texel, p) in row.iter_mut().zip(bytes[at..].iter().step_by(k as usize)) {
                            *texel = rgb8(p);
                        }
                    }
                    Part::Px(buf) => {
                        // A part too large to render comes back empty: its texels stay transparent.
                        for (i, texel) in row.iter_mut().enumerate() {
                            *texel = buf.px.get(at + i * k as usize).copied().unwrap_or([0.0; 4]);
                        }
                    }
                }
            }
        }
        stats.composited += parts.iter().map(|p| if let Part::Px(b) = p { b.px.len() as u64 } else { 0 }).sum::<u64>();
    }
    px
}

/// [`render_reduced_rect`] (or, with `damage`, [`render_reduced_damage`]) of area `b` with an
/// explicit band height (see [`render_bands`]).
pub(crate) fn render_reduced_in_bands(doc: &Document, b: Rect, w: u32, h: u32, damage: Option<Rect>, band_rows: i32) -> Buffer {
    render_reduced_with(doc, b, w, h, damage, band_rows, true, &mut ReducedStats::default())
}

/// What a reduced render composited (tests check that one-colour areas are not composited).
#[derive(Debug, Default)]
pub(crate) struct ReducedStats {
    /// Whether one-colour areas were looked for ([`uniform::UniformAreas`]).
    pub(crate) uniform: bool,
    /// Document pixels composited one by one.
    pub(crate) composited: u64,
}

/// A flat photo opens as one locked Background. Only a plain Normal layer can contribute its
/// encoded RGB directly. A lock alone doesn't guarantee opacity, so check each tile too.
fn plain_background(doc: &Document) -> Option<&Surface> {
    let layer = doc.background()?;
    let surface = layer.surface()?;
    (doc.layers.len() == 1
        && super::render::eight_bit_rgb(doc)
        && surface.format() == photocraft_color::PixelFormat::RGBA8
        && layer.visible
        && layer.blend == photocraft_color::BlendMode::Normal
        && layer.opacity == 1.0
        && layer.fill_opacity == 1.0
        && layer.mask.is_none()
        && layer.vector_mask.is_none()
        && layer.frame.is_none()
        && layer.video.is_none()
        && !super::effects::has_effects(layer)
        && layer.excluded_channels == 0
        && layer.blend_if.is_default()
        && layer.advanced.is_default())
    .then_some(surface)
}

/// Match the RGBA8 surface reader, including its rounding before the row sums.
fn rgb8(p: &[u8; 4]) -> [f32; 4] {
    [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, 1.0]
}

/// One colour (premultiplied for area averaging), a tile of a flat photo or composited pixels.
enum Part {
    Solid([f32; 4]),
    Opaque8(Vec<[u8; 4]>),
    Px(Buffer),
}

impl Part {
    fn read(photo: Option<&Surface>, rect: Rect, render: impl FnOnce(Rect) -> Buffer) -> Self {
        if let Some(s) = photo {
            // Keep four bytes per source pixel in this band instead of a float composite (#12780).
            let mut bytes = vec![[0; 4]; rect.width() as usize * rect.height() as usize];
            s.read_rgba8_into(rect, &mut bytes);
            if bytes.iter().all(|p| p[3] == 255) {
                return Self::Opaque8(bytes);
            }
        }
        Self::Px(render(rect))
    }
}

/// A column of document tiles in a reduced render (`b`-relative source columns).
struct TileColumn {
    /// The columns rendered: the tile's, within the source area.
    x0: usize,
    x1: usize,
    /// The whole tile's columns within `b`, whose values decide whether it is one colour.
    whole: (i64, i64),
    /// Runs of (output column, how many of the rendered columns it averages).
    runs: Vec<(usize, f32)>,
}

/// [`render_reduced_in_bands`]; `uniform` off composites every pixel (the reference in tests).
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_reduced_with(
    doc: &Document,
    b: Rect,
    w: u32,
    h: u32,
    damage: Option<Rect>,
    band_rows: i32,
    uniform: bool,
    stats: &mut ReducedStats,
) -> Buffer {
    match render_reduced_cells(doc, b, Cells::Fit(w, h), damage, band_rows, uniform, stats, Interrupt::NONE) {
        Ok(buf) => buf,
        // Only an interrupt fails a reduction, and this one has none.
        Err(_) => Buffer::transparent(Rect::EMPTY),
    }
}

/// How a reduced render maps document pixels of its area to output pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Cells {
    /// `w`×`h` output pixels spread evenly over the area ([`render_reduced`]).
    Fit(u32, u32),
    /// Output pixel `t` covers the area's pixels `[t·k, (t+1)·k)`, clipped to the area: a
    /// globally aligned reduction by `k` when the area starts on a multiple of `k`
    /// ([`crate::viewport::render_page`]).
    Factor(u32),
}

/// [`render_reduced_with`] on a cell grid, checking `interrupt` between bands.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_reduced_cells(
    doc: &Document,
    b: Rect,
    cells: Cells,
    damage: Option<Rect>,
    band_rows: i32,
    uniform: bool,
    stats: &mut ReducedStats,
    interrupt: Interrupt<'_>,
) -> Result<Buffer, String> {
    let (fw, fh) = (b.width() as usize, b.height() as usize);
    let (w, h, k) = match cells {
        Cells::Fit(w, h) => (w.clamp(1, b.width().max(1)) as usize, h.clamp(1, b.height().max(1)) as usize, None),
        Cells::Factor(k) => {
            let k = k.max(1);
            (b.width().div_ceil(k).max(1) as usize, b.height().div_ceil(k).max(1) as usize, Some(k as usize))
        }
    };
    let full = Rect::from_xywh(0, 0, w as u32, h as u32);
    if fw == 0 || fh == 0 {
        return Ok(Buffer::transparent(if damage.is_some() { Rect::EMPTY } else { full }));
    }
    // Output column / row of each document column / row: output pixel t covers [t·f/n, (t+1)·f/n)
    // (or [t·k, (t+1)·k) on a factor grid).
    let span = |t: usize, f: usize, n: usize| match k {
        Some(k) => ((t * k).min(f), ((t + 1) * k).min(f)),
        None => (t * f / n, ((t + 1) * f / n).max(t * f / n + 1).min(f)),
    };
    // The output pixel whose span holds document column / row `x` (spans are contiguous: n <= f).
    let cell = |x: usize, f: usize, n: usize| match k {
        Some(k) => x / k,
        None => ((x + 1) * n).saturating_sub(1) / f,
    };
    // Output pixels to produce and the document area they cover.
    let out = match damage {
        None => full,
        Some(d) => {
            let d = d.intersect(&b);
            if d.is_empty() {
                return Ok(Buffer::transparent(Rect::EMPTY));
            }
            let (x0, x1) = ((d.x0 - b.x0) as usize, (d.x1 - b.x0) as usize);
            let (y0, y1) = ((d.y0 - b.y0) as usize, (d.y1 - b.y0) as usize);
            Rect::new(cell(x0, fw, w) as i32, cell(y0, fh, h) as i32, cell(x1 - 1, fw, w) as i32 + 1, cell(y1 - 1, fh, h) as i32 + 1)
        }
    };
    let (ox0, oy0, ow, oh) = (out.x0 as usize, out.y0 as usize, out.width() as usize, out.height() as usize);
    let (sx0, sx1) = (span(ox0, fw, w).0, span(ox0 + ow - 1, fw, w).1);
    let (sy0, sy1) = (span(oy0, fh, h).0, span(oy0 + oh - 1, fh, h).1);
    let src = Rect::new(b.x0 + sx0 as i32, b.y0 + sy0 as i32, b.x0 + sx1 as i32, b.y0 + sy1 as i32);
    if (w, h) == (fw, fh) {
        let mut px = render(doc, src);
        px.rect = out;
        return Ok(px);
    }
    let map = |f: usize, n: usize| {
        let mut m = vec![0u32; f];
        for t in 0..n {
            let (a, z) = span(t, f, n);
            m[a..z].fill(t as u32);
        }
        m
    };
    let (cols, rows) = (map(fw, w), map(fh, h));
    let cols = &cols[sx0..sx1];
    let mut acc = vec![[0.0f32; 4]; ow * oh];
    // Each output row sums its source rows in a band (in order, top to bottom), each row's pixels
    // left to right: `row(y, out)` adds source row `y` (band-relative) to output row `out`.
    let sum_band = |acc: &mut [[f32; 4]], by0: usize, by1: usize, row: &(dyn Fn(usize, &mut [[f32; 4]]) + Sync)| {
        let (t0, t1) = (rows[by0] as usize, rows[by1 - 1] as usize + 1);
        let sum_row = |t: usize, out: &mut [[f32; 4]]| {
            let (a, z) = span(t, fh, h);
            for y in a.max(by0)..z.min(by1) {
                row(y - by0, out);
            }
        };
        let part = &mut acc[(t0 - oy0) * ow..(t1 - oy0) * ow];
        super::par::for_each_chunk(part, ow, |i, out| sum_row(t0 + i, out));
    };
    let add = |o: &mut [f32; 4], p: &[f32; 4]| {
        for i in 0..3 {
            o[i] += p[i] * p[3];
        }
        o[3] += p[3];
    };
    if let Some(uniform) = uniform.then(|| uniform::UniformAreas::new(doc)).flatten() {
        stats.uniform = true;
        let photo = plain_background(doc);
        // One-colour tiles (a new document's background, the empty parts of a sparse one) are
        // composited once per colour and summed per run of source columns, not per pixel
        // (#4017). Tiles lie on the document's tile grid whatever `damage` is, so a damage
        // render sums exactly what the whole reduction does.
        let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(doc);
        let cx = Ctx::for_doc(doc, &patterns);
        let t = RENDER_TILE as usize;
        // The document tile grid (the surfaces' own), in `b`-relative coordinates: the start of
        // the tile holding `v` (negative when `b` starts inside a tile).
        let grid = |v: usize, o: i32| (i64::from(o) + v as i64).div_euclid(t as i64) * t as i64 - i64::from(o);
        let tile_cols: Vec<TileColumn> = (grid(sx0, b.x0)..sx1 as i64)
            .step_by(t)
            .map(|gx| {
                let (x0, x1) = ((gx.max(0) as usize).max(sx0), ((gx + t as i64) as usize).min(sx1));
                let mut runs: Vec<(usize, f32)> = Vec::new();
                for &c in &cols[x0 - sx0..x1 - sx0] {
                    match runs.last_mut() {
                        Some((last, n)) if *last == c as usize - ox0 => *n += 1.0,
                        _ => runs.push((c as usize - ox0, 1.0)),
                    }
                }
                TileColumn { x0, x1, whole: (gx.max(0), (gx + t as i64).min(fw as i64)), runs }
            })
            .collect();
        let band_h = band_rows_for(src.width(), band_rows).max(RENDER_TILE) as usize;
        let mut y = grid(sy0, b.y0);
        while y < sy1 as i64 {
            interrupt.check().map_err(|e| e.to_string())?;
            let y1 = (y + band_h as i64).min(sy1 as i64);
            let tiles: Vec<(Rect, Rect)> = (y..y1)
                .step_by(t)
                .flat_map(|gy| {
                    tile_cols.iter().map(move |&TileColumn { x0, x1, whole: (gx0, gx1), .. }| {
                        let at = |x0: i64, y0: i64, x1: i64, y1: i64| Rect::new(b.x0 + x0 as i32, b.y0 + y0 as i32, b.x0 + x1 as i32, b.y0 + y1 as i32);
                        let (gy0, gy1) = (gy.max(0), (gy + t as i64).min(fh as i64));
                        (at(gx0, gy0, gx1, gy1), at(x0 as i64, gy0.max(sy0 as i64), x1 as i64, gy1.min(sy1 as i64)))
                    })
                })
                .collect();
            let one = |(whole, part): &(Rect, Rect)| -> Part {
                let render = |r: Rect| render_tiled_with(doc, r, RENDER_TILE, &cx);
                match uniform.color(*whole, |r| render(r).px.first().copied()) {
                    Some(p) => Part::Solid([p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]]),
                    None => Part::read(photo, *part, render),
                }
            };
            let parts = super::par::map(&tiles, one);
            stats.composited += parts.iter().map(|p| if let Part::Px(b) = p { b.px.len() as u64 } else { 0 }).sum::<u64>();
            let (by0, by1) = (y.max(sy0 as i64) as usize, y1 as usize);
            let n = tile_cols.len();
            let band_y = y;
            sum_band(&mut acc, by0, by1, &|row: usize, out: &mut [[f32; 4]]| {
                let y = (by0 + row) as i64;
                let j = (y - band_y) as usize / t;
                let ty = (y - (band_y + (j * t) as i64).max(sy0 as i64)) as usize;
                for (TileColumn { x0, x1, runs, .. }, part) in tile_cols.iter().zip(parts.iter().skip(j * n).take(n)) {
                    match part {
                        Part::Solid(pa) => {
                            for &(c, k) in runs {
                                let o = &mut out[c];
                                for i in 0..4 {
                                    o[i] += pa[i] * k;
                                }
                            }
                        }
                        Part::Opaque8(bytes) => {
                            let tw = x1 - x0;
                            for (p, &c) in bytes[ty * tw..(ty + 1) * tw].iter().zip(&cols[x0 - sx0..x1 - sx0]) {
                                add(&mut out[c as usize - ox0], &rgb8(p));
                            }
                        }
                        Part::Px(buf) => {
                            let tw = x1 - x0;
                            for (p, &c) in buf.px.iter().skip(ty * tw).take(tw).zip(&cols[x0 - sx0..x1 - sx0]) {
                                add(&mut out[c as usize - ox0], p);
                            }
                        }
                    }
                }
            });
            y = y1;
        }
    } else {
        render_bands(doc, src, band_rows, |band| -> Result<(), String> {
            interrupt.check().map_err(|e| e.to_string())?;
            stats.composited += band.px.len() as u64;
            let (by0, by1) = ((band.rect.y0 - b.y0) as usize, (band.rect.y1 - b.y0) as usize);
            let sw = sx1 - sx0;
            sum_band(&mut acc, by0, by1, &|y: usize, out: &mut [[f32; 4]]| {
                for (p, &c) in band.px[y * sw..(y + 1) * sw].iter().zip(cols) {
                    add(&mut out[c as usize - ox0], p);
                }
            });
            Ok(())
        })?;
    }
    let col_w: Vec<usize> = (0..ow)
        .map(|x| {
            let (x0, x1) = span(ox0 + x, fw, w);
            (x1 - x0).max(1)
        })
        .collect();
    let norm_row = |row: usize, out: &mut [[f32; 4]]| {
        let (y0, y1) = span(oy0 + row, fh, h);
        let rh = (y1 - y0).max(1);
        for (p, &cw) in out.iter_mut().zip(&col_w) {
            let a = p[3];
            if a > 0.0 {
                let n = (rh * cw) as f32;
                *p = [p[0] / a, p[1] / a, p[2] / a, a / n];
            } else {
                *p = [0.0; 4];
            }
        }
    };
    super::par::for_each_chunk(&mut acc, ow, norm_row);
    interrupt.check().map_err(|e| e.to_string())?;
    Ok(Buffer { rect: out, px: acc })
}
