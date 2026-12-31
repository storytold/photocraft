//! Bounded alpha-weighted averaging and Photoshop's coverage-preserving Average.
pub use crate::coverage::Error;
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface, from_rgba_into, to_rgba};

/// Accumulation order and F32 products preserve the original Raster Average policy.
#[derive(Default)]
pub struct Mean {
    sum: [f64; 3],
    weight: f64,
    alpha: f64,
    count: f64,
}
impl Mean {
    /// Accumulate the native selection/alpha-weighted color mean while preserving the established multiplication
    /// order.
    pub fn push(&mut self, p: [f32; 4], coverage: f32) {
        let weight = f64::from(p[3] * coverage);
        for (sum, value) in self.sum.iter_mut().zip(p) {
            *sum += f64::from(value) * weight;
        }
        self.weight += weight;
        self.alpha += f64::from(p[3] * coverage);
        self.count += f64::from(coverage);
    }
    /// Photoshop Average weights straight colors by selection, including hidden RGB, without changing coverage.
    fn push_colour(&mut self, p: [f32; 4], coverage: f32) {
        self.push_colour_weighted(p, f64::from(coverage));
    }
    /// [`Self::push_colour`] with a weight that may stand for many pixels at once.
    fn push_colour_weighted(&mut self, p: [f32; 4], weight: f64) {
        for (sum, value) in self.sum.iter_mut().zip(p) {
            *sum += f64::from(value) * weight;
        }
        self.weight += weight;
        self.count += weight;
        self.alpha += f64::from(p[3]) * weight;
    }
    /// Return the normalized mean only when positive alpha weight exists, keeping the native average-alpha policy.
    pub fn rgba(&self) -> Option<[f32; 4]> {
        (self.weight > 0.).then(|| {
            [
                (self.sum[0] / self.weight) as f32,
                (self.sum[1] / self.weight) as f32,
                (self.sum[2] / self.weight) as f32,
                (self.alpha / self.count.max(1e-9)) as f32,
            ]
        })
    }
}

/// The mean of a CMYK or Lab surface's own colour channels (#30049): coverage-weighted like [`Mean::push_colour`], with no
/// conversion to RGB in between.
#[derive(Default)]
struct NativeMean {
    sum: [f64; 4],
    weight: f64,
}
impl NativeMean {
    fn push(&mut self, colour: [f32; 4], coverage: f32) {
        self.push_weighted(colour, f64::from(coverage));
    }
    /// [`Self::push`] with a weight that may stand for many pixels at once.
    fn push_weighted(&mut self, colour: [f32; 4], weight: f64) {
        for (sum, value) in self.sum.iter_mut().zip(colour) {
            *sum += f64::from(value) * weight;
        }
        self.weight += weight;
    }
    fn mean(&self) -> Option<[f32; 4]> {
        (self.weight > 0.).then(|| self.sum.map(|sum| (sum / self.weight) as f32))
    }
}

/// White as the stored colour channels of `mode`, for an empty Lab pixel (L 100 with neutral a and b, which are stored
/// offset, so a stored 0 is not neutral). The fourth channel is unused for Lab.
fn native_white(mode: photocraft_color::ColorMode) -> [f32; 4] {
    match mode {
        photocraft_color::ColorMode::Lab => [1., 128. / 255., 128. / 255., 0.],
        _ => [0.; 4],
    }
}

/// Whether `pixel` is empty (#30041): it has alpha, its alpha is 0 and it stores nothing but the surface's default. Average
/// counts such a pixel as white and leaves it as it is; a transparent pixel that stores a colour counts with that colour.
fn is_empty(format: &photocraft_color::PixelFormat, pixel: &[f32], default: &[f32]) -> bool {
    format.alpha && pixel.last() == Some(&0.) && pixel == default
}

/// Translate interruption into the shared checked native-filter cancellation error.
fn check(ctl: &Interrupt) -> Result<(), Error> {
    ctl.check().map_err(|_| Error::Cancelled)
}

/// Selection coverage saturates like the ordinary filter path; nonfinite masks remain invalid.
fn selection_coverage(selection: Option<&Surface>, x: i32, y: i32) -> Result<f32, Error> {
    let coverage = selection.map_or(1., |surface| surface.sample_channel(x, y, 0));
    if !coverage.is_finite() {
        return Err(Error::NonFiniteSample);
    }
    Ok(coverage.clamp(0., 1.))
}
/// Average a bounded native area using fallible row storage and publish only finite, uncancelled selection-mixed
/// output.
pub fn apply_with(surface: &Surface, area: Rect, bounds: Rect, selection: Option<&Surface>, ctl: &Interrupt) -> Result<Surface, Error> {
    apply_policy(surface, area, bounds, selection, ctl, Policy::Plain)
}

/// Photoshop Average edits straight colors with selection weights while preserving every native alpha sample.
pub fn apply_preserving_alpha_with(surface: &Surface, area: Rect, bounds: Rect, selection: Option<&Surface>, ctl: &Interrupt) -> Result<Surface, Error> {
    apply_policy(surface, area, bounds, selection, ctl, Policy::PreserveAlpha)
}

/// [`apply_preserving_alpha_with`] for a layer's own pixels: a CMYK or Lab layer takes the mean of its own colour channels
/// (#30049), not of their RGB conversion. A Smart Object's render keeps [`apply_preserving_alpha_with`].
pub fn apply_native_preserving_alpha_with(surface: &Surface, area: Rect, bounds: Rect, selection: Option<&Surface>, ctl: &Interrupt) -> Result<Surface, Error> {
    apply_policy(surface, area, bounds, selection, ctl, Policy::PreserveAlphaNative)
}

/// [`apply_native_preserving_alpha_with`] for a whole layer with transparency (#30041): every empty pixel of `outer` (the
/// canvas or the selection's rectangle) counts as white in the mean and stays empty, inside `area` and outside it. Only
/// `area`, which holds the layer's content, is read and written; the empty pixels of `outer` around it are counted
/// without being read, so `outer` may be larger than the area limit.
pub fn apply_layer_preserving_alpha_with(
    surface: &Surface,
    area: Rect,
    outer: Rect,
    bounds: Rect,
    selection: Option<&Surface>,
    ctl: &Interrupt,
) -> Result<Surface, Error> {
    apply_policy_in(surface, area, Some(outer), bounds, selection, ctl, Policy::Layer)
}

/// What Average keeps and where it takes its mean.
#[derive(Clone, Copy, PartialEq)]
enum Policy {
    /// Alpha-weighted mean of the RGB conversion, alpha replaced by its mean.
    Plain,
    /// Mean of the RGB conversion by selection coverage; every alpha kept.
    PreserveAlpha,
    /// As `PreserveAlpha`, but a CMYK or Lab surface is averaged in its own colour channels.
    PreserveAlphaNative,
    /// As `PreserveAlphaNative`, and every empty pixel counts as white and is left empty (#30041).
    Layer,
}

/// Preserve the upstream optional dispatcher contract while using bounded checked publication.
pub(crate) fn apply(surface: &Surface, area: Rect, selection: Option<&Surface>, ctl: &Interrupt) -> Option<Surface> {
    apply_preserving_alpha_with(surface, area, area, selection, ctl).ok()
}

/// Both averaging policies share finite-sample checks, output admission and cancellable row scratch.
fn apply_policy(surface: &Surface, area: Rect, bounds: Rect, selection: Option<&Surface>, ctl: &Interrupt, policy: Policy) -> Result<Surface, Error> {
    apply_policy_in(surface, area, None, bounds, selection, ctl, policy)
}

/// [`apply_policy`] with, for [`Policy::Layer`], the rectangle `outer` around `area` whose empty pixels also count.
fn apply_policy_in(
    surface: &Surface,
    area: Rect,
    outer: Option<Rect>,
    bounds: Rect,
    selection: Option<&Surface>,
    ctl: &Interrupt,
    policy: Policy,
) -> Result<Surface, Error> {
    let preserve_alpha = policy != Policy::Plain;
    let layer = policy == Policy::Layer;
    check(ctl)?;
    let outer = outer.filter(|_| layer).map(|outer| outer.intersect(&bounds));
    let area = outer.map_or(area, |outer| area.intersect(&outer)).intersect(&bounds);
    // Without stored pixels in the area there is nothing to write: the empty pixels of `outer` stay empty.
    if area.is_empty() {
        return Ok(surface.clone());
    }
    let w = area.width() as usize;
    let h = area.height() as usize;
    if w.checked_mul(h).is_none_or(|n| n > crate::coverage::MAX_PIXELS) {
        return Err(Error::InvalidGeometry);
    }
    let tile = i64::from(photocraft_geom::TILE_SIZE);
    let axes = |a: i32, b: i32| -> Result<usize, Error> {
        usize::try_from((i64::from(b) - 1).div_euclid(tile) - i64::from(a).div_euclid(tile) + 1).map_err(|_| Error::WorkspaceLimit)
    };
    let bytes = axes(area.x0, area.x1)?
        .checked_mul(axes(area.y0, area.y1)?)
        .and_then(|n| n.checked_mul((tile * tile) as usize * surface.format().bytes_per_pixel() + 128))
        .and_then(|n| n.checked_add(w * (surface.channels() + 4) * 4))
        .and_then(|n| n.checked_add(surface.tile_count().checked_mul(128)?))
        .ok_or(Error::WorkspaceLimit)?;
    if bytes > crate::coverage::MAX_WORKSPACE_BYTES {
        return Err(Error::WorkspaceLimit);
    }
    let n = surface.channels();
    if n == 0 || n > 5 {
        return Err(Error::InvalidGeometry);
    }
    let mut row = Vec::new();
    row.try_reserve_exact(w * n).map_err(|_| Error::Allocation)?;
    let mut mean = Mean::default();
    // On a layer's own pixels CMYK and Lab are averaged in their own channels; every other case keeps the mean of the RGB.
    let mode = surface.format().mode;
    let native =
        matches!(policy, Policy::PreserveAlphaNative | Policy::Layer) && matches!(mode, photocraft_color::ColorMode::Cmyk | photocraft_color::ColorMode::Lab);
    let colours = mode.color_channels().min(4);
    let default = surface.default_pixel();
    let white = native_white(mode);
    let mut native_mean = NativeMean::default();
    let mut native_selected = NativeMean::default();
    // The pixels that are at least half selected, each with full weight: the soft edge of a selection fades the
    // colour and does not choose it (#30048).
    let mut selected = Mean::default();
    for y in area.y0..area.y1 {
        check(ctl)?;
        surface.read_region_into(Rect::new(area.x0, y, area.x1, y + 1), &mut row);
        for (x, pixel) in (area.x0..area.x1).zip(row.chunks_exact(n)) {
            if native {
                let k = selection_coverage(selection, x, y)?;
                if pixel.iter().any(|v| !v.is_finite()) {
                    return Err(Error::NonFiniteSample);
                }
                // An empty Lab pixel counts as white, not as the stored zeros. A CMYK pixel keeps its stored inks, which a
                // default with no alpha may hold.
                let empty = mode == photocraft_color::ColorMode::Lab && is_empty(&surface.format(), pixel, &default);
                let mut colour = white;
                if !empty {
                    colour[..colours].copy_from_slice(pixel.get(..colours).ok_or(Error::InvalidGeometry)?);
                }
                native_mean.push(colour, k);
                if k >= 0.5 {
                    native_selected.push(colour, 1.);
                }
                continue;
            }
            let mut p = to_rgba(&surface.format(), pixel);
            let k = selection_coverage(selection, x, y)?;
            if p.into_iter().any(|v| !v.is_finite()) {
                return Err(Error::NonFiniteSample);
            }
            if preserve_alpha {
                if layer && is_empty(&surface.format(), pixel, &default) {
                    p = [1., 1., 1., p[3]];
                }
                mean.push_colour(p, k);
                if k >= 0.5 {
                    selected.push_colour(p, 1.);
                }
            } else {
                mean.push(p, k);
            }
        }
    }
    // The empty pixels of `outer` around the area count as white too, without being read.
    if let Some(outer) = outer {
        let (all, half) = outside_weights(outer, area, selection, ctl)?;
        if native {
            native_mean.push_weighted(white, all);
            native_selected.push_weighted(white, half);
        } else {
            mean.push_colour_weighted([1., 1., 1., 0.], all);
            selected.push_colour_weighted([1., 1., 1., 0.], half);
        }
    }
    if native {
        let empty_default = layer.then_some(default.as_slice());
        return average_native(surface, area, selection, ctl, native_selected.mean().or_else(|| native_mean.mean()), colours, empty_default);
    }
    let Some(avg) = selected.rgba().or_else(|| mean.rgba()) else { return Ok(surface.clone()) };
    if avg.into_iter().any(|v| !v.is_finite()) {
        return Err(Error::NonFiniteSample);
    }
    let mut out = surface.clone();
    for y in area.y0..area.y1 {
        check(ctl)?;
        surface.read_region_into(Rect::new(area.x0, y, area.x1, y + 1), &mut row);
        for (x, dst) in (area.x0..area.x1).zip(row.chunks_exact_mut(n)) {
            let k = selection_coverage(selection, x, y)?;
            if k == 0. || (layer && is_empty(&surface.format(), dst, &default)) {
                continue;
            }
            let original_alpha = dst.last().copied();
            let p = to_rgba(&surface.format(), dst);
            let mut target = avg;
            if preserve_alpha {
                target[3] = p[3];
            }
            let mut mixed = p;
            if !preserve_alpha && surface.format().alpha && p[3] != avg[3] {
                let before = f64::from(p[3]) * (1. - f64::from(k));
                let after = f64::from(avg[3]) * f64::from(k);
                let alpha = before + after;
                for c in 0..3 {
                    mixed[c] = if alpha > 0. { ((f64::from(p[c]) * before + f64::from(avg[c]) * after) / alpha) as f32 } else { 0. };
                }
                mixed[3] = alpha as f32;
                if mixed.iter().any(|value| !value.is_finite()) {
                    return Err(Error::NonFiniteSample);
                }
                from_rgba_into(&surface.format(), mixed, dst);
                if dst.iter().any(|v| !v.is_finite()) {
                    return Err(Error::NonFiniteSample);
                }
                continue;
            }
            for (v, (a, b)) in mixed.iter_mut().zip(p.into_iter().zip(target)) {
                *v = a + (b - a) * k;
                if !v.is_finite() {
                    let precise = f64::from(a) + (f64::from(b) - f64::from(a)) * f64::from(k);
                    if !precise.is_finite() || precise.abs() > f64::from(f32::MAX) {
                        return Err(Error::NonFiniteSample);
                    }
                    *v = precise as f32;
                }
            }
            from_rgba_into(&surface.format(), mixed, dst);
            if preserve_alpha
                && surface.format().alpha
                && let Some(alpha) = dst.last_mut()
            {
                *alpha = original_alpha.unwrap_or(p[3]);
            }
            if dst.iter().any(|v| !v.is_finite()) {
                return Err(Error::NonFiniteSample);
            }
        }
        out.try_write_region(Rect::new(area.x0, y, area.x1, y + 1), &row).map_err(|_| Error::Allocation)?;
    }
    check(ctl)?;
    out.prune();
    Ok(out)
}

/// The selection-weighted count of the pixels of `outer` outside `area` (which lies inside `outer`), and how many of them
/// are at least half selected. Without a selection every one counts fully.
fn outside_weights(outer: Rect, area: Rect, selection: Option<&Surface>, ctl: &Interrupt) -> Result<(f64, f64), Error> {
    let size = |r: Rect| f64::from(r.width()) * f64::from(r.height());
    let Some(selection) = selection else {
        let count = (size(outer) - size(area)).max(0.);
        return Ok((count, count));
    };
    let channels = selection.channels();
    if channels == 0 {
        return Err(Error::InvalidGeometry);
    }
    // Where the selection stores no tiles its coverage is its default: those pixels are counted by area, and only the
    // stored tiles are read, each replacing the default for its own pixels. A small selection (or a stored corner of
    // an inverted one) on a large canvas doesn't scan the whole canvas.
    let default = selection.default_pixel().first().copied().unwrap_or(0.);
    if !default.is_finite() {
        return Err(Error::NonFiniteSample);
    }
    let dk = f64::from(default.clamp(0., 1.));
    let dh = if dk >= 0.5 { 1. } else { 0. };
    let count = (size(outer) - size(area)).max(0.);
    // The stored pixels are counted and summed on their own and the default added for the rest at the end: a difference
    // from the default would round a tiny coverage away under a default of 1.
    let (mut stored, mut all, mut half) = (0f64, 0f64, 0f64);
    let mut row = Vec::new();
    row.try_reserve_exact(photocraft_geom::TILE_SIZE as usize * channels).map_err(|_| Error::Allocation)?;
    for (coord, _) in selection.tiles() {
        let tile = coord.rect().intersect(&outer);
        if tile.is_empty() {
            continue;
        }
        check(ctl)?;
        for y in tile.y0..tile.y1 {
            let spans =
                if (area.y0..area.y1).contains(&y) { [(tile.x0, area.x0.min(tile.x1)), (area.x1.max(tile.x0), tile.x1)] } else { [(tile.x0, tile.x1), (0, 0)] };
            for (start, end) in spans {
                if start >= end {
                    continue;
                }
                selection.read_region_into(Rect::new(start, y, end, y + 1), &mut row);
                for coverage in row.iter().step_by(channels) {
                    if !coverage.is_finite() {
                        return Err(Error::NonFiniteSample);
                    }
                    let k = f64::from(coverage.clamp(0., 1.));
                    stored += 1.;
                    all += k;
                    half += if k >= 0.5 { 1. } else { 0. };
                }
            }
        }
    }
    let unstored = (count - stored).max(0.);
    Ok((all + dk * unstored, half + dh * unstored))
}

/// Writes the native mean `avg` over the selected part of `area`, as the RGB path mixes its mean: by coverage, leaving
/// every alpha and every unselected pixel as stored. With `empty_default` (a whole layer, #30041) an empty pixel that
/// stores nothing but that default is left as it is too.
fn average_native(
    surface: &Surface,
    area: Rect,
    selection: Option<&Surface>,
    ctl: &Interrupt,
    avg: Option<[f32; 4]>,
    colours: usize,
    empty_default: Option<&[f32]>,
) -> Result<Surface, Error> {
    let Some(avg) = avg else { return Ok(surface.clone()) };
    if avg.into_iter().any(|v| !v.is_finite()) {
        return Err(Error::NonFiniteSample);
    }
    let n = surface.channels();
    let w = area.width() as usize;
    let mut row = Vec::new();
    row.try_reserve_exact(w * n).map_err(|_| Error::Allocation)?;
    let mut out = surface.clone();
    for y in area.y0..area.y1 {
        check(ctl)?;
        surface.read_region_into(Rect::new(area.x0, y, area.x1, y + 1), &mut row);
        for (x, dst) in (area.x0..area.x1).zip(row.chunks_exact_mut(n)) {
            let k = selection_coverage(selection, x, y)?;
            if k == 0. || empty_default.is_some_and(|default| is_empty(&surface.format(), dst, default)) {
                continue;
            }
            for (v, b) in dst.iter_mut().zip(avg).take(colours) {
                let a = *v;
                *v = if k >= 1. { b } else { a + (b - a) * k };
                if !v.is_finite() {
                    // The f32 difference overflowed; a blend of two finite samples is finite, so mix in f64.
                    let precise = f64::from(a) + (f64::from(b) - f64::from(a)) * f64::from(k);
                    if !precise.is_finite() || precise.abs() > f64::from(f32::MAX) {
                        return Err(Error::NonFiniteSample);
                    }
                    *v = precise as f32;
                }
            }
        }
        out.try_write_region(Rect::new(area.x0, y, area.x1, y + 1), &row).map_err(|_| Error::Allocation)?;
    }
    check(ctl)?;
    out.prune();
    Ok(out)
}

/// Adapt raw native float images to checked Average, preserving bounded identity fallback on rejected work.
#[cfg(test)]
pub(crate) fn run_image(src: &crate::image::Image, out: Rect, ctx: &crate::Ctx) -> Vec<f32> {
    run_image_policy(src, out, ctx, false)
}

/// The ordinary command's direct kernel shares the canvas-clipped mean and alpha-preserving policy.
pub(crate) fn kernel(src: &crate::image::Image, out: Rect, ctx: &crate::Ctx) -> Vec<f32> {
    run_image_policy(src, out, ctx, true)
}

/// Raw native images remain bounded and retain identity fallback on rejected work.
fn run_image_policy(src: &crate::image::Image, out: Rect, ctx: &crate::Ctx, preserve_alpha: bool) -> Vec<f32> {
    let format = photocraft_color::PixelFormat::new(ctx.mode, photocraft_color::SampleType::F32, ctx.alpha);
    let valid = [src.rect, out].into_iter().all(|r| (r.width() as usize).checked_mul(r.height() as usize).is_some_and(|n| n <= crate::coverage::MAX_PIXELS));
    if !valid
        || src.ch != format.channels()
        || (src.rect.width() as usize).checked_mul(src.rect.height() as usize).and_then(|n| n.checked_mul(src.ch)) != Some(src.data.len())
    {
        return Vec::new();
    }
    let tile = photocraft_geom::TILE_SIZE as u64;
    let tiles = |r: Rect| (u64::from(r.width()).div_ceil(tile) + 1) * (u64::from(r.height()).div_ceil(tile) + 1);
    if (tiles(src.rect) + tiles(out)).saturating_mul(tile * tile * format.bytes_per_pixel() as u64) > crate::coverage::MAX_WORKSPACE_BYTES as u64 {
        return Vec::new();
    }
    let mut surface = Surface::new(format);
    let identity = || -> Result<Vec<f32>, Error> {
        let count = (out.width() as usize).checked_mul(out.height() as usize).and_then(|n| n.checked_mul(src.ch)).ok_or(Error::WorkspaceLimit)?;
        let mut values = Vec::new();
        values.try_reserve_exact(count).map_err(|_| Error::Allocation)?;
        for y in out.y0..out.y1 {
            for x in out.x0..out.x1 {
                for c in 0..src.ch {
                    values.push(src.get(x, y, c));
                }
            }
        }
        Ok(values)
    };
    let mut run = || -> Result<Vec<f32>, Error> {
        let domain = src.rect.intersect(&ctx.bounds);
        surface.try_write_region(src.rect, &src.data).map_err(|_| Error::Allocation)?;
        // Average the complete supplied image, even when only one output tile is
        // requested. Unpopulated canvas pixels are not part of this image.
        apply_policy(&surface, domain, domain, None, &Interrupt::NONE, if preserve_alpha { Policy::PreserveAlpha } else { Policy::Plain })?
            .try_read_region(out)
            .map_err(|_| Error::Allocation)
    };
    run().unwrap_or_else(|_| identity().unwrap_or_default())
}

#[cfg(test)]
#[path = "average_native_channels_tests.rs"]
mod average_native_channels_tests;

#[cfg(test)]
#[path = "average_feathered_selection_tests.rs"]
mod average_feathered_selection_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{ColorMode, PixelFormat, SampleType};

    /// Canvas size and output tiling must not dilute a small offset image's color or alpha mean.
    #[test]
    fn raw_average_uses_image_domain_and_keeps_global_mean_across_output_tiles() {
        let rect = Rect::new(12, 15, 14, 16);
        for alpha in [false, true] {
            let format = PixelFormat::new(ColorMode::Rgb, SampleType::F32, alpha);
            let mut data = vec![0.2, 0.4, 0.6];
            if alpha {
                data.push(0.5);
            }
            data.extend([0.8, 0.6, 0.4]);
            if alpha {
                data.push(1.);
            }
            let image = crate::Image { rect, ch: format.channels(), data };
            for bounds in [Rect::new(0, 0, 20, 20), Rect::new(0, 0, 10_000, 10_000)] {
                let ctx = crate::Ctx { bounds, mode: ColorMode::Rgb, alpha };
                let expected = if alpha { vec![0.6, 8. / 15., 7. / 15., 0.75] } else { vec![0.5, 0.5, 0.5] };
                for out in [rect, Rect::new(12, 15, 13, 16), Rect::new(13, 15, 14, 16)] {
                    let result = run_image(&image, out, &ctx);
                    assert_eq!(result.len(), out.size().area() as usize * format.channels());
                    for pixel in result.chunks_exact(format.channels()) {
                        for (value, want) in pixel.iter().zip(&expected) {
                            assert!((value - want).abs() < 1e-6);
                        }
                    }
                }
            }
        }
    }
    #[test]
    /// Keep unselected CMYK separations and out-of-gamut Lab samples unchanged at every native depth.
    fn zero_coverage_preserves_native_cmyk_and_out_of_gamut_lab_samples() {
        for mode in [ColorMode::Cmyk, ColorMode::Lab] {
            for depth in SampleType::ALL {
                let format = PixelFormat::new(mode, depth, true);
                let mut source = Surface::new(format);
                let untouched: &[f32] = if mode == ColorMode::Cmyk { &[0.2, 0.4, 0.6, 0.5, 1.] } else { &[0.5, 1., 1., 1.] };
                source.write_pixel(1, 0, untouched);
                source.write_pixel(0, 0, &vec![0.75; format.channels()]);
                let before = source.pixel(1, 0);
                let mut mask = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
                mask.write_pixel(0, 0, &[1.]);
                let bounds = Rect::new(0, 0, 2, 1);
                let output = apply_with(&source, bounds, bounds, Some(&mask), &Interrupt::NONE).unwrap();
                assert_eq!(output.pixel(1, 0), before, "{mode:?} {depth:?}");
            }
        }
    }
    #[test]
    #[ignore = "24MP native Average performance probe"]
    /// Measure release Average on a full-size original surface with bounded rows rather than a whole-frame sample
    /// copy.
    fn average_24mp_bounded_rows_benchmark() {
        let b = Rect::new(0, 0, 6000, 4000);
        let mut source = Surface::new(PixelFormat::RGBA32F);
        source.fill_rect(Rect::new(0, 0, 3000, 4000), &[1., 0., 0., 0.5]);
        source.fill_rect(Rect::new(3000, 0, 6000, 4000), &[0., 0., 1., 1.]);
        let started = std::time::Instant::now();
        let output = apply_with(&source, b, b, None, &Interrupt::NONE).unwrap();
        println!("native Average24MP RGBA32F elapsed_ms={}", started.elapsed().as_millis());
        let p = output.pixel(3000, 2000);
        assert!((p[0] - 1. / 3.).abs() < 1e-6 && (p[2] - 2. / 3.).abs() < 1e-6 && p[3] == 0.75);
    }
    #[test]
    /// Pin native mean weighting, premultiplied feathering and quantization across color models and depths.
    fn rgba_weighted_mean_and_premultiplied_selection_at_every_depth() {
        for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
            for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
                let format = PixelFormat { mode, sample: depth, alpha: true };
                let mut s = Surface::new(format);
                let mut p = vec![0.; format.channels()];
                from_rgba_into(&format, [0.2, 0.4, 0.6, 0.5], &mut p);
                s.write_pixel(0, 0, &p);
                from_rgba_into(&format, [0.8, 0.3, 0.1, 1.], &mut p);
                s.write_pixel(1, 0, &p);
                let a = to_rgba(&format, &s.pixel(0, 0));
                let b = to_rgba(&format, &s.pixel(1, 0));
                let mut mask = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
                mask.write_pixel(0, 0, &[1.]);
                mask.write_pixel(1, 0, &[0.25]);
                let mut m = Mean::default();
                m.push(a, 1.);
                m.push(b, 0.25);
                let expected = m.rgba().unwrap();
                let out = apply_with(&s, Rect::new(0, 0, 2, 1), Rect::new(0, 0, 2, 1), Some(&mask), &Interrupt::NONE).unwrap();
                let mut encoded = Surface::new(format);
                from_rgba_into(&format, expected, &mut p);
                encoded.write_pixel(0, 0, &p);
                assert_eq!(out.pixel(0, 0), encoded.pixel(0, 0));
                let alpha = f64::from(b[3]) * 0.75 + f64::from(expected[3]) * 0.25;
                let mixed = std::array::from_fn(|c| {
                    if c == 3 {
                        alpha as f32
                    } else {
                        ((f64::from(b[c]) * f64::from(b[3]) * 0.75 + f64::from(expected[c]) * f64::from(expected[3]) * 0.25) / alpha) as f32
                    }
                });
                from_rgba_into(&format, mixed, &mut p);
                encoded.write_pixel(1, 0, &p);
                assert_eq!(out.pixel(1, 0), encoded.pixel(1, 0));
            }
        }
    }
    #[test]
    /// Compare with an independently calculated weighted mean and require cancellation to preserve source pixels.
    fn independent_mean_and_cancel_are_atomic() {
        let mut s = Surface::new(PixelFormat::RGBA32F);
        s.write_pixel(0, 0, &[1., 0., 0., 0.5]);
        s.write_pixel(1, 0, &[0., 0., 1., 1.]);
        let b = Rect::new(0, 0, 2, 1);
        let out = apply_with(&s, b, b, None, &Interrupt::NONE).unwrap();
        let p = out.pixel(0, 0);
        assert!((p[0] - 1. / 3.).abs() < 1e-6);
        assert!((p[2] - 2. / 3.).abs() < 1e-6);
        assert_eq!(p[3], 0.75);
        let cancel = || true;
        assert_eq!(apply_with(&s, b, b, None, &Interrupt::cancel_only(&cancel)).unwrap_err(), Error::Cancelled);
        assert_eq!(s.pixel(0, 0), vec![1., 0., 0., 0.5]);
        assert!(apply_with(&s, Rect::new(0, 0, 100000, 100000), Rect::new(0, 0, 100000, 100000), None, &Interrupt::NONE).is_err());
    }
    #[test]
    /// Cover opaque HDR, empty alpha support and delayed cancellation under the existing native Average policy.
    fn opaque_hdr_empty_alpha_and_mid_pass_cancel_keep_native_rules() {
        let b = Rect::new(0, 0, 2, 2);
        let mut opaque = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
        opaque.fill_rect(b, &[4., -2., 0.5]);
        let out = apply_with(&opaque, b, b, None, &Interrupt::NONE).unwrap();
        assert_eq!(out.read_region(b), opaque.read_region(b));
        let mut transparent = Surface::new(PixelFormat::RGBA32F);
        transparent.fill_rect(b, &[1., 0., 0., 0.]);
        assert_eq!(apply_with(&transparent, b, b, None, &Interrupt::NONE).unwrap().read_region(b), transparent.read_region(b));
        use std::sync::atomic::{AtomicUsize, Ordering};
        let checks = AtomicUsize::new(0);
        let cancel = || checks.fetch_add(1, Ordering::Relaxed) >= 3;
        let before = opaque.clone();
        assert_eq!(apply_with(&opaque, b, b, None, &Interrupt::cancel_only(&cancel)).unwrap_err(), Error::Cancelled);
        assert_eq!(opaque, before);
        opaque.write_pixel(0, 0, &[f32::NAN, 0., 0.]);
        assert_eq!(apply_with(&opaque, b, b, None, &Interrupt::NONE).unwrap_err(), Error::NonFiniteSample);
    }
    #[test]
    /// Exercise extreme finite HDR selection mixtures so intermediate overflow cannot publish nonfinite pixels.
    fn finite_hdr_selection_intermediates_never_publish_infinity() {
        let b = Rect::new(0, 0, 2, 1);
        let mut source = Surface::new(PixelFormat::RGBA32F);
        source.write_pixel(0, 0, &[f32::MAX, 0., 0., 1.]);
        source.write_pixel(1, 0, &[-f32::MAX, 0., 0., 1.]);
        let mut selection = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
        selection.write_pixel(0, 0, &[1.]);
        selection.write_pixel(1, 0, &[0.5]);
        let before = source.clone();
        let output = apply_with(&source, b, b, Some(&selection), &Interrupt::NONE).unwrap();
        assert!(output.read_region(b).iter().all(|v| v.is_finite()));
        assert!((f64::from(output.pixel(0, 0)[0]) / f64::from(f32::MAX) - 1. / 3.).abs() < 1e-6);
        assert!((f64::from(output.pixel(1, 0)[0]) / f64::from(f32::MAX) + 1. / 3.).abs() < 1e-6);
        assert_eq!(source, before);
        // Hostile finite signed coverage can make the mean itself unrepresentable.
        source.write_pixel(1, 0, &[-f32::MAX, 0., 0., -0.5]);
        let before = source.clone();
        assert_eq!(apply_with(&source, b, b, None, &Interrupt::NONE).unwrap_err(), Error::NonFiniteSample);
        assert_eq!(source, before);
    }

    #[test]
    /// The empty pixels around a layer under a small selection on a large canvas: only the selection's stored tiles
    /// are read, and the weights are those of the selected pixels. A selection whose default coverage is not 0 (an
    /// inverted one) counts every pixel outside its tiles by area, also without reading them.
    fn outside_weights_read_only_the_selections_tiles() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let outer = Rect::new(0, 0, 5000, 5000);
        let area = Rect::new(0, 0, 10, 10);
        let gray = PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false);
        let mut selection = Surface::new(gray);
        selection.fill_rect(Rect::new(0, 0, 20, 10), &[1.]);
        let checks = AtomicUsize::new(0);
        let count = || {
            checks.fetch_add(1, SeqCst);
            false
        };
        let ctl = Interrupt::cancel_only(&count);
        assert_eq!(outside_weights(outer, area, Some(&selection), &ctl).unwrap(), (100., 100.));
        assert!(checks.load(SeqCst) <= 2, "{} tiles read for a selection in one tile", checks.load(SeqCst));

        let mut inverse = Surface::with_default(gray, &[1.]);
        inverse.fill_rect(Rect::new(0, 0, 20, 10), &[0.]);
        checks.store(0, SeqCst);
        let (all, half) = outside_weights(outer, area, Some(&inverse), &ctl).unwrap();
        assert!(checks.load(SeqCst) <= 2, "{} tiles read for an inverted selection with one stored tile", checks.load(SeqCst));
        let want = 5000. * 5000. - 200.;
        assert_eq!((all, half), (want, want));
    }

    #[test]
    /// A tiny stored coverage over a default of 1 keeps its weight: it is summed on its own, not as a difference from the
    /// default that rounds it away.
    fn outside_weights_keep_a_tiny_stored_coverage_over_a_full_default() {
        let gray = PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false);
        let mut selection = Surface::with_default(gray, &[1.]);
        selection.fill_rect(Rect::new(0, 0, 3, 1), &[1e-20]);
        let (all, half) = outside_weights(Rect::new(0, 0, 3, 1), Rect::new(0, 0, 2, 1), Some(&selection), &Interrupt::NONE).unwrap();
        assert_eq!((all, half), (f64::from(1e-20f32), 0.));
    }

    #[test]
    /// Reject selected Average results that overflow native Lab conversion without modifying the input surface.
    fn alpha_changing_lab_selection_rejects_nonfinite_native_conversion_atomically() {
        let format = PixelFormat::new(ColorMode::Lab, SampleType::F32, true);
        let bounds = Rect::new(0, 0, 3, 1);
        let neutral = 128. / 255.;
        // Finite signed alpha is hostile but accepted input. Its weights nearly cancel while the
        // white pixel's color contribution remains, creating finite HDR RGB that overflows Lab.
        let pixels: [[f32; 4]; 3] = [[1., neutral, neutral, 1.], [0., neutral, neutral, -1.], [0., neutral, neutral, 1e-20]];
        let mut source = Surface::new(format);
        let mut selection = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
        let mut mean = Mean::default();
        for (x, (pixel, coverage)) in pixels.into_iter().zip([1., 1., 0.5]).enumerate() {
            assert!(pixel.iter().all(|v| v.is_finite()));
            source.write_pixel(x as i32, 0, &pixel);
            selection.write_pixel(x as i32, 0, &[coverage]);
            let rgba = to_rgba(&format, &pixel);
            assert!(rgba.iter().all(|v| v.is_finite()));
            mean.push(rgba, coverage);
        }
        let avg = mean.rgba().unwrap();
        assert!(avg.iter().all(|v| v.is_finite()));
        assert!(avg[0] > 1e19);
        assert_ne!(avg[3], pixels[0][3]);
        // Full selection coverage at the first pixel makes its premultiplied mix exactly avg.
        let mut native = [0.; 4];
        from_rgba_into(&format, avg, &mut native);
        assert!(native.iter().any(|v| !v.is_finite()));
        let before = source.clone();
        assert_eq!(apply_with(&source, bounds, bounds, Some(&selection), &Interrupt::NONE).unwrap_err(), Error::NonFiniteSample);
        assert_eq!(source, before);
    }
}

#[cfg(test)]
#[path = "average/tests.rs"]
mod upstream_tests;
