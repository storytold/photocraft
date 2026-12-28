//! Conservative continuation of an externally visible straight boundary between flat regions.
//! This is an opt-in geometric model, not a different source-patch scoring rule.
use photocraft_geom::Rect;
use photocraft_raster::{Cancelled, Interrupt};

/// A bounded masked region in an existing native-channel sampling window. Only `bounds` is
/// filled; callers supply the bounds of their mask, including its synthesis halo.
pub struct FlatEdgeInput<'a> {
    pub width: usize,
    pub height: usize,
    pub channels: usize,
    pub pixels: &'a [f32],
    pub mask: &'a [bool],
    pub bounds: Rect,
    /// Alpha is normalized independently of the colour model. Nonopaque or invalid alpha in
    /// the evidence or target rejects the model; hidden colours cannot establish an edge.
    pub alpha: Option<usize>,
}

struct Grid<'a> {
    input: &'a FlatEdgeInput<'a>,
    bounds: Rect,
    evidence: Rect,
    support: usize,
}

impl<'a> Grid<'a> {
    fn index(&self, x: i32, y: i32) -> Option<usize> {
        usize::try_from(y).ok()?.checked_mul(self.input.width)?.checked_add(usize::try_from(x).ok()?)
    }

    fn pixel(&self, x: i32, y: i32) -> Option<&'a [f32]> {
        let start = self.index(x, y)?.checked_mul(self.input.channels)?;
        self.input.pixels.get(start..start.checked_add(self.input.channels)?)
    }

    fn masked(&self, x: i32, y: i32) -> bool {
        self.index(x, y).and_then(|i| self.input.mask.get(i)).copied().unwrap_or(false)
    }

    fn trusted(&self, pixel: &[f32]) -> bool {
        pixel.iter().all(|v| v.is_finite()) && self.input.alpha.is_none_or(|a| pixel.get(a) == Some(&1.0))
    }

    fn constant(&self, rect: Rect) -> Option<&'a [f32]> {
        let first = self.pixel(rect.x0, rect.y0)?;
        if !self.trusted(first) {
            return None;
        }
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 {
                if self.masked(x, y) || self.pixel(x, y)? != first {
                    return None;
                }
            }
        }
        Some(first)
    }

    fn point(&self, x: i32, y: i32) -> [f64; 2] {
        [f64::from(x - self.evidence.x0) + 0.5, f64::from(y - self.evidence.y0) + 0.5]
    }
}

/// Whether a bounded mask has the simple connected support required by flat-edge continuation.
/// A synthesis halo can join separate dabs, so callers with original coverage check that mask too.
/// This is the same allocation-free row-span test as the fill's domain gate, not a general flood fill.
pub fn flat_edge_mask_supported(width: usize, height: usize, mask: &[bool], bounds: Rect) -> bool {
    let Some(cells) = width.checked_mul(height) else { return false };
    let (Ok(w), Ok(h)) = (i32::try_from(width), i32::try_from(height)) else { return false };
    if cells != mask.len()
        || bounds.is_empty()
        || bounds.width().max(bounds.height()) as usize > super::CompleteParams::default().refine_extent
        || bounds.intersect(&Rect::new(0, 0, w, h)) != bounds
    {
        return false;
    }
    let masked = |x: i32, y: i32| {
        usize::try_from(y)
            .ok()
            .and_then(|y| y.checked_mul(width))
            .and_then(|row| usize::try_from(x).ok().and_then(|x| row.checked_add(x)))
            .and_then(|index| mask.get(index))
            .copied()
            .unwrap_or(false)
    };
    let (mut previous, mut ended) = (None::<(i32, i32)>, false);
    for y in bounds.y0..bounds.y1 {
        let (mut span, mut gap) = (None::<(i32, i32)>, false);
        for x in bounds.x0..bounds.x1 {
            if masked(x, y) {
                if gap || ended {
                    return false;
                }
                span = Some(span.map_or((x, x), |(left, _)| (left, x)));
            } else if span.is_some() {
                gap = true;
            }
        }
        match (previous, span) {
            (Some((left, right)), Some((next_left, next_right))) if next_left > right + 1 || next_right + 1 < left => return false,
            (Some(_), None) => ended = true,
            (_, Some(_)) => previous = span,
            _ => {}
        }
    }
    previous.is_some()
}

#[derive(Default)]
struct Crossings {
    count: usize,
    sum: [f64; 2],
    squares: [f64; 3],
    direction: [f64; 2],
    extent: Option<([f64; 2], [f64; 2])>,
}

impl Crossings {
    fn add(&mut self, point: [f64; 2], direction: [f64; 2]) {
        self.count += 1;
        for i in 0..2 {
            self.sum[i] += point[i];
            self.direction[i] += direction[i];
        }
        self.squares[0] += point[0] * point[0];
        self.squares[1] += point[0] * point[1];
        self.squares[2] += point[1] * point[1];
        let (mut lo, mut hi) = self.extent.unwrap_or((point, point));
        for i in 0..2 {
            lo[i] = lo[i].min(point[i]);
            hi[i] = hi[i].max(point[i]);
        }
        self.extent = Some((lo, hi));
    }

    fn line(&self, support: usize) -> Option<Line> {
        let (lo, hi) = self.extent?;
        // One genuine exterior patch's span, not a lone crossing at the hole endpoint.
        if self.count < support || (hi[0] - lo[0]).max(hi[1] - lo[1]) < support.saturating_sub(1) as f64 {
            return None;
        }
        let n = self.count as f64;
        let centre = [self.sum[0] / n, self.sum[1] / n];
        let xx = self.squares[0] / n - centre[0] * centre[0];
        let xy = self.squares[1] / n - centre[0] * centre[1];
        let yy = self.squares[2] / n - centre[1] * centre[1];
        let angle = (2.0 * xy).atan2(xx - yy) * 0.5;
        let mut normal = [-angle.sin(), angle.cos()];
        let agreement = normal[0] * self.direction[0] + normal[1] * self.direction[1];
        if !agreement.is_finite() || agreement == 0.0 {
            return None;
        }
        if agreement < 0.0 {
            normal = [-normal[0], -normal[1]];
        }
        Some(Line { centre, normal })
    }
}

#[derive(Clone, Copy)]
struct Line {
    centre: [f64; 2],
    normal: [f64; 2],
}

impl Line {
    fn coordinates(self, point: [f64; 2]) -> [f64; 2] {
        let delta = [point[0] - self.centre[0], point[1] - self.centre[1]];
        [delta[0] * self.normal[0] + delta[1] * self.normal[1], -delta[0] * self.normal[1] + delta[1] * self.normal[0]]
    }
}

struct Model<'a> {
    colours: [&'a [f32]; 2],
    line: Line,
}

fn label(pixel: &[f32], colours: [&[f32]; 2]) -> Option<usize> {
    colours.iter().position(|colour| pixel == *colour)
}

fn crossings(grid: &Grid<'_>, colours: [&[f32]; 2]) -> Crossings {
    let mut crossings = Crossings::default();
    let r = grid.evidence;
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            if grid.bounds.contains(x, y) || grid.masked(x, y) {
                continue;
            }
            let Some(first) = grid.pixel(x, y).and_then(|p| label(p, colours)) else { continue };
            for (dx, dy) in [(1, 0), (0, 1)] {
                let (nx, ny) = (x + dx, y + dy);
                if !r.contains(nx, ny) || grid.bounds.contains(nx, ny) || grid.masked(nx, ny) {
                    continue;
                }
                if grid.pixel(nx, ny).and_then(|p| label(p, colours)).is_some_and(|next| next != first) {
                    let mut point = grid.point(x, y);
                    point[0] += f64::from(dx) * 0.5;
                    point[1] += f64::from(dy) * 0.5;
                    let sign = if first == 0 { 1.0 } else { -1.0 };
                    crossings.add(point, [f64::from(dx) * sign, f64::from(dy) * sign]);
                }
            }
        }
    }
    crossings
}

fn supported(grid: &Grid<'_>, model: &Model<'_>, ctl: &Interrupt) -> Result<bool, Cancelled> {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for y in grid.bounds.y0..grid.bounds.y1 {
        ctl.check()?;
        for x in grid.bounds.x0..grid.bounds.x1 {
            if grid.masked(x, y) {
                let p = model.line.coordinates(grid.point(x, y));
                for i in 0..2 {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
            }
        }
    }
    // An extended occlusion has a body between its caps; a broad or round hole does not.
    let cap = (hi[0] - lo[0] + 1.0) * 0.5;
    if !cap.is_finite() || hi[1] - lo[1] <= 2.0 * cap {
        return Ok(false);
    }
    for y in grid.evidence.y0..grid.evidence.y1 {
        ctl.check()?;
        for x in grid.evidence.x0..grid.evidence.x1 {
            let Some(pixel) = grid.pixel(x, y).filter(|p| grid.trusted(p)) else { return Ok(false) };
            if grid.masked(x, y) {
                continue;
            }
            let p = model.line.coordinates(grid.point(x, y));
            match label(pixel, model.colours) {
                Some(side) if (side == 0 && p[0] >= 0.0) || (side == 1 && p[0] <= 0.0) => return Ok(false),
                // A different colour in the unmasked body is a visible junction or texture,
                // not evidence for two flat regions. End-cap occluders are left untouched.
                None if p[1] > lo[1] + cap && p[1] < hi[1] - cap => return Ok(false),
                _ => {}
            }
        }
    }
    Ok(true)
}

fn candidate<'a>(grid: &Grid<'a>, vertical: bool, ctl: &Interrupt) -> Result<Option<Model<'a>>, Cancelled> {
    let (b, r) = (grid.bounds, grid.evidence);
    let strips = if vertical {
        [Rect::new(r.x0, b.y0, b.x0, b.y1), Rect::new(b.x1, b.y0, r.x1, b.y1)]
    } else {
        [Rect::new(b.x0, r.y0, b.x1, b.y0), Rect::new(b.x0, b.y1, b.x1, r.y1)]
    };
    let (Some(first), Some(second)) = (grid.constant(strips[0]), grid.constant(strips[1])) else { return Ok(None) };
    if first == second {
        return Ok(None);
    }
    let colours = [first, second];
    let Some(line) = crossings(grid, colours).line(grid.support) else { return Ok(None) };
    let model = Model { colours, line };
    Ok(supported(grid, &model, ctl)?.then_some(model))
}

fn same_fill(grid: &Grid<'_>, first: &Model<'_>, second: &Model<'_>) -> bool {
    for y in grid.bounds.y0..grid.bounds.y1 {
        for x in grid.bounds.x0..grid.bounds.x1 {
            if grid.masked(x, y) {
                let point = grid.point(x, y);
                let a = usize::from(first.line.coordinates(point)[0] > 0.0);
                let b = usize::from(second.line.coordinates(point)[0] > 0.0);
                if first.colours[a] != second.colours[b] {
                    return false;
                }
            }
        }
    }
    true
}

/// Continue two exactly flat regions only when exterior crossings and both flanks agree on
/// a straight boundary. Otherwise return `None` without modifying pixels. Native channels
/// are copied, never interpreted as sRGB. The original patch completion remains the fallback.
///
/// Analysis is limited to the existing refinement extent plus one patch of evidence. No
/// full-window colour histogram, donor blacklist or input-sized geometry is constructed.
pub fn flat_edge_fill(input: &FlatEdgeInput<'_>, ctl: &Interrupt) -> Result<Option<Vec<f32>>, Cancelled> {
    ctl.check()?;
    let Some(cells) = input.width.checked_mul(input.height) else { return Ok(None) };
    if input.channels == 0
        || cells != input.mask.len()
        || cells.checked_mul(input.channels) != Some(input.pixels.len())
        || input.alpha.is_some_and(|a| a >= input.channels)
    {
        return Ok(None);
    }
    let (Ok(w), Ok(h)) = (i32::try_from(input.width), i32::try_from(input.height)) else { return Ok(None) };
    let options = super::CompleteParams::default();
    let b = input.bounds;
    if b.is_empty() || b.width().max(b.height()) as usize > options.refine_extent || b.intersect(&Rect::new(0, 0, w, h)) != b {
        return Ok(None);
    }
    let support = options.patch_radius.saturating_mul(2).saturating_add(1);
    let Ok(pad) = i32::try_from(support) else { return Ok(None) };
    // All flank strips must exist. Clipping one would turn missing evidence into confidence.
    let evidence = Rect::new(b.x0.saturating_sub(pad), b.y0.saturating_sub(pad), b.x1.saturating_add(pad), b.y1.saturating_add(pad));
    if evidence.intersect(&Rect::new(0, 0, w, h)) != evidence {
        return Ok(None);
    }
    let grid = Grid { input, bounds: b, evidence, support };
    if !flat_edge_mask_supported(input.width, input.height, input.mask, b) {
        return Ok(None);
    }
    let Some(model) = find_model(&grid, ctl)? else { return Ok(None) };
    paint(&grid, &model, ctl)
}

fn find_model<'a>(grid: &Grid<'a>, ctl: &Interrupt) -> Result<Option<Model<'a>>, Cancelled> {
    let mut model = None::<Model<'_>>;
    for vertical in [true, false] {
        if let Some(next) = candidate(grid, vertical, ctl)? {
            if let Some(previous) = &model {
                // A diagonal boundary may be supported by both strip pairs. They must give
                // exactly the same native values at every target, including reversed labels.
                if !same_fill(grid, previous, &next) {
                    return Ok(None);
                }
            } else {
                model = Some(next);
            }
        }
    }
    Ok(model)
}

fn paint(grid: &Grid<'_>, model: &Model<'_>, ctl: &Interrupt) -> Result<Option<Vec<f32>>, Cancelled> {
    let (input, b) = (grid.input, grid.bounds);
    let mut output = Vec::new();
    if output.try_reserve_exact(input.pixels.len()).is_err() {
        return Ok(None);
    }
    output.extend_from_slice(input.pixels);
    for y in b.y0..b.y1 {
        ctl.check()?;
        for x in b.x0..b.x1 {
            if grid.masked(x, y) {
                let side = usize::from(model.line.coordinates(grid.point(x, y))[0] > 0.0);
                let Some(start) = grid.index(x, y).and_then(|i| i.checked_mul(input.channels)) else { return Ok(None) };
                let Some(pixel) = output.get_mut(start..start.saturating_add(input.channels)) else { return Ok(None) };
                pixel.copy_from_slice(model.colours[side]);
            }
        }
    }
    Ok(Some(output))
}

#[cfg(test)]
mod tests;
