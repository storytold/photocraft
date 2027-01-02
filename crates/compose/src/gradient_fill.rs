//! Gradient Fill layers: their colour ramp (colour stops with midpoints, opacity stops, dither)
//! and the on-canvas geometry of the Gradient tool's live gradients, where a start and an end
//! point stand for the fill's angle, scale and centre offset.
//!
//! The mapping matches the Gradient tool's destructive drag (`photocraft_algo::paint`): a
//! Linear gradient runs from the start (t = 0) to the end point (t = 1); Radial, Angle,
//! Reflected and Diamond gradients are centred on the start point and reach t = 1 at the end
//! point's distance. Fill and painted gradients share this geometry (see the tests).

use photocraft_doc::{Fill, GradientStyle};
use photocraft_geom::Rect;

use crate::effects::gradient_units;

/// Smallest gradient length a handle drag produces (pixels), so the fill stays invertible.
const MIN_LEN: f32 = 0.5;

/// A gradient fill's colour ramp, prepared for one render (colours converted once, while the
/// document's CMYK profile is active).
#[derive(Clone, Debug)]
pub struct Ramp<const N: usize = 4> {
    color: Vec<(f32, [f32; N])>,
    mids: Vec<f32>,
    opacity: Vec<(f32, f32)>,
}

impl Ramp {
    /// Peak metadata scratch for fallible preparation, including temporary stable-sort indices.
    pub fn preparation_bytes(f: &Fill) -> Result<usize, photocraft_raster::AllocationError> {
        use photocraft_raster::AllocationError;
        let Fill::Gradient { stops, opacity_stops, midpoints, .. } = f else { return Ok(0) };
        let parts = [
            stops.len().checked_mul(std::mem::size_of::<(f32, [f32; 4])>()),
            opacity_stops.len().checked_mul(std::mem::size_of::<(f32, f32)>()),
            midpoints.len().checked_mul(std::mem::size_of::<f32>()),
            stops.len().max(opacity_stops.len()).checked_mul(std::mem::size_of::<usize>()),
        ];
        parts.into_iter().try_fold(0usize, |sum, bytes| sum.checked_add(bytes.ok_or(AllocationError::SizeOverflow)?).ok_or(AllocationError::SizeOverflow))
    }

    /// Prepare once with an explicit peak-byte ceiling. Equal-position stops retain their input
    /// order, like [`Self::new`], without the stable sort's infallible temporary allocation.
    pub fn try_new(f: &Fill, max_bytes: usize) -> Result<Option<Self>, photocraft_raster::AllocationError> {
        use photocraft_raster::AllocationError;
        let Fill::Gradient { stops, opacity_stops, midpoints, .. } = f else { return Ok(None) };
        let bytes = Self::preparation_bytes(f)?;
        if bytes > max_bytes {
            return Err(AllocationError::NotEnoughMemory { bytes });
        }
        fn reserve<T>(len: usize) -> Result<Vec<T>, AllocationError> {
            let bytes = len.checked_mul(std::mem::size_of::<T>()).ok_or(AllocationError::SizeOverflow)?;
            let mut values = Vec::new();
            values.try_reserve_exact(len).map_err(|_| AllocationError::NotEnoughMemory { bytes })?;
            Ok(values)
        }
        let mut color = reserve(stops.len())?;
        let mut opacity = reserve(opacity_stops.len())?;
        let mut mids = reserve(midpoints.len())?;
        let mut order = reserve(stops.len().max(opacity_stops.len()))?;
        order.extend(0..stops.len());
        order.sort_unstable_by(|a, b| stops.get(*a).zip(stops.get(*b)).map_or_else(|| a.cmp(b), |(left, right)| left.0.total_cmp(&right.0).then(a.cmp(b))));
        for &index in &order {
            let &(position, color_value) = stops.get(index).ok_or(AllocationError::SizeOverflow)?;
            let rgb = color_value.to_rgb();
            color.push((position, [rgb[0], rgb[1], rgb[2], color_value.alpha]));
        }
        order.clear();
        order.extend(0..opacity_stops.len());
        order.sort_unstable_by(|a, b| {
            opacity_stops.get(*a).zip(opacity_stops.get(*b)).map_or_else(|| a.cmp(b), |(left, right)| left.0.total_cmp(&right.0).then(a.cmp(b)))
        });
        for index in order {
            opacity.push(*opacity_stops.get(index).ok_or(AllocationError::SizeOverflow)?);
        }
        mids.extend_from_slice(midpoints);
        Ok(Some(Self { color, mids, opacity }))
    }

    /// The ramp of a gradient fill (`None` for other fills).
    pub fn new(f: &Fill) -> Option<Ramp> {
        Self::with_colors(f, |c| {
            let rgb = c.to_rgb();
            [rgb[0], rgb[1], rgb[2], c.alpha]
        })
    }
}

impl<const N: usize> Ramp<N> {
    fn with_colors(f: &Fill, convert: impl Fn(photocraft_doc::Color) -> [f32; N]) -> Option<Self> {
        let Fill::Gradient { stops, opacity_stops, midpoints, .. } = f else { return None };
        let mut color: Vec<_> = stops.iter().map(|(p, c)| (*p, convert(*c))).collect();
        color.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut opacity = opacity_stops.clone();
        opacity.sort_by(|a, b| a.0.total_cmp(&b.0));
        Some(Ramp { color, mids: midpoints.clone(), opacity })
    }

    /// Colour and alpha at `t` (`0..=1`).
    pub fn sample(&self, t: f32) -> [f32; N] {
        let mut c = sample_color(&self.color, &self.mids, t);
        if let Some(alpha) = c.last_mut() {
            *alpha *= sample_opacity(&self.opacity, t);
        }
        c
    }
}

/// Where a segment of relative position `u` lands once its midpoint is `m` (0.5 = unchanged):
/// the colour is half-way at `m`, linear on either side.
pub fn midpoint_remap(u: f32, m: f32) -> f32 {
    let m = m.clamp(0.05, 0.95);
    if (m - 0.5).abs() < 1e-6 {
        u
    } else if u <= m {
        0.5 * u / m
    } else {
        0.5 + 0.5 * (u - m) / (1.0 - m)
    }
}

fn sample_color<const N: usize>(stops: &[(f32, [f32; N])], mids: &[f32], t: f32) -> [f32; N] {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return [0.0; N] };
    if t <= first.0 {
        return first.1;
    }
    // The stops are sorted: the segment is found by bisection, not a scan per pixel (a
    // document can carry thousands of stops).
    let j = stops.partition_point(|s| s.0 < t);
    // A NaN position leaves `j` at 0 (no stop compares below it): the last stop, as a scan gave.
    if j >= stops.len() || j == 0 {
        return last.1;
    }
    let (a, b) = (&stops[j - 1], &stops[j]);
    let u = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 0.0 };
    let k = midpoint_remap(u, mids.get(j - 1).copied().unwrap_or(0.5));
    std::array::from_fn(|c| a.1[c] + (b.1[c] - a.1[c]) * k)
}

fn sample_opacity(stops: &[(f32, f32)], t: f32) -> f32 {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return 1.0 };
    if t <= first.0 {
        return first.1;
    }
    let j = stops.partition_point(|s| s.0 < t);
    if j >= stops.len() || j == 0 {
        return last.1;
    }
    let (a, b) = (&stops[j - 1], &stops[j]);
    let u = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 0.0 };
    a.1 + (b.1 - a.1) * u
}

/// Adds one level of the shared dither noise to a colour (as the Gradient tool does).
pub fn dither(c: &mut [f32; 4], x: i32, y: i32) {
    dither_channels(&mut c[..3], x, y);
}

/// [`dither`], then rounded to `quantum` steps when given (the document depth's levels).
pub(crate) fn dither_to(c: &mut [f32; 4], x: i32, y: i32, quantum: Option<f32>) {
    dither_channels_to(&mut c[..3], x, y, quantum);
}

fn dither_channels(c: &mut [f32], x: i32, y: i32) {
    dither_channels_to(c, x, y, None);
}

/// [`dither_channels`], then rounded to `quantum` steps when given. The noise is a fraction of a
/// level that only means something once the value lands on a level, as it does in a painted
/// gradient: left in float, a dark channel lifted 0.002 above black is still 0.002 to the next
/// blend, and Color Dodge under a bright layer turns that into visible speckle (#2755).
fn dither_channels_to(c: &mut [f32], x: i32, y: i32, quantum: Option<f32>) {
    let n = (photocraft_color::dither_noise(x, y) - 0.5) / 255.0;
    for ch in c {
        *ch = (*ch + n).clamp(0.0, 1.0);
        if let Some(q) = quantum {
            *ch = (*ch * q + 0.5).floor() / q;
        }
    }
}

/// Renders a gradient fill over `rect`, laid out in `frame` (row-major RGBA).
pub fn render(f: &Fill, rect: Rect, frame: Rect) -> Vec<[f32; 4]> {
    render_quantized(f, rect, frame, None)
}

/// [`render`] with dithered pixels rounded to `quantum` steps (the document depth's levels, see
/// [`crate::adjustment_quantum`]), as a gradient painted into a layer of that depth stores them.
pub fn render_quantized(f: &Fill, rect: Rect, frame: Rect, quantum: Option<f32>) -> Vec<[f32; 4]> {
    let mut px = vec![[0.0f32; 4]; rect.width() as usize * rect.height() as usize];
    render_quantized_into(f, rect, frame, quantum, &mut px);
    px
}

/// Render into caller-owned pixels so compositor paths can use fallible pooled storage.
pub(crate) fn render_quantized_into(f: &Fill, rect: Rect, frame: Rect, quantum: Option<f32>, px: &mut [[f32; 4]]) {
    let ramp = Ramp::new(f);
    render_ramp_into(f, rect, frame, ramp.as_ref(), quantum, px);
}

/// Reuse prepared metadata while retaining the ordinary fill geometry, dither and depth rules.
pub fn render_prepared_into(f: &Fill, ramp: &Ramp, rect: Rect, frame: Rect, quantum: Option<f32>, px: &mut [[f32; 4]]) {
    render_ramp_into(f, rect, frame, Some(ramp), quantum, px);
}

/// How far a Classic gradient at 100 % Smoothness is from its first stop to its second at `u`
/// (`0..=1`): half straight, half smoothstep. The reference application's weights, within 0.0012,
/// and the same for every ink (#28532).
pub fn classic_weight(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    0.5 * u + 0.5 * u * u * (3.0 - 2.0 * u)
}

/// The ink ramp of a Classic gradient in a CMYK document with its own profile (#28532): the two stops
/// become inks, and each ink runs on its own between them. `None` for every gradient this was not
/// measured for, which blends as its render stops do: Dither on, another Smoothness, a moved midpoint,
/// transparency, more than two stops, stops given in inks, or render stops that replaced the kept gradient.
fn classic_ink_ramp(f: &Fill, native: impl Fn(photocraft_doc::Color) -> [f32; 5]) -> Option<Ramp<5>> {
    let Fill::Gradient { stops, opacity_stops, midpoints, dither: false, interpolation: Some(src), .. } = f else { return None };
    let halfway = |mids: &[f32]| mids.iter().all(|m| (m - 0.5).abs() < 1e-3);
    let opaque = |o: &[(f32, f32)]| o.iter().all(|o| o.1 >= 1.0 - 1e-4);
    let [(t0, c0), (t1, c1)] = src.stops[..] else { return None };
    let ((t0, c0), (t1, c1)) = if t0 <= t1 { ((t0, c0), (t1, c1)) } else { ((t1, c1), (t0, c0)) };
    let measured = src.method.eq_ignore_ascii_case("classic")
        && src.smoothness >= 100.0
        && halfway(midpoints)
        && halfway(&src.midpoints)
        && opaque(opacity_stops)
        && opaque(&src.opacity_stops)
        && [c0, c1].iter().all(|c| c.mode == photocraft_color::ColorMode::Rgb && c.alpha >= 1.0 - 1e-4)
        && t0 < t1
        && stops.len() > 2;
    if !measured {
        return None;
    }
    let (a, b) = (native(c0), native(c1));
    let mix = |a: f32, b: f32, w: f32| a + (b - a) * w;
    let color = stops
        .iter()
        .map(|(t, c)| {
            let w = classic_weight((t - t0) / (t1 - t0));
            let kept = (0..3).all(|i| (c.c[i] - mix(c0.c[i], c1.c[i], w)).abs() <= 1e-3);
            (kept && c.mode == photocraft_color::ColorMode::Rgb).then(|| (*t, std::array::from_fn(|i| mix(a[i], b[i], w))))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Ramp { color, mids: Vec::new(), opacity: Vec::new() })
}

/// Native CMYK solid/gradient pixels at document depth; patterns return `None`.
/// Use the same samples for rendering and PSD caches to avoid a lossy RGB separation.
pub fn render_cmyk_fill(f: &Fill, rect: Rect, frame: Rect, depth: photocraft_color::SampleType) -> Option<photocraft_raster::Surface> {
    let mut surface = photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Cmyk, depth, true));
    match f {
        Fill::Solid(c) => surface.fill_rect(rect, &native_cmyk(*c)),
        Fill::Gradient { .. } => {
            let px = render_ramp(f, rect, frame, cmyk_ramp(f, depth), None);
            surface.write_region(rect, px.as_flattened());
        }
        Fill::Pattern { .. } => return None,
    }
    surface.prune();
    Some(surface)
}

/// The ink ramp [`render_cmyk_fill`] draws gradient `f` with at `depth`.
fn cmyk_ramp(f: &Fill, depth: photocraft_color::SampleType) -> Option<Ramp<5>> {
    // 32 bit and the built-in conversion were not measured: they keep the ramp of the render stops.
    let own_profile = depth != photocraft_color::SampleType::F32 && photocraft_color::convert::active_cmyk_space().is_some();
    let inks = if own_profile { classic_ink_ramp(f, native_cmyk) } else { None };
    inks.or_else(|| Ramp::with_colors(f, native_cmyk))
}

/// The native CMYK samples (C, M, Y, K, alpha per pixel, row-major) of gradient `f` over `rect`,
/// as [`render_cmyk_fill`] writes them; `Ok(None)` for a solid colour or a pattern. For callers
/// that write the samples into their own surface with a fallible write; fails rather than aborts
/// when the samples cannot be allocated.
pub fn try_render_cmyk_gradient(
    f: &Fill,
    rect: Rect,
    frame: Rect,
    depth: photocraft_color::SampleType,
) -> Result<Option<Vec<[f32; 5]>>, photocraft_raster::AllocationError> {
    let Fill::Gradient { .. } = f else { return Ok(None) };
    let mut px = try_pixels::<5>(rect)?;
    render_ramp_into(f, rect, frame, cmyk_ramp(f, depth).as_ref(), None, &mut px);
    Ok(Some(px))
}

/// [`render_quantized`] that fails rather than aborts when the pixels cannot be allocated.
pub fn try_render_quantized(f: &Fill, rect: Rect, frame: Rect, quantum: Option<f32>) -> Result<Vec<[f32; 4]>, photocraft_raster::AllocationError> {
    let mut px = try_pixels::<4>(rect)?;
    render_quantized_into(f, rect, frame, quantum, &mut px);
    Ok(px)
}

/// Zeroed pixels of `N` samples over `rect`, allocated fallibly.
fn try_pixels<const N: usize>(rect: Rect) -> Result<Vec<[f32; N]>, photocraft_raster::AllocationError> {
    use photocraft_raster::AllocationError::{NotEnoughMemory, SizeOverflow};
    let len = usize::try_from(rect.width()).ok().and_then(|w| usize::try_from(rect.height()).ok().and_then(|h| w.checked_mul(h))).ok_or(SizeOverflow)?;
    let bytes = len.checked_mul(std::mem::size_of::<[f32; N]>()).ok_or(SizeOverflow)?;
    let mut px = Vec::new();
    px.try_reserve_exact(len).map_err(|_| NotEnoughMemory { bytes })?;
    px.resize(len, [0.0f32; N]);
    Ok(px)
}

fn native_cmyk(c: photocraft_doc::Color) -> [f32; 5] {
    let c = c.in_mode(photocraft_color::ColorMode::Cmyk);
    [c.c[0], c.c[1], c.c[2], c.c[3], c.alpha]
}

fn render_ramp<const N: usize>(f: &Fill, rect: Rect, frame: Rect, ramp: Option<Ramp<N>>, quantum: Option<f32>) -> Vec<[f32; N]> {
    let mut px = vec![[0.0f32; N]; rect.width() as usize * rect.height() as usize];
    render_ramp_into(f, rect, frame, ramp.as_ref(), quantum, &mut px);
    px
}

fn render_ramp_into<const N: usize>(f: &Fill, rect: Rect, frame: Rect, ramp: Option<&Ramp<N>>, quantum: Option<f32>, px: &mut [[f32; N]]) {
    let (Some(ramp), Fill::Gradient { angle, scale, aspect_ratio, style, reverse, offset, dither: dith, .. }) = (ramp, f) else {
        px.fill([0.0; N]);
        return;
    };
    let w = rect.width() as usize;
    if w == 0 {
        return;
    }
    // Linear and Reflected end points on whole pixels, as Photoshop (crate::fill_layout).
    let (angle, scale, offset) = &crate::fill_layout::gradient_layout(*style, *angle, *scale, *offset, frame);
    let ratio = if aspect_ratio.is_finite() { aspect_ratio.clamp(1.0, 20.0) } else { 1.0 };
    let ellipse = (ratio != 1.0 && matches!(style, GradientStyle::Radial | GradientStyle::Diamond)).then(|| {
        let (w, h) = frame_dims(frame);
        let (sin, cos) = angle.to_radians().sin_cos();
        let (_, len) = gradient_units(*angle, w, h);
        (w / 2.0 + offset.0 * w, h / 2.0 + offset.1 * h, sin, cos, len * scale.max(1e-3) / 2.0)
    });
    let row = |y: i32, out: &mut [[f32; N]]| {
        for (i, p) in out.iter_mut().enumerate() {
            let x = rect.x0 + i as i32;
            let t = if let Some((cx, cy, sin, cos, radius)) = ellipse {
                // Subtract the frame origin before converting to float: a fractional correction
                // to a large absolute pixel position would round off before measuring the reach.
                let dx = (i64::from(x) - i64::from(frame.x0)) as f32 + 0.5 - cx;
                let dy = (i64::from(y) - i64::from(frame.y0)) as f32 + 0.5 - cy;
                let along = dx * cos - dy * sin;
                let across = (dx * sin + dy * cos) * ratio;
                let reach = if *style == GradientStyle::Radial { (along * along + across * across).sqrt() } else { along.abs() + across.abs() };
                let t = (reach / radius).clamp(0.0, 1.0);
                if *reverse { 1.0 - t } else { t }
            } else {
                crate::effects::gradient_t(*style, *angle, *scale, *reverse, *offset, frame, x as f32 + 0.5, y as f32 + 0.5)
            };
            *p = ramp.sample(t);
            if *dith {
                dither_channels_to(p.get_mut(..N.saturating_sub(1)).unwrap_or_default(), x, y, quantum);
            }
        }
    };
    crate::par::for_each_chunk(px, w, |j, out| row(rect.y0 + j as i32, out));
}

fn frame_dims(frame: Rect) -> (f32, f32) {
    (frame.width().max(1) as f32, frame.height().max(1) as f32)
}

/// The centre a gradient is laid out around: the frame's centre moved by `offset`.
fn centre(offset: (f32, f32), frame: Rect) -> [f32; 2] {
    let (w, h) = frame_dims(frame);
    [frame.x0 as f32 + w / 2.0 + offset.0 * w, frame.y0 as f32 + h / 2.0 + offset.1 * h]
}

/// The gradient's reach from its centre at scale 1: the full chord for Linear, half the chord
/// for Reflected, the radius for the others.
fn unit_reach(style: GradientStyle, angle: f32, frame: Rect) -> f32 {
    let (w, h) = frame_dims(frame);
    let (chord, len) = gradient_units(angle, w, h);
    match style {
        GradientStyle::Linear | GradientStyle::ShapeBurst => chord,
        GradientStyle::Reflected => chord / 2.0,
        GradientStyle::Radial | GradientStyle::Angle | GradientStyle::Diamond => len / 2.0,
    }
}

/// The start and end points (document pixels) of a gradient laid out in `frame`.
pub fn handles(style: GradientStyle, angle: f32, scale: f32, offset: (f32, f32), frame: Rect) -> ([f32; 2], [f32; 2]) {
    let c = centre(offset, frame);
    let (s, co) = angle.to_radians().sin_cos();
    let dir = [co, -s];
    let reach = unit_reach(style, angle, frame) * scale.max(1e-3);
    match style {
        GradientStyle::Linear | GradientStyle::ShapeBurst => {
            let h = reach / 2.0;
            ([c[0] - dir[0] * h, c[1] - dir[1] * h], [c[0] + dir[0] * h, c[1] + dir[1] * h])
        }
        _ => (c, [c[0] + dir[0] * reach, c[1] + dir[1] * reach]),
    }
}

/// The handles of a gradient fill in `frame` (`None` for other fills).
pub fn fill_handles(f: &Fill, frame: Rect) -> Option<([f32; 2], [f32; 2])> {
    match f {
        Fill::Gradient { style, angle, scale, offset, .. } => Some(handles(*style, *angle, *scale, *offset, frame)),
        _ => None,
    }
}

/// A copied gradient axis, stored as endpoints relative to the source frame.
#[derive(Clone, Copy, Debug)]
pub struct GradientAxis {
    start: [f32; 2],
    end: [f32; 2],
}

impl GradientAxis {
    /// Copy the visible endpoints from [`fill_handles`] without copying ramp settings.
    pub fn copy_from(fill: &Fill, frame: Rect) -> Option<Self> {
        let (start, end) = fill_handles(fill, frame)?;
        let (w, h) = frame_dims(frame);
        let normalize = |p: [f32; 2]| [(p[0] - frame.x0 as f32) / w, (p[1] - frame.y0 as f32) / h];
        Some(Self { start: normalize(start), end: normalize(end) })
    }

    /// Paste the axis into `frame`, changing only the target gradient's geometry.
    /// Leave the target unchanged and return false for non-gradients or if its
    /// handle limits would stretch the copied axis.
    pub fn paste_into(&self, fill: &mut Fill, frame: Rect) -> bool {
        let Fill::Gradient { style, angle, scale, offset, .. } = fill else { return false };
        let (w, h) = frame_dims(frame);
        let to_document = |p: [f32; 2]| [frame.x0 as f32 + p[0] * w, frame.y0 as f32 + p[1] * h];
        let (start, end) = (to_document(self.start), to_document(self.end));
        let length = (end[0] - start[0]).hypot(end[1] - start[1]);
        if !length.is_finite() || length < MIN_LEN {
            return false;
        }
        let (new_angle, new_scale, new_offset) = from_handles(*style, start, end, frame, *angle);
        // A very wide frame can impose a larger minimum than the drag threshold.
        let (a, b) = handles(*style, new_angle, new_scale, new_offset, frame);
        if (b[0] - a[0]).hypot(b[1] - a[1]) > length + 0.01 {
            return false;
        }
        *angle = new_angle;
        *scale = new_scale;
        *offset = new_offset;
        true
    }
}

/// Angle (degrees), scale and centre offset that put a gradient's start and end points at
/// `from` and `to` in `frame` (inverse of [`handles`]). A zero-length drag keeps the direction
/// of `fallback_angle`.
pub fn from_handles(style: GradientStyle, from: [f32; 2], to: [f32; 2], frame: Rect, fallback_angle: f32) -> (f32, f32, (f32, f32)) {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let len = dx.hypot(dy);
    let angle = if len > 1e-4 { (-dy).atan2(dx).to_degrees() } else { fallback_angle };
    let len = len.max(MIN_LEN);
    let c = match style {
        GradientStyle::Linear | GradientStyle::ShapeBurst => [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0],
        _ => from,
    };
    let (w, h) = frame_dims(frame);
    let offset = ((c[0] - frame.x0 as f32 - w / 2.0) / w, (c[1] - frame.y0 as f32 - h / 2.0) / h);
    let scale = len / unit_reach(style, angle, frame);
    (angle, scale, offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_mask_aligned_ellipses_keep_their_ramp_far_from_the_canvas_origin() {
        use photocraft_doc::{Color, Layer, LayerContent, LayerMask};

        let canvas = Rect::new(0, 0, 300_000, 32);
        let sample = |fill: &Fill, origin| {
            let expected_frame = Rect::new(origin, 8, origin + 4, 12);
            let mut layer = Layer::new("Masked gradient", LayerContent::Fill(fill.clone()));
            let mut mask = LayerMask::hide_all();
            mask.surface.fill_rect(expected_frame, &[1.0]);
            layer.mask = Some(mask);
            let frame = crate::content::fill_frame(&layer, canvas);
            assert_eq!(frame, expected_frame);
            render(fill, Rect::new(origin + 3, 9, origin + 4, 10), frame)[0]
        };

        let angle = 37.0_f64;
        let scale = 2.0_f64;
        let (sin, cos) = angle.to_radians().sin_cos();
        let (dx, dy) = (1.5_f64, -0.5_f64);
        let along = dx * cos - dy * sin;
        for style in [GradientStyle::Radial, GradientStyle::Diamond] {
            for ratio in [1.0_f64, 3.0] {
                let across = (dx * sin + dy * cos) * ratio;
                let reach = if style == GradientStyle::Radial { along.hypot(across) } else { along.abs() + across.abs() };
                let t = (reach / (2.0 * scale)) as f32;
                let mut fill = Fill::gradient(vec![(t - 0.01, Color::BLACK), (t + 0.01, Color::WHITE)], angle as f32, scale as f32, style, false);
                if let Fill::Gradient { aspect_ratio, align, dither, .. } = &mut fill {
                    *aspect_ratio = ratio as f32;
                    *align = true;
                    *dither = false;
                }
                let near = sample(&fill, 0);
                let far = sample(&fill, 190_000);
                assert!((near[0] - 0.5).abs() < 1e-4, "{style:?} ratio {ratio}: independent midpoint {near:?}");
                assert_eq!(near, far, "{style:?} ratio {ratio} changes when only the mask frame's origin moves");
            }
        }
    }

    /// A NaN position (from a non-finite angle in a file) returns the last stop and does not panic.
    #[test]
    fn nan_position_gives_the_last_stop() {
        let stops = [(0.0f32, [1.0f32]), (1.0, [2.0])];
        assert_eq!(sample_color(&stops, &[], f32::NAN), [2.0]);
        assert_eq!(sample_opacity(&[(0.0, 0.25), (1.0, 0.75)], f32::NAN), 0.75);
    }

    /// Bisection over many stops picks the same segment as a scan, including repeated positions.
    #[test]
    fn bisected_stop_lookup_matches_a_scan() {
        let stops: Vec<(f32, [f32; 1])> = (0..1000).map(|i| ((i / 2) as f32 / 500.0, [i as f32])).collect();
        let scan = |t: f32| {
            if t <= stops[0].0 {
                return stops[0].1;
            }
            for w in stops.windows(2) {
                if t <= w[1].0 {
                    let u = if w[1].0 > w[0].0 { (t - w[0].0) / (w[1].0 - w[0].0) } else { 0.0 };
                    return [w[0].1[0] + (w[1].1[0] - w[0].1[0]) * u];
                }
            }
            stops[stops.len() - 1].1
        };
        for k in 0..=2000 {
            let t = k as f32 / 2000.0 * 1.1 - 0.05;
            assert_eq!(sample_color(&stops, &[], t), scan(t), "t = {t}");
        }
        let opacity: Vec<(f32, f32)> = stops.iter().map(|(p, c)| (*p, c[0])).collect();
        assert_eq!(sample_opacity(&opacity, 0.5), sample_color(&stops, &[], 0.5)[0]);
    }
    use photocraft_doc::Color;

    const STYLES: [GradientStyle; 5] = [GradientStyle::Linear, GradientStyle::Radial, GradientStyle::Angle, GradientStyle::Reflected, GradientStyle::Diamond];

    #[test]
    fn native_cmyk_ramp_interpolates_black_and_alpha_separately() {
        let a = Color { mode: photocraft_color::ColorMode::Cmyk, c: [0.0, 0.2, 0.4, 0.6], alpha: 0.5 };
        let b = Color { c: [0.4, 0.6, 0.8, 1.0], alpha: 1.0, ..a };
        let mut f = Fill::gradient(vec![(1.0, b), (0.0, a)], 0.0, 1.0, GradientStyle::Linear, false);
        if let Fill::Gradient { midpoints, opacity_stops, .. } = &mut f {
            *midpoints = vec![0.25];
            *opacity_stops = vec![(1.0, 0.0), (0.0, 1.0)];
        }
        let ramp = Ramp::with_colors(&f, |c| [c.c[0], c.c[1], c.c[2], c.c[3], c.alpha]).unwrap();
        let expected = [0.2, 0.4, 0.6, 0.8, 0.5625];
        for (v, expected) in ramp.sample(0.25).into_iter().zip(expected) {
            assert!((v - expected).abs() < 1e-6);
        }
        let mut dithered = ramp.sample(0.25);
        dither_channels(&mut dithered[..4], 3, 7);
        assert_eq!(dithered[4], expected[4]);
        let noise = (photocraft_color::dither_noise(3, 7) - 0.5) / 255.0;
        for i in 0..4 {
            assert!((dithered[i] - expected[i] - noise).abs() < 1e-6);
        }
    }

    #[test]
    fn handles_round_trip() {
        let frame = Rect::new(10, -4, 210, 96);
        for style in STYLES {
            for (from, to) in [([30.0, 40.0], [180.0, 10.0]), ([100.0, 50.0], [100.0, 90.0]), ([5.0, 5.0], [-40.0, 70.0])] {
                let (a, s, o) = from_handles(style, from, to, frame, 0.0);
                let (f2, t2) = handles(style, a, s, o, frame);
                for (p, q) in [(from, f2), (to, t2)] {
                    assert!((p[0] - q[0]).abs() < 1e-2 && (p[1] - q[1]).abs() < 1e-2, "{style:?}: {p:?} vs {q:?}");
                }
            }
        }
    }

    /// A Shape Burst fill (a PSD can carry one) has Linear's handles, so the overlay sits on the ramp.
    #[test]
    fn shape_burst_fill_handles_are_linear_handles() {
        let frame = Rect::new(0, 0, 40, 20);
        assert_eq!(handles(GradientStyle::ShapeBurst, 0.0, 1.0, (0.0, 0.0), frame), handles(GradientStyle::Linear, 0.0, 1.0, (0.0, 0.0), frame));
        let (from, to) = ([5.0, 4.0], [30.0, 12.0]);
        assert_eq!(from_handles(GradientStyle::ShapeBurst, from, to, frame, 0.0), from_handles(GradientStyle::Linear, from, to, frame, 0.0));
    }

    #[test]
    fn copied_axis_scales_with_the_target_frame_without_copying_the_ramp() {
        let source_frame = Rect::new(0, 0, 100, 50);
        let (angle, scale, offset) = from_handles(GradientStyle::Linear, [10.0, 10.0], [80.0, 40.0], source_frame, 0.0);
        let mut source = Fill::gradient(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], angle, scale, GradientStyle::Linear, false);
        let Fill::Gradient { offset: source_offset, .. } = &mut source else { unreachable!() };
        *source_offset = offset;
        let axis = GradientAxis::copy_from(&source, source_frame).unwrap();

        let target_frame = Rect::new(300, 20, 500, 170);
        let target_stops = vec![(0.0, Color::WHITE), (1.0, Color::BLACK)];
        let target_opacity = vec![(0.0, 0.8), (1.0, 0.3)];
        let mut target = Fill::gradient(target_stops.clone(), 0.0, 1.0, GradientStyle::Linear, true);
        let Fill::Gradient { opacity_stops, midpoints, .. } = &mut target else { unreachable!() };
        *opacity_stops = target_opacity.clone();
        *midpoints = vec![0.25];

        assert!(axis.paste_into(&mut target, target_frame));
        let (start, end) = fill_handles(&target, target_frame).unwrap();
        for (actual, expected) in [(start, [320.0, 50.0]), (end, [460.0, 140.0])] {
            assert!((actual[0] - expected[0]).hypot(actual[1] - expected[1]) <= 0.01, "expected {expected:?}, got {actual:?}");
        }
        let Fill::Gradient { stops, opacity_stops, midpoints, reverse, .. } = target else { unreachable!() };
        assert_eq!(stops, target_stops);
        assert_eq!(opacity_stops, target_opacity);
        assert_eq!(midpoints, vec![0.25]);
        assert!(reverse);
    }

    #[test]
    fn pasting_an_axis_below_the_target_minimum_leaves_the_gradient_alone() {
        let stops = vec![(0.0, Color::BLACK), (1.0, Color::WHITE)];
        let source = Fill::gradient(stops.clone(), 0.0, 0.001, GradientStyle::Linear, false);
        let axis = GradientAxis::copy_from(&source, Rect::new(0, 0, 6000, 3000)).unwrap();
        let mut target = Fill::gradient(stops, 45.0, 1.0, GradientStyle::Linear, false);
        let frame = Rect::new(0, 0, 200, 100);
        let before = fill_handles(&target, frame).unwrap();
        // Six source pixels would become 0.2 px here. A drag cannot represent that.
        assert!(!axis.paste_into(&mut target, frame));
        assert_eq!(fill_handles(&target, frame).unwrap(), before);
    }

    #[test]
    fn handles_map_to_the_ends_of_the_ramp() {
        let frame = Rect::new(0, 0, 100, 60);
        let (a, s, o) = from_handles(GradientStyle::Linear, [20.0, 30.0], [80.0, 30.0], frame, 0.0);
        // Linear gradients sample each pixel's top-left corner (effects::gradient_t): the pixel
        // whose corner is the handle, centred half a pixel further, is where t is 0 or 1.
        let t = |x: f32| crate::effects::gradient_t(GradientStyle::Linear, a, s, false, o, frame, x + 0.5, 30.5);
        assert!(t(20.0).abs() < 1e-4 && (t(80.0) - 1.0).abs() < 1e-4 && (t(50.0) - 0.5).abs() < 1e-4);
        let (a, s, o) = from_handles(GradientStyle::Radial, [40.0, 20.0], [40.0, 50.0], frame, 0.0);
        let r = |x: f32, y: f32| crate::effects::gradient_t(GradientStyle::Radial, a, s, false, o, frame, x, y);
        assert!(r(40.0, 20.0) < 1e-4 && (r(70.0, 20.0) - 1.0).abs() < 1e-3 && (r(55.0, 20.0) - 0.5).abs() < 1e-3);
    }

    #[test]
    fn ramp_midpoints_and_opacity() {
        let f = Fill::Gradient {
            aspect_ratio: 1.0,
            stops: vec![(1.0, Color::WHITE), (0.0, Color::BLACK)],
            angle: 0.0,
            scale: 1.0,
            style: GradientStyle::Linear,
            reverse: false,
            opacity_stops: vec![(0.0, 1.0), (1.0, 0.0)],
            midpoints: vec![0.25],
            offset: (0.0, 0.0),
            dither: false,
            align: true,
            interpolation: None,
        };
        let r = Ramp::new(&f).unwrap();
        // Unsorted stops are sorted; the midpoint puts 50 % gray at t = 0.25.
        assert!((r.sample(0.25)[0] - 0.5).abs() < 1e-5);
        assert!((r.sample(0.25)[3] - 0.75).abs() < 1e-5);
        assert_eq!(r.sample(1.0), [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(midpoint_remap(0.3, 0.5), 0.3);
        assert!(Ramp::new(&Fill::Solid(Color::BLACK)).is_none());
    }

    #[test]
    fn render_handles_empty_and_degenerate_rects() {
        let f = Fill::gradient(vec![], 0.0, 0.0, GradientStyle::Angle, true);
        assert!(render(&f, Rect::new(0, 0, 0, 5), Rect::new(0, 0, 0, 0)).is_empty());
        let px = render(&f, Rect::new(0, 0, 3, 2), Rect::new(0, 0, 0, 0));
        assert_eq!(px.len(), 6);
    }
}
