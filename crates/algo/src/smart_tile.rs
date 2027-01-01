//! Smart object tiling: a placed source image repeated over the canvas in the lattice its own placement spans, so the
//! copies turn, scale and skew with the object.
//!
//! The work is split so that moving a tiled object costs next to nothing:
//!
//! 1. [`plan`] decides how a placement is drawn. It does not change when the placement moves by whole pixels.
//! 2. [`prepare`] does the resampling, once per plan. The caller keeps the result.
//! 3. [`fill`] covers an area from it.
//!
//! A placement that keeps the axes gets a box of whole pixels, as an untiled one does with the bicubic variants, so one
//! copy is resampled into that box (with the kernels of an untiled placement) and [`fill`] only copies rows. Any other
//! affine placement, and one whose box is many times the area to cover, brings the source down to about the size it is shown at and samples that once per covered pixel.
//! Either way the cost depends on the size of the source and of the area, never on the number of copies.
//!
//! Filters read across the edge of a copy into its neighbour, so a seamless image stays seamless at any scale.

use photocraft_color::PixelFormat;
use photocraft_geom::{Affine, Rect, TileRepeat};
use photocraft_raster::{AllocationError, Interrupt, Surface};

use crate::transform::{Homography, Interp, bicubic, warp_surface_in_canvas_clipped};

/// A copy is resampled whole while it has at most this many times the pixels of the area to cover (or
/// [`SMALL_COPY`]); a larger one, of which little shows, is sampled where it shows.
const WHOLE_COPY: u64 = 4;
const SMALL_COPY: u64 = 1 << 20;
/// Pixels a resampled copy may be stored in, its rows repeated ([`stored_row`]): at eight bits per channel a quarter of
/// what the engine keeps for redrawing.
const LARGEST_COPY: u64 = if cfg!(target_arch = "wasm32") { 1 << 23 } else { 1 << 25 };
/// Image positions one output tile may span along an axis. Only an image already brought down to a single pixel there spans
/// more, where every position shows the same.
const SPAN: f64 = 65536.0;
/// Samples (pixels × channels) of a sampled source that are read once for all output tiles; a larger source is read
/// around each of them.
const SHARED_SAMPLES: usize = 1 << 24;
/// Rows of a resampled copy are repeated to at least this many pixels, so tiny copies aren't written pixel by pixel.
const RUN: usize = 512;
/// Output tiles held as `f32` at a time.
const BATCH: usize = 64;

/// The repetition along the source's own x and y axes.
pub type Repeat = [TileRepeat; 2];

/// How a placement is drawn. Equal plans of the same source share one [`Prepared`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Plan {
    /// The placement keeps the axes: copies of `size` whole pixels, mirrored where `flip` says.
    Copies { size: [i32; 2], flip: [bool; 2] },
    /// Sampled through the inverse placement, from the source brought to `size` pixels.
    /// `upright`: the placement keeps the axes, but its box is too large to draw whole.
    Sampled { size: [i32; 2], upright: bool },
}

/// The edge `v` of a placed box on whole pixels: rounded where it falls, as untiled placements are.
fn edge(v: f64) -> f64 {
    (v + 0.5 + 1e-6).floor()
}

/// The box a placement that keeps the axes puts `rect` in, on whole pixels and at least one pixel wide and high, and which
/// axes it mirrors. `None` for any other placement and one too large to count in pixels.
fn whole_box(rect: Rect, t: &Affine) -> Option<(Rect, [bool; 2])> {
    let [a, b, c, d, e, f] = t.m;
    if b.abs() > 1e-9 || c.abs() > 1e-9 {
        return None;
    }
    let side = |s: f64, o: f64, from: i32, to: i32| {
        let (p, q) = (edge(s * f64::from(from) + o), edge(s * f64::from(to) + o));
        let (lo, hi) = (p.min(q), p.max(q).max(p.min(q) + 1.0));
        let limit = f64::from(i32::MAX / 2);
        (lo.abs() <= limit && hi.abs() <= limit).then_some((lo as i32, hi as i32))
    };
    let (x, y) = (side(a, e, rect.x0, rect.x1)?, side(d, f, rect.y0, rect.y1)?);
    Some((Rect::new(x.0, y.0, x.1, y.1), [a < 0.0, d < 0.0]))
}

/// `t`, or for a placement of `rect` that keeps the axes the one that fills its box of whole pixels exactly.
pub fn snapped(rect: Rect, t: &Affine) -> Affine {
    let Some((at, flip)) = whole_box(rect, t).filter(|_| !rect.is_empty()) else { return *t };
    let side = |flip: bool, (from, len): (i32, u32), (to, size): (i32, u32)| {
        let k = f64::from(size) / f64::from(len);
        if flip { (-k, f64::from(to) + f64::from(size) + k * f64::from(from)) } else { (k, f64::from(to) - k * f64::from(from)) }
    };
    let (a, e) = side(flip[0], (rect.x0, rect.width()), (at.x0, at.width()));
    let (d, f) = side(flip[1], (rect.y0, rect.height()), (at.y0, at.height()));
    Affine { m: [a, 0.0, 0.0, d, e, f] }
}

/// Pixels in a stored row of a copy `w` pixels wide: whole periods of the repetition, at least [`RUN`] pixels.
fn stored_row(w: u64, across: TileRepeat) -> u64 {
    let period = if across == TileRepeat::Mirror { 2 * w } else { w };
    if across == TileRepeat::Off { w } else { period * (RUN as u64).div_ceil(period.max(1)) }
}

/// How to draw `rect` placed by `t` and repeated by `repeat` over an area of `area` pixels. `None` when the placement is
/// degenerate or not finite.
pub fn plan(rect: Rect, t: &Affine, repeat: Repeat, interp: Interp, area: u64) -> Option<Plan> {
    if rect.is_empty() || !t.m.iter().all(|v| v.is_finite()) {
        return None;
    }
    let inv = t.inverse()?;
    if !inv.m.iter().all(|v| v.is_finite()) {
        return None;
    }
    let whole = whole_box(rect, t);
    if let Some((r, flip)) = whole
        && u64::from(r.width()) * u64::from(r.height()) <= area.saturating_mul(WHOLE_COPY).max(SMALL_COPY)
        && stored_row(u64::from(r.width()), repeat[0]) * u64::from(r.height()) <= LARGEST_COPY
    {
        return Some(Plan::Copies { size: [r.width() as i32, r.height() as i32], flip });
    }
    // Source pixels per output pixel along each source axis: an axis that shrinks is brought down by it first, so
    // sampling at one point per pixel doesn't alias. Nearest Neighbor picks its pixels from the source as it is.
    let [a, b, c, d, ..] = inv.m;
    let shown = |len: u32, step: f64| {
        let shrinks = interp != Interp::Nearest && step > 1.0;
        if shrinks { (f64::from(len) / step).ceil().clamp(1.0, f64::from(len)) as i32 } else { len as i32 }
    };
    let size = [shown(rect.width(), a.hypot(c)), shown(rect.height(), b.hypot(d))];
    // One that keeps the axes is brought to the pixels of its box, so each is sampled where it is.
    let size = match whole {
        Some((r, _)) if interp != Interp::Nearest => [size[0].min(r.width() as i32).max(1), size[1].min(r.height() as i32).max(1)],
        _ => size,
    };
    Some(Plan::Sampled { size, upright: whole.is_some() })
}

/// A source made ready for [`fill`] by [`prepare`].
#[derive(Clone, Debug)]
pub struct Prepared {
    format: PixelFormat,
    repeat: Repeat,
    pixels: Pixels,
}

#[derive(Clone, Debug)]
enum Pixels {
    /// One copy of `size`, in the output's bytes. Each stored row is `row` pixels: whole periods of the repetition along x
    /// (a mirrored one holds both the copy and its mirror image), or the copy alone when it doesn't repeat.
    Copies { bytes: Vec<u8>, size: [usize; 2], row: usize },
    /// The source at `size`, its corner at the origin. `snap`: drawn on whole pixels where the placement keeps the axes.
    Sampled { image: Image, size: [i32; 2], interp: Interp, snap: bool },
}

#[derive(Clone, Debug)]
enum Image {
    /// Premultiplied samples of the whole source.
    Shared(Vec<f32>),
    Large(Surface),
}

impl Prepared {
    /// The bytes it holds, for a cache to count.
    pub fn bytes(&self) -> usize {
        match &self.pixels {
            Pixels::Copies { bytes, .. } => bytes.len(),
            Pixels::Sampled { image: Image::Shared(px), .. } => px.len() * size_of::<f32>(),
            Pixels::Sampled { image: Image::Large(s), .. } => s.tiles().map(|(_, t)| t.len()).sum(),
        }
    }
}

/// Resamples `src` (its pixels in `rect`) as `plan` says, reading across the edges as `repeat` continues them.
pub fn prepare(src: &Surface, rect: Rect, plan: Plan, repeat: Repeat, interp: Interp) -> Result<Prepared, AllocationError> {
    let interp = crate::warp::placement_interp(interp, src.format());
    let fmt = src.format();
    let format = PixelFormat::new(fmt.mode, fmt.sample, true);
    let converted;
    let src = if fmt.alpha {
        src
    } else {
        converted = src.try_convert(format)?;
        &converted
    };
    let pixels = match plan {
        Plan::Copies { size, flip } => {
            let one = resized(src, rect, size, repeat, interp)?;
            copies(&one, size, flip, repeat[0])?
        }
        Plan::Sampled { size, upright } => {
            // Bicubic Automatic is plain Bicubic for a placement that doesn't keep the axes, as for an untiled one.
            let interp = if interp == Interp::BicubicAutomatic && !upright { Interp::Bicubic } else { interp };
            let image = resized(src, rect, size, repeat, interp)?;
            let samples = (size[0] as usize).saturating_mul(size[1] as usize).saturating_mul(format.channels());
            let image = if samples <= SHARED_SAMPLES {
                let mut px = image.try_read_region(Rect::new(0, 0, size[0], size[1]))?;
                premultiply(&mut px, format.channels());
                Image::Shared(px)
            } else {
                Image::Large(image)
            };
            Pixels::Sampled { image, size, interp: interp.without_variants(), snap: true }
        }
    };
    Ok(Prepared { format, repeat, pixels })
}

/// About the bytes [`prepare_preview`] holds for a source of `fmt` in `rect` at `level`.
pub fn preview_bytes(rect: Rect, fmt: PixelFormat, level: u32) -> u64 {
    let side = |v: u32| u64::from((v >> level.min(31)).max(1));
    let format = PixelFormat::new(fmt.mode, fmt.sample, true);
    let samples = side(rect.width()) * side(rect.height()) * format.channels() as u64;
    let own_bytes = level == 0 && samples > SHARED_SAMPLES as u64;
    samples * if own_bytes { (format.bytes_per_pixel() / format.channels()).max(1) as u64 } else { size_of::<f32>() as u64 }
}

/// `src` brought down `2^level` times by plain averages, for live previews: a fraction of the work of [`prepare`]. Filled
/// bilinearly, or with `nearest` by the nearest pixel, exactly where the placement says ([`snapped`] gives the one the
/// final drawing uses).
pub fn prepare_preview(src: &Surface, rect: Rect, level: u32, repeat: Repeat, nearest: bool) -> Result<Prepared, AllocationError> {
    let size = [rect.width(), rect.height()].map(|v| (v >> level.min(31)).max(1) as usize);
    let (w, h) = (rect.width() as usize, rect.height() as usize);
    let fmt = src.format();
    let format = PixelFormat::new(fmt.mode, fmt.sample, true);
    let interp = if nearest { Interp::Nearest } else { Interp::Bilinear };
    let (n, from) = (format.channels(), src.channels());
    if size == [w, h] && size[0].saturating_mul(size[1]).saturating_mul(n) > SHARED_SAMPLES {
        let mut whole = prepare(src, rect, Plan::Sampled { size: size.map(|v| v as i32), upright: false }, repeat, interp)?;
        if let Pixels::Sampled { snap, .. } = &mut whole.pixels {
            *snap = false;
        }
        return Ok(whole);
    }
    let len = size[0].checked_mul(size[1]).and_then(|p| p.checked_mul(n)).ok_or(AllocationError::SizeOverflow)?;
    let mut px = Vec::new();
    px.try_reserve_exact(len).map_err(|_| AllocationError::NotEnoughMemory { bytes: len.saturating_mul(size_of::<f32>()) })?;
    px.resize(len, 0.0f32);
    let start = |i: usize, len: usize, size: usize| (i as u64 * len as u64 / size as u64) as usize;
    let failed = std::sync::Mutex::new(None);
    crate::par::chunks_mut(&mut px, size[0] * n, true, |y, out| {
        let (y0, y1) = (start(y, h, size[1]), start(y + 1, h, size[1]));
        let band = Rect::new(rect.x0, rect.y0 + y0 as i32, rect.x1, rect.y0 + y1 as i32);
        let read = match src.try_read_region(band) {
            Ok(read) => read,
            Err(e) => {
                *failed.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(e);
                return;
            }
        };
        for line in read.chunks_exact(w * from) {
            for (x, sum) in out.chunks_exact_mut(n).enumerate() {
                let cells = line.get(start(x, w, size[0]) * from..start(x + 1, w, size[0]) * from).unwrap_or(&[]);
                for p in cells.chunks_exact(from) {
                    // Premultiplied; a source without alpha is opaque.
                    let alpha = if fmt.alpha { p.get(n - 1).copied().unwrap_or(1.0) } else { 1.0 };
                    for (s, v) in sum.iter_mut().zip(p.iter().take(n - 1)) {
                        *s += v * alpha;
                    }
                    if let Some(s) = sum.last_mut() {
                        *s += alpha;
                    }
                }
            }
        }
        for (x, sum) in out.chunks_exact_mut(n).enumerate() {
            let count = ((start(x + 1, w, size[0]) - start(x, w, size[0])) * (y1 - y0)).max(1) as f32;
            sum.iter_mut().for_each(|s| *s /= count);
        }
    });
    if let Some(e) = failed.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner) {
        return Err(e);
    }
    Ok(Prepared { format, repeat, pixels: Pixels::Sampled { image: Image::Shared(px), size: size.map(|v| v as i32), interp, snap: false } })
}

fn premultiply(px: &mut [f32], n: usize) {
    for p in px.chunks_exact_mut(n) {
        if let Some((alpha, colour)) = p.split_last_mut() {
            colour.iter_mut().for_each(|v| *v *= *alpha);
        }
    }
}

/// `src`'s `rect` at `size` pixels with its corner at the origin. A resized axis is filtered over the repetition.
fn resized(src: &Surface, rect: Rect, size: [i32; 2], repeat: Repeat, interp: Interp) -> Result<Surface, AllocationError> {
    let (w, h) = (rect.width() as i32, rect.height() as i32);
    if [w, h] == size {
        let mut out = Surface::new(src.format());
        for band in bands(rect) {
            out.try_write_region(band.translate(-rect.x0, -rect.y0), &src.try_read_region(band)?)?;
        }
        return Ok(out);
    }
    let k = [f64::from(size[0]) / f64::from(w), f64::from(size[1]) / f64::from(h)];
    // The widest kernel reaches less than six output pixels when it shrinks and four source pixels when it doesn't.
    let reach = |axis: usize, len: i32| match repeat[axis] {
        TileRepeat::Off => 0,
        _ if k[axis] == 1.0 => 0,
        _ => ((6.0 / k[axis].min(1.0)).ceil() + 4.0).min(2.0 * f64::from(len)).min(f64::from(1 << 20)) as i32,
    };
    let pad = [reach(0, w), reach(1, h)];
    let padded = padded(src, rect, pad, repeat)?;
    let around = Rect::new(-pad[0], -pad[1], w + pad[0], h + pad[1]);
    let filter = match interp {
        Interp::BicubicSmoother => Some(crate::scale_axes::Filter::Smoother),
        Interp::BicubicSharper => Some(crate::scale_axes::Filter::Sharper),
        Interp::BicubicAutomatic => Some(crate::scale_axes::Filter::Automatic),
        _ => None,
    };
    let place = [k[0], k[1], -f64::from(pad[0]) * k[0], -f64::from(pad[1]) * k[1]];
    // It declines very thin and very large images, which the general path draws.
    if let Some(done) = filter.and_then(|filter| crate::scale_axes::scale(&padded, around, place, filter, &Interrupt::NONE)) {
        return Ok(done);
    }
    let h = Homography([k[0], 0.0, 0.0, 0.0, k[1], 0.0, 0.0, 0.0, 1.0]);
    warp_surface_in_canvas_clipped(&padded, around, &h, interp, around, Rect::new(0, 0, size[0], size[1]))
}

/// `r` in bands of whole rows, so a large image is never held as `f32` at once.
fn bands(r: Rect) -> impl Iterator<Item = Rect> {
    (r.y0..r.y1).step_by(256).map(move |y| Rect::new(r.x0, y, r.x1, y.saturating_add(256).min(r.y1)))
}

/// `rect` of `src` with its corner at the origin and `pad` more pixels on each side, continued as `repeat` says.
fn padded(src: &Surface, rect: Rect, pad: [i32; 2], repeat: Repeat) -> Result<Surface, AllocationError> {
    let (w, h) = (rect.width() as i32, rect.height() as i32);
    let mut out = Surface::new(src.format());
    for band in bands(Rect::new(-pad[0], -pad[1], w + pad[0], h + pad[1])) {
        let cols = Runs::new(repeat[0], band.x0..band.x1, w);
        let rows = Runs::new(repeat[1], band.y0..band.y1, h);
        out.try_write_region(band, &gather(src, [rect.x0, rect.y0], &cols, &rows)?)?;
    }
    Ok(out)
}

/// A stretch of the repetition as runs of neighbouring source samples.
struct Runs {
    /// Position in the stretch, source range, and whether the range is read backwards.
    runs: Vec<(usize, std::ops::Range<i32>, bool)>,
    len: usize,
}

impl Runs {
    fn new(repeat: TileRepeat, range: std::ops::Range<i32>, size: i32) -> Self {
        let mut runs = Vec::new();
        let len = range.len();
        let (from, end) = (i64::from(range.start), i64::from(range.end));
        let mut i = from;
        while i < end {
            let start = i.div_euclid(i64::from(size)) * i64::from(size);
            let next = (start + i64::from(size)).min(end);
            if let (Some(a), Some(b)) = (repeat.wrap(i, i64::from(size)), repeat.wrap(next - 1, i64::from(size))) {
                runs.push(((i - from) as usize, a.min(b) as i32..a.max(b) as i32 + 1, a > b || (a == b && repeat == TileRepeat::Mirror)));
            }
            i = next;
        }
        Self { runs, len }
    }
}

/// The samples of `src` (whose image starts at `origin`) that `cols` and `rows` name; zero past an axis that doesn't
/// repeat.
fn gather(src: &Surface, origin: [i32; 2], cols: &Runs, rows: &Runs) -> Result<Vec<f32>, AllocationError> {
    let n = src.channels();
    let len = cols.len.checked_mul(rows.len).and_then(|p| p.checked_mul(n)).ok_or(AllocationError::SizeOverflow)?;
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_| AllocationError::NotEnoughMemory { bytes: len.saturating_mul(size_of::<f32>()) })?;
    out.resize(len, 0.0f32);
    for (y, sy, up) in &rows.runs {
        for (x, sx, back) in &cols.runs {
            let from = Rect::new(origin[0] + sx.start, origin[1] + sy.start, origin[0] + sx.end, origin[1] + sy.end);
            let px = src.try_read_region(from)?;
            let line = sx.len() * n;
            for (j, row) in px.chunks_exact(line).enumerate() {
                let j = if *up { sy.len() - 1 - j } else { j };
                let at = ((y + j) * cols.len + x) * n;
                let Some(dst) = out.get_mut(at..at + line) else { continue };
                if *back {
                    for (d, s) in dst.chunks_exact_mut(n).zip(row.chunks_exact(n).rev()) {
                        d.copy_from_slice(s);
                    }
                } else {
                    dst.copy_from_slice(row);
                }
            }
        }
    }
    Ok(out)
}

/// [`Pixels::Copies`] of the resampled copy `one`.
fn copies(one: &Surface, size: [i32; 2], flip: [bool; 2], across: TileRepeat) -> Result<Pixels, AllocationError> {
    let (w, h) = (size[0] as usize, size[1] as usize);
    let bpp = one.format().bytes_per_pixel();
    let px = one.try_to_interleaved(Rect::new(0, 0, size[0], size[1]))?;
    let row = usize::try_from(stored_row(w as u64, across)).map_err(|_| AllocationError::SizeOverflow)?;
    let len = row.checked_mul(h).and_then(|p| p.checked_mul(bpp)).ok_or(AllocationError::SizeOverflow)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| AllocationError::NotEnoughMemory { bytes: len })?;
    for y in 0..h {
        let from = if flip[1] { h - 1 - y } else { y } * w * bpp;
        let line = px.get(from..from + w * bpp).unwrap_or(&[]);
        for k in 0..row / w {
            // Mirroring a copy the placement already mirrors shows the source as it is.
            if flip[0] != (across == TileRepeat::Mirror && k % 2 == 1) {
                line.chunks_exact(bpp).rev().for_each(|p| bytes.extend_from_slice(p));
            } else {
                bytes.extend_from_slice(line);
            }
        }
    }
    Ok(Pixels::Copies { bytes, size: [w, h], row })
}

/// The tiling of `rect`, placed by `t`, over `area`. `prepared` must come from [`prepare`] with this `rect` and the
/// [`plan`] of `t`; any whole-pixel move of `t` has the same plan.
pub fn fill(prepared: &Prepared, rect: Rect, t: &Affine, area: Rect) -> Result<Surface, AllocationError> {
    let mut out = Surface::new(prepared.format);
    if area.is_empty() || rect.is_empty() {
        return Ok(out);
    }
    match &prepared.pixels {
        Pixels::Copies { bytes, size, row } => {
            let Some((at, _)) = whole_box(rect, t) else { return Ok(out) };
            fill_copies(&mut out, prepared.repeat, bytes, *size, *row, at, area)?;
        }
        Pixels::Sampled { image, size, interp, snap } => {
            let t = if *snap { snapped(rect, t) } else { *t };
            // From the prepared image's pixels, which start at the origin, to the document.
            let k = [f64::from(rect.width()) / f64::from(size[0]), f64::from(rect.height()) / f64::from(size[1])];
            let to_source = Affine { m: [k[0], 0.0, 0.0, k[1], f64::from(rect.x0), f64::from(rect.y0)] };
            let Some(inv) = t.mul(&to_source).inverse().filter(|i| i.m.iter().all(|v| v.is_finite())) else { return Ok(out) };
            let sampler = Sampler { image, size: *size, interp: *interp, repeat: prepared.repeat, inv, format: prepared.format };
            match prepared.format.channels() {
                2 => sampler.fill::<2>(&mut out, area)?,
                4 => sampler.fill::<4>(&mut out, area)?,
                5 => sampler.fill::<5>(&mut out, area)?,
                _ => return Ok(out),
            }
        }
    }
    out.prune();
    Ok(out)
}

/// [`plan`], [`prepare`] and [`fill`] in one, for a single drawing.
pub fn tile(src: &Surface, rect: Rect, t: &Affine, repeat: Repeat, interp: Interp, area: Rect) -> Result<Surface, AllocationError> {
    match plan(rect, t, repeat, interp, u64::from(area.width()) * u64::from(area.height())) {
        Some(plan) => fill(&prepare(src, rect, plan, repeat, interp)?, rect, t, area),
        None => Ok(Surface::new(src.format())),
    }
}

fn fill_copies(out: &mut Surface, repeat: Repeat, bytes: &[u8], [w, h]: [usize; 2], row: usize, at: Rect, area: Rect) -> Result<(), AllocationError> {
    let bpp = out.format().bytes_per_pixel();
    // An axis that doesn't repeat covers the object's own box only.
    let area = Rect::new(
        if repeat[0] == TileRepeat::Off { area.x0.max(at.x0) } else { area.x0 },
        if repeat[1] == TileRepeat::Off { area.y0.max(at.y0) } else { area.y0 },
        if repeat[0] == TileRepeat::Off { area.x1.min(at.x1) } else { area.x1 },
        if repeat[1] == TileRepeat::Off { area.y1.min(at.y1) } else { area.y1 },
    );
    if area.is_empty() {
        return Ok(());
    }
    let coords: Vec<_> = area.tiles().collect();
    let blank = &*out;
    let tiles = crate::par::map(coords.len(), coords.len() > 1, |i| {
        let tc = coords[i];
        let (whole, r) = (tc.rect(), tc.rect().intersect(&area));
        let tile = blank.try_filled_tile(|data| {
            let stride = whole.width() as usize * bpp;
            for y in r.y0..r.y1 {
                let Some(sy) = repeat[1].wrap(i64::from(y) - i64::from(at.y0), h as i64) else { continue };
                let line = sy as usize * row * bpp;
                let Some(line) = bytes.get(line..line + row * bpp) else { continue };
                let from = (y - whole.y0) as usize * stride + (r.x0 - whole.x0) as usize * bpp;
                let Some(mut dst) = data.get_mut(from..from + r.width() as usize * bpp) else { continue };
                let mut x = (i64::from(r.x0) - i64::from(at.x0)).rem_euclid(row as i64) as usize * bpp;
                while !dst.is_empty() {
                    let run = dst.len().min(line.len() - x);
                    let (head, rest) = dst.split_at_mut(run);
                    head.copy_from_slice(&line[x..x + run]);
                    (dst, x) = (rest, 0);
                }
            }
        })?;
        Ok((tc, tile))
    });
    debug_assert!(w <= row);
    out.put_tiles(tiles.into_iter().collect::<Result<Vec<_>, AllocationError>>()?);
    Ok(())
}

/// Draws [`Pixels::Sampled`].
struct Sampler<'a> {
    image: &'a Image,
    size: [i32; 2],
    interp: Interp,
    repeat: Repeat,
    /// Document to image pixels.
    inv: Affine,
    format: PixelFormat,
}

/// The samples around one output tile: `px` in rows of `width` pixels, and for each position from `from` on, along x and
/// y, the column and row that show it.
struct Window<'a> {
    px: std::borrow::Cow<'a, [f32]>,
    width: usize,
    from: [i64; 2],
    index: [Vec<u32>; 2],
}

impl Sampler<'_> {
    fn fill<const N: usize>(&self, out: &mut Surface, area: Rect) -> Result<(), AllocationError> {
        let rects: Vec<Rect> = area.tiles().map(|tc| tc.rect().intersect(&area)).filter(|r| !r.is_empty()).collect();
        for batch in rects.chunks(BATCH) {
            let done = crate::par::map(batch.len(), batch.len() > 1, |i| self.tile::<N>(batch[i]).map(|px| (batch[i], px)));
            let done = done.into_iter().collect::<Result<Vec<_>, _>>()?;
            let regions: Vec<(Rect, &[f32])> = done.iter().filter_map(|(r, px)| Some((*r, px.as_deref()?))).collect();
            out.write_regions_par(&regions);
        }
        Ok(())
    }

    /// The image position the document point shows.
    fn at(&self, x: f64, y: f64) -> [f64; 2] {
        let [a, b, c, d, e, f] = self.inv.m;
        [a * x + c * y + e, b * x + d * y + f]
    }

    /// Straight samples of `r`, or `None` where the tiling doesn't reach.
    fn tile<const N: usize>(&self, r: Rect) -> Result<Option<Vec<f32>>, AllocationError> {
        let corners = [(r.x0, r.y0), (r.x1, r.y0), (r.x0, r.y1), (r.x1, r.y1)].map(|(x, y)| self.at(f64::from(x), f64::from(y)));
        let mut spans = [(0.0, 0.0); 2];
        for (axis, span) in spans.iter_mut().enumerate() {
            let lo = corners.iter().map(|c| c[axis]).fold(f64::INFINITY, f64::min);
            let hi = corners.iter().map(|c| c[axis]).fold(f64::NEG_INFINITY, f64::max);
            // Far enough that positions no longer resolve a pixel: nothing sensible to draw.
            if !(lo.abs() < 1e12 && hi.abs() < 1e12) {
                return Ok(None);
            }
            if self.repeat[axis] == TileRepeat::Off && (hi < -1.0 || lo > f64::from(self.size[axis]) + 1.0) {
                return Ok(None);
            }
            *span = (lo, hi);
        }
        let len = r.width() as usize * r.height() as usize * N;
        let mut out = Vec::new();
        out.try_reserve_exact(len).map_err(|_| AllocationError::NotEnoughMemory { bytes: len * size_of::<f32>() })?;
        out.resize(len, 0.0f32);
        if self.interp == Interp::Nearest || spans.iter().any(|(lo, hi)| hi - lo > SPAN) {
            self.nearest::<N>(r, &mut out);
        } else {
            let window = self.window::<N>(spans)?;
            self.smooth::<N>(r, &window, &mut out);
        }
        Ok(Some(out))
    }

    fn nearest<const N: usize>(&self, r: Rect, out: &mut [f32]) {
        let [w, h] = self.size.map(i64::from);
        for (y, row) in (r.y0..r.y1).zip(out.chunks_exact_mut(r.width() as usize * N)) {
            for (x, dst) in (r.x0..r.x1).zip(row.as_chunks_mut::<N>().0) {
                let [u, v] = self.at(f64::from(x) + 0.5, f64::from(y) + 0.5);
                let (Some(u), Some(v)) = (self.repeat[0].wrap(u.floor() as i64, w), self.repeat[1].wrap(v.floor() as i64, h)) else { continue };
                match self.image {
                    Image::Shared(px) => {
                        if let Some(p) = px.get((v * w + u) as usize * N..).and_then(|p| p.first_chunk::<N>()) {
                            *dst = straight(*p);
                        }
                    }
                    Image::Large(s) => s.read_pixel(u as i32, v as i32, dst),
                }
            }
        }
    }

    /// The samples the bicubic kernel reads for image positions within `spans`. Past an axis that doesn't repeat they
    /// continue its edge.
    fn window<const N: usize>(&self, spans: [(f64, f64); 2]) -> Result<Window<'_>, AllocationError> {
        let mut from = [0i64; 2];
        let mut index = [Vec::new(), Vec::new()];
        for axis in 0..2 {
            let (lo, hi) = (spans[axis].0.floor() as i64 - 3, spans[axis].1.ceil() as i64 + 3);
            let len = i64::from(self.size[axis]);
            from[axis] = lo;
            index[axis] = (lo..=hi).map(|i| self.repeat[axis].wrap(i, len).unwrap_or(i.clamp(0, len - 1)) as u32).collect();
        }
        match self.image {
            Image::Shared(px) => Ok(Window { px: px.as_slice().into(), width: self.size[0] as usize, from, index }),
            Image::Large(s) => {
                // Only the part of the image these positions show.
                let range = |v: &[u32]| v.iter().copied().min().unwrap_or(0) as i32..v.iter().copied().max().unwrap_or(0) as i32 + 1;
                let (cols, rows) = (range(&index[0]), range(&index[1]));
                let seam = cols.len() > 2 * index[0].len() || rows.len() > 2 * index[1].len();
                if !seam {
                    let mut px = s.try_read_region(Rect::new(cols.start, rows.start, cols.end, rows.end))?;
                    premultiply(&mut px, N);
                    index[0].iter_mut().for_each(|i| *i -= cols.start as u32);
                    index[1].iter_mut().for_each(|i| *i -= rows.start as u32);
                    return Ok(Window { px: px.into(), width: cols.len(), from, index });
                }
                // A seam crosses the tile, so the positions show two far ends of the image: read just those.
                let runs = |axis: usize| {
                    // Whole periods don't change what shows and keep a far position countable.
                    let period = 2 * i64::from(self.size[axis]);
                    let start = if self.repeat[axis] == TileRepeat::Off { from[axis] } else { from[axis].rem_euclid(period) } as i32;
                    Runs::new(self.repeat[axis], start..start.saturating_add(index[axis].len() as i32), self.size[axis])
                };
                let (cols, rows) = (runs(0), runs(1));
                let mut px = gather(s, [0, 0], &cols, &rows)?;
                premultiply(&mut px, N);
                // Each position has its own column and row now; an axis that doesn't repeat keeps showing its edge.
                let own = |axis: usize| {
                    let (start, len) = (from[axis], i64::from(self.size[axis]));
                    let last = index[axis].len() as i64 - 1;
                    (0..=last)
                        .map(|i| if self.repeat[axis] == TileRepeat::Off { ((start + i).clamp(0, len - 1) - start).clamp(0, last) } else { i } as u32)
                        .collect()
                };
                let index = [own(0), own(1)];
                Ok(Window { px: px.into(), width: cols.len, from, index })
            }
        }
    }

    fn smooth<const N: usize>(&self, r: Rect, window: &Window<'_>, out: &mut [f32]) {
        let bilinear = self.interp == Interp::Bilinear;
        let clip = self.format.sample != photocraft_color::SampleType::F32;
        let ends = self.repeat.contains(&TileRepeat::Off);
        // How much of a pixel an axis that doesn't repeat covers: its distance to the edge, in output pixels.
        let [a, b, c, d, ..] = self.inv.m;
        let per_pixel = [a.hypot(c).max(1e-12), b.hypot(d).max(1e-12)];
        let coverage = |axis: usize, p: f64| {
            if self.repeat[axis] != TileRepeat::Off {
                return 1.0;
            }
            let near = p.min(f64::from(self.size[axis]) - p) / per_pixel[axis];
            (near + 0.5).clamp(0.0, 1.0) as f32
        };
        for (y, row) in (r.y0..r.y1).zip(out.chunks_exact_mut(r.width() as usize * N)) {
            for (x, dst) in (r.x0..r.x1).zip(row.as_chunks_mut::<N>().0) {
                let [u, v] = self.at(f64::from(x) + 0.5, f64::from(y) + 0.5);
                let cover = if ends { coverage(0, u) * coverage(1, v) } else { 1.0 };
                if cover <= 0.0 {
                    continue;
                }
                let ((iu, fu), (iv, fv)) = (split(u - 0.5), split(v - 0.5));
                let (i, j) = ((iu - 1 - window.from[0]) as usize, (iv - 1 - window.from[1]) as usize);
                let (Some(cols), Some(rows)) =
                    (window.index[0].get(i..).and_then(|c| c.first_chunk::<4>()), window.index[1].get(j..).and_then(|c| c.first_chunk::<4>()))
                else {
                    continue;
                };
                let sum = if bilinear { window.bilinear::<N>(cols, rows, fu as f32, fv as f32) } else { window.bicubic::<N>(cols, rows, fu, fv) };
                let mut p = straight(sum);
                if let Some((alpha, colour)) = p.split_last_mut() {
                    *alpha = alpha.clamp(0.0, 1.0) * cover;
                    // The kernel overshoots next to hard edges; whole-number depths hold 0 to 1.
                    if clip {
                        colour.iter_mut().for_each(|v| *v = v.clamp(0.0, 1.0));
                    }
                }
                *dst = p;
            }
        }
    }
}

/// `v` as its whole part, rounded down, and the rest. Without the library call `f64::floor` is where the target has no
/// instruction for it; positions are far inside the `i64` range ([`Sampler::tile`]).
#[inline(always)]
fn split(v: f64) -> (i64, f64) {
    let i = v as i64;
    let i = i - i64::from((i as f64) > v);
    (i, v - i as f64)
}

impl Window<'_> {
    #[inline(always)]
    fn at<const N: usize>(&self, col: u32, row: u32) -> [f32; N] {
        let at = (row as usize * self.width + col as usize) * N;
        self.px.get(at..).and_then(|p| p.first_chunk::<N>()).copied().unwrap_or([0.0; N])
    }

    /// The middle two of the four samples along each axis.
    #[inline(always)]
    fn bilinear<const N: usize>(&self, cols: &[u32; 4], rows: &[u32; 4], fu: f32, fv: f32) -> [f32; N] {
        let ([_, x0, x1, _], [_, y0, y1, _]) = (*cols, *rows);
        let (a, b, c, d) = (self.at::<N>(x0, y0), self.at::<N>(x1, y0), self.at::<N>(x0, y1), self.at::<N>(x1, y1));
        std::array::from_fn(|k| {
            let (top, bottom) = (a[k] + (b[k] - a[k]) * fu, c[k] + (d[k] - c[k]) * fu);
            top + (bottom - top) * fv
        })
    }

    #[inline(always)]
    fn bicubic<const N: usize>(&self, cols: &[u32; 4], rows: &[u32; 4], fu: f64, fv: f64) -> [f32; N] {
        let (wx, wy) = (bicubic(fu).map(|w| w as f32), bicubic(fv).map(|w| w as f32));
        let mut sum = [0.0f32; N];
        for (&row, wy) in rows.iter().zip(wy) {
            let mut line = [0.0f32; N];
            for (&col, wx) in cols.iter().zip(wx) {
                let p = self.at::<N>(col, row);
                for (s, v) in line.iter_mut().zip(p) {
                    *s += v * wx;
                }
            }
            for (s, v) in sum.iter_mut().zip(line) {
                *s += v * wy;
            }
        }
        sum
    }
}

/// A premultiplied pixel with its colour divided out again.
fn straight<const N: usize>(mut p: [f32; N]) -> [f32; N] {
    if let Some((alpha, colour)) = p.split_last_mut() {
        if *alpha > 1e-6 {
            colour.iter_mut().for_each(|v| *v /= *alpha);
        } else {
            colour.fill(0.0);
            *alpha = 0.0;
        }
    }
    p
}

#[cfg(test)]
#[path = "smart_tile_tests.rs"]
mod tests;
