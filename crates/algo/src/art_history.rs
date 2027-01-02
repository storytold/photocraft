//! Oriented history-state dabs: sample a snapshot patch, pose it along the stroke, and stamp.
//!
//! Tile processing reads each dab's rotated source straight from the history state, so a dab
//! that crosses a tile edge paints the same as an untiled pass. Scatter is seeded, so the same
//! stroke is replayable.

#![allow(clippy::needless_range_loop)]

use photocraft_color::{BlendMode, ColorMode, blend::blend_rgb};

mod tip_shape;
pub use tip_shape::{Ellipse, Picture, TipMask, TipShape};

/// Mixed with the stroke's own seed and the history-state index into the dab scatter, so strokes and snapshots diverge.
pub const RNG_SEED: u32 = 0xA7B1_57E0;

/// Largest number of dabs one stroke may emit.
pub const MAX_DABS: usize = 4096;

/// Largest coverage rectangle, in pixels, a stroke may allocate.
pub const MAX_COVERAGE: u64 = 4096 * 4096;

/// Why [`stamp`] refused to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StampError {
    /// A zero-sized buffer, no dabs, or nothing to cover.
    Empty,
    /// Source and destination disagree on channel count.
    Mismatched,
    /// The read/write window would exceed [`MAX_COVERAGE`].
    TooLarge,
}

/// Named dab layout. Multipliers are documented in the command params; keep them stable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    TightShort,
    TightMedium,
    TightLong,
    LooseMedium,
    LooseLong,
    Dab,
    TightCurl,
    LooseCurl,
}

impl Style {
    /// Parse a command-style identifier (`tightMedium`, …).
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "tightShort" => Self::TightShort,
            "tightMedium" => Self::TightMedium,
            "tightLong" => Self::TightLong,
            "looseMedium" => Self::LooseMedium,
            "looseLong" => Self::LooseLong,
            "dab" => Self::Dab,
            "tightCurl" => Self::TightCurl,
            "looseCurl" => Self::LooseCurl,
            _ => return None,
        })
    }

    /// Stable id used in command params.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TightShort => "tightShort",
            Self::TightMedium => "tightMedium",
            Self::TightLong => "tightLong",
            Self::LooseMedium => "looseMedium",
            Self::LooseLong => "looseLong",
            Self::Dab => "dab",
            Self::TightCurl => "tightCurl",
            Self::LooseCurl => "looseCurl",
        }
    }

    fn spacing_mul(self) -> f32 {
        match self {
            Self::TightShort => 0.35,
            Self::TightMedium => 0.55,
            Self::TightLong => 0.85,
            Self::LooseMedium => 0.70,
            Self::LooseLong => 1.10,
            Self::Dab => 1.60,
            Self::TightCurl => 0.50,
            Self::LooseCurl => 0.80,
        }
    }

    fn scatter_mul(self) -> f32 {
        match self {
            Self::TightShort => 0.00,
            Self::TightMedium => 0.00,
            Self::TightLong => 0.05,
            Self::LooseMedium => 0.45,
            Self::LooseLong => 0.70,
            Self::Dab => 0.10,
            Self::TightCurl => 0.05,
            Self::LooseCurl => 0.40,
        }
    }

    fn curl_deg(self) -> f32 {
        match self {
            Self::TightCurl => 18.0,
            Self::LooseCurl => 28.0,
            _ => 0.0,
        }
    }

    fn size_mul(self) -> f32 {
        match self {
            Self::TightShort => 0.7,
            Self::TightMedium => 0.9,
            Self::TightLong => 1.1,
            Self::LooseMedium => 1.0,
            Self::LooseLong => 1.2,
            Self::Dab => 1.0,
            Self::TightCurl => 0.9,
            Self::LooseCurl => 1.1,
        }
    }

    /// Path length of a generated stroke at a 10 px tip (#18336), from its first dab's centre to
    /// its last: Short : Medium : Long is about 1 : 2 : 4, Tight and Loose run as long, and Dab is
    /// a single dab.
    fn stroke_len_10(self) -> f32 {
        match self {
            Self::TightShort => 22.0,
            Self::TightMedium => 47.0,
            Self::TightLong => 97.0,
            Self::LooseMedium => 51.0,
            Self::LooseLong => 108.0,
            Self::Dab => 0.0,
            Self::TightCurl => 87.0,
            Self::LooseCurl => 87.0,
        }
    }

    /// Largest turn, in radians, a step of a generated stroke takes off its way: Tight strokes
    /// kink, Loose ones run nearly straight.
    fn wiggle(self) -> f32 {
        match self {
            Self::TightShort => 0.35,
            Self::TightMedium => 0.25,
            Self::TightLong => 0.45,
            Self::LooseMedium | Self::LooseLong => 0.06,
            Self::Dab => 0.0,
            Self::TightCurl | Self::LooseCurl => 0.05,
        }
    }

    /// How far a curl turns over its whole length, in radians: Tight Curl a hook of half a
    /// turn, Loose Curl a shallow arc. The other Styles follow the source instead.
    fn turn(self) -> f32 {
        match self {
            Self::TightCurl => std::f32::consts::PI,
            Self::LooseCurl => std::f32::consts::FRAC_PI_3,
            _ => 0.0,
        }
    }
}

/// One posed dab in document pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dab {
    pub x: f32,
    pub y: f32,
    pub theta: f32,
    pub radius: f32,
    pub pressure: f32,
}

/// Spacing along the stroke, in pixels.
pub fn spacing_px(size: f32, area: f32, style: Style) -> Option<f32> {
    if !(size.is_finite() && area.is_finite()) || size <= 0.0 {
        return None;
    }
    let s = size * style.spacing_mul() * (0.25 + 0.02 * area);
    if s.is_finite() && s > 0.0 { Some(s) } else { None }
}

/// Reach of the painting around a stroke point: the stroke the generator starts there (its
/// longest path, #18336), half the larger of the tip and the posed dab, and the point's scatter,
/// plus a margin.
pub fn halo_radius(size: f32, style: Style) -> Option<i32> {
    if !size.is_finite() || size <= 0.0 {
        return None;
    }
    let reach = stroke_length(size, style)? * (1.0 + LENGTH_JITTER);
    let v = (size * style.size_mul().max(1.0) / 2.0 + reach + style.scatter_mul() * size + 2.0).ceil();
    if !v.is_finite() || v > 1_000_000.0 {
        return None;
    }
    Some(v as i32)
}

/// Side of the rotated source square (`ceil(size · size_mul) + 2`).
pub fn sample_side(size: f32, style: Style) -> Option<i32> {
    if !size.is_finite() || size <= 0.0 {
        return None;
    }
    let v = (size * style.size_mul()).ceil() + 2.0;
    if !v.is_finite() || v > 1_000_000.0 {
        return None;
    }
    Some(v as i32)
}

fn mix32(seed: u32, dab: u32, lane: u32) -> u32 {
    let mut x = seed ^ dab.wrapping_mul(0x9E37_79B9) ^ lane.wrapping_mul(0x85EB_CA6B);
    x = x.wrapping_add(0x9E37_79B9);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    x
}

fn signed01(seed: u32, dab: u32, lane: u32) -> f32 {
    let u = mix32(seed, dab, lane) >> 8;
    (u as f32) * (2.0 / 16_777_215.0) - 1.0
}

fn dab_radius(size: f32, style: Style) -> Option<f32> {
    let r = size * style.size_mul() * 0.5;
    if r.is_finite() && r > 0.0 { Some(r) } else { None }
}

/// Walk `points` and emit posed dabs. `seed` is typically [`RNG_SEED`] XOR the history index.
pub fn place_dabs(points: &[[f32; 2]], size: f32, area: f32, style: Style, seed: u32) -> Result<Vec<Dab>, StampError> {
    place_dabs_from_points(points.iter().map(|&[x, y]| [x, y, 1.0]), size, area, style, seed, PressureFor::default(), None)
}

/// Walk `[x, y, pressure]` events. Each event supplies one opacity multiplier for every dab it emits.
pub fn place_dabs_with_pressure(points: &[[f32; 3]], size: f32, area: f32, style: Style, seed: u32) -> Result<Vec<Dab>, StampError> {
    place_dabs_from_points(points.iter().copied(), size, area, style, seed, PressureFor { size: false, opacity: true }, None)
}

/// What an event's pressure scales in the dabs it emits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PressureFor {
    /// The dab's diameter: a lighter press paints smaller dabs (#18333). A generated stroke
    /// shrinks with it as a whole, its length in proportion to the pressure (#21963).
    pub size: bool,
    /// The dab's opacity (#18334).
    pub opacity: bool,
}

/// Walk `[x, y, pressure]` events. Each event's pressure scales what `scales` names in every dab
/// it emits; spacing and scatter stay those of the full tip.
pub fn place_dabs_with_pressure_for(points: &[[f32; 3]], size: f32, area: f32, style: Style, seed: u32, scales: PressureFor) -> Result<Vec<Dab>, StampError> {
    place_dabs_from_points(points.iter().copied(), size, area, style, seed, scales, None)
}

/// The distance to the next dab of a tapered path at `pressure`: `spacing` scaled by it, at least
/// 1 px (or `spacing`, when that is shorter).
fn tapered_spacing(spacing: f32, pressure: f32) -> f32 {
    (spacing * pressure.clamp(0.0, 1.0)).max(spacing.min(1.0))
}

/// Estimate how far, from 0 to 1, to widen a tapered path's spacing for the dab budget.
/// Placement can emit extra dabs when a shorter step consumes distance carried from a longer one.
fn taper_relief(points: &[[f32; 3]], spacing: f32) -> f32 {
    let (mut full, mut tapered) = (0.0f64, 0.0f64);
    for (a, b) in points.iter().zip(points.iter().skip(1)) {
        let len = f64::from((b[0] - a[0]).hypot(b[1] - a[1]));
        full += len / f64::from(spacing);
        tapered += len / f64::from(tapered_spacing(spacing, b[2]));
    }
    // A few dabs are spare: the first one, and what rounding adds.
    let room = (MAX_DABS - 8) as f64;
    if tapered <= room {
        0.0
    } else if full >= room {
        1.0
    } else {
        ((tapered - room) / (tapered - full)) as f32
    }
}

fn place_dabs_from_points(
    points: impl Iterator<Item = [f32; 3]>,
    size: f32,
    area: f32,
    style: Style,
    seed: u32,
    scales: PressureFor,
    // `Some(relief)`: each dab's pressure also scales its distance from the one before it (see
    // [`taper_relief`]) and its scatter.
    taper: Option<f32>,
) -> Result<Vec<Dab>, StampError> {
    let mut points = points.peekable();
    let first = points.next().ok_or(StampError::Empty)?;
    let spacing = spacing_px(size, area, style).ok_or(StampError::Empty)?;
    let radius = dab_radius(size, style).ok_or(StampError::TooLarge)?;
    let curl = style.curl_deg().to_radians();
    let scatter = style.scatter_mul();
    let mut out = Vec::new();
    let mut emit = |i: u32, x: f32, y: f32, tx: f32, ty: f32, pressure: f32| -> Result<(), StampError> {
        if !(x.is_finite() && y.is_finite() && tx.is_finite() && ty.is_finite() && pressure.is_finite()) {
            return Err(StampError::Empty);
        }
        let u = signed01(seed, i, 1);
        let v = signed01(seed, i, 2);
        let w = signed01(seed, i, 3);
        let reach = if taper.is_some() { pressure.clamp(0.0, 1.0) } else { 1.0 };
        let dx = scatter * size * u * reach;
        let dy = scatter * size * v * reach;
        let (cx, cy) = (x + dx, y + dy);
        if !(cx.is_finite() && cy.is_finite()) {
            return Err(StampError::TooLarge);
        }
        let theta = ty.atan2(tx) + (i as f32) * curl + scatter * w;
        if !theta.is_finite() {
            return Err(StampError::Empty);
        }
        if out.len() >= MAX_DABS {
            return Err(StampError::TooLarge);
        }
        let pressure = pressure.clamp(0.0, 1.0);
        out.push(Dab {
            x: cx,
            y: cy,
            theta,
            radius: if scales.size { radius * pressure } else { radius },
            pressure: if scales.opacity { pressure } else { 1.0 },
        });
        Ok(())
    };

    if !first[0].is_finite() || !first[1].is_finite() {
        return Err(StampError::Empty);
    }
    let (mut px, mut py) = (first[0], first[1]);
    let (mut tx, mut ty) = (1.0f32, 0.0f32);
    if let Some(second) = points.peek() {
        tx = second[0] - px;
        ty = second[1] - py;
        if tx == 0.0 && ty == 0.0 {
            tx = 1.0;
        }
    }
    emit(0, px, py, tx, ty, first[2])?;

    let mut carry = 0.0f32;
    let mut i = 1u32;
    let mut previous = first;
    for b in points {
        let a = previous;
        previous = b;
        if !(a[0].is_finite() && a[1].is_finite() && b[0].is_finite() && b[1].is_finite()) {
            return Err(StampError::Empty);
        }
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        if !len.is_finite() {
            return Err(StampError::Empty);
        }
        if len < 1.0e-6 {
            continue;
        }
        tx = dx;
        ty = dy;
        let mut consumed = 0.0f32;
        let step = match taper {
            Some(relief) if relief < 1.0 => {
                let near = tapered_spacing(spacing, b[2]);
                near + (spacing - near) * relief
            }
            _ => spacing,
        };
        while carry + (len - consumed) >= step {
            // A tapered step can be shorter than what was carried: the dab is then due at once.
            let need = (step - carry).max(0.0);
            if !need.is_finite() {
                return Err(StampError::Empty);
            }
            consumed += need;
            if consumed > len {
                break;
            }
            let t = consumed / len;
            px = a[0] + dx * t;
            py = a[1] + dy * t;
            emit(i, px, py, tx, ty, b[2])?;
            i = i.saturating_add(1);
            carry = 0.0;
        }
        carry += len - consumed;
        if !carry.is_finite() {
            return Err(StampError::Empty);
        }
    }
    if out.is_empty() { Err(StampError::Empty) } else { Ok(out) }
}

/// Largest number of dabs the stroke generator may emit for one command: every anchor's
/// stroke at its longest.
pub const MAX_GENERATED_DABS: usize = MAX_DABS * 64;

/// Largest number of strokes one press's burst starts.
pub const MAX_BURST: usize = 150;

/// A generated stroke's length varies by up to this fraction, click to click.
const LENGTH_JITTER: f32 = 0.08;

/// Largest tip whose strokes were measured, in pixels.
const MEASURED_TIP: f32 = 40.0;

/// Path length of a stroke the generator paints with a `size` px tip: the Style's length at
/// 10 px, growing about as `size^0.75` (doubling the tip makes it less than twice as long) up to
/// [`MEASURED_TIP`] and more slowly, as `size^0.6`, beyond it. The painted mark is a tip diameter
/// longer.
pub fn stroke_length(size: f32, style: Style) -> Option<f32> {
    if !size.is_finite() || size <= 0.0 {
        return None;
    }
    let len = style.stroke_len_10() * (size.min(MEASURED_TIP) / 10.0).powf(0.75) * (size / MEASURED_TIP).max(1.0).powf(0.6);
    len.is_finite().then_some(len)
}

/// Area / tip from which a burst has the full count of every Style (#31200).
const FULL_BURST_RATIO: f32 = 5.0;

/// How many strokes a press's burst starts inside the Area circle: one at Area 0, more the larger
/// Area is against the tip. From [`FULL_BURST_RATIO`] tips on, every Style starts the same
/// number. Below it the strokes fall away steeply, those of the curls more than the others: a
/// 21 px tip at Area 50 starts about four strokes, or a single curl (#31200). Between the measured
/// tips and Areas the law is a fit; Dab's count with a large tip was not measured and stays linear.
pub fn burst_count(size: f32, area: f32, style: Style) -> usize {
    if !(size.is_finite() && area.is_finite()) || size <= 0.0 || area <= 0.0 {
        return 1;
    }
    let ratio = area / size;
    let fall = if style == Style::Dab {
        0
    } else if style.turn() != 0.0 {
        4
    } else {
        2
    };
    let n = (7.0 * ratio * (ratio / FULL_BURST_RATIO).min(1.0).powi(fall)).round();
    if n.is_finite() { (n as usize).clamp(1, MAX_BURST) } else { 1 }
}

/// Spread (sigma, px) of the Gaussian average that gives a stroke its one colour.
pub fn colour_sigma(size: f32) -> f32 {
    0.15 * size + 0.8
}

/// How far a generated stroke runs before it turns again: this gives the strokes their shape. It
/// is that of the full tip, at least 1 px; a lighter press scales it with the pressure.
fn turn_step(size: f32) -> f32 {
    (0.7 * size).max(1.0)
}

/// The size and Spacing of the tip generated strokes are painted with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tip {
    /// Diameter in pixels.
    pub size: f32,
    /// Distance between the dabs along a stroke, as a fraction of the diameter it counts from
    /// (#31192).
    pub spacing: f32,
    /// The diameter Spacing counts from, as a fraction of `size`: a flattened tip's short axis, as
    /// with the other brushes, or 1.
    pub across: f32,
}

impl Tip {
    /// Distance between the dabs of a full press's stroke, in pixels: the tip's Spacing, at least
    /// 1 px, and wide enough that the longest stroke of `style` takes at most `max_dabs` dabs.
    fn dab_step(self, style: Style, max_dabs: usize) -> Option<f32> {
        let longest = stroke_length(self.size, style)? * (1.0 + LENGTH_JITTER);
        // Two of them are the dabs at the stroke's ends.
        let fewest = longest / max_dabs.saturating_sub(2).max(1) as f32;
        let step = (self.spacing * self.across * self.size).max(1.0).max(fewest);
        (self.spacing.is_finite() && self.across.is_finite() && step.is_finite()).then_some(step)
    }
}

/// One stroke the generator made: its dabs are `dabs[first..first + len]` of [`Generated::dabs`],
/// it starts at `start` and is painted in the source's colour averaged there with `sigma`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub start: [f32; 2],
    pub first: usize,
    pub len: usize,
    pub sigma: f32,
}

/// What [`generate_strokes`] makes: the strokes and all their dabs, in painting order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Generated {
    pub dabs: Vec<Dab>,
    pub strokes: Vec<Stroke>,
}

/// The way along the level line of the source's brightness at `(x, y)`, or `None` on a flat
/// source. `light` gives the brightness at a document point (`None` outside the source); the
/// gradient is read on a 7 x 7 grid within `reach`, from pairs of points on opposite sides, so a
/// missing side does not tilt it.
fn level_dir(light: &impl Fn(f32, f32) -> Option<f32>, x: f32, y: f32, reach: f32) -> Option<[f32; 2]> {
    let step = reach / 3.0;
    let (mut gx, mut gy, mut norm) = (0.0f64, 0.0f64, 0.0f64);
    for j in -3i32..=3 {
        for i in -3i32..=3 {
            // Each pair once: the upper half plane and the positive half of its axis.
            if j < 0 || (j == 0 && i <= 0) {
                continue;
            }
            let (ox, oy) = (i as f32 * step, j as f32 * step);
            let (Some(a), Some(b)) = (light(x + ox, y + oy), light(x - ox, y - oy)) else { continue };
            let d = f64::from(a - b);
            gx += d * f64::from(ox);
            gy += d * f64::from(oy);
            norm += 2.0 * f64::from(ox * ox + oy * oy);
        }
    }
    if norm <= 0.0 {
        return None;
    }
    let (gx, gy) = (gx / norm, gy / norm);
    let g = gx.hypot(gy);
    // Less than a hundredth of a level over 40 px: flat.
    if !g.is_finite() || g < 1.0e-6 {
        return None;
    }
    Some([(-gy / g) as f32, (gx / g) as f32])
}

/// `d` or its opposite, whichever runs with `along`.
fn orient(d: [f32; 2], along: [f32; 2]) -> [f32; 2] {
    if d[0] * along[0] + d[1] * along[1] < 0.0 { [-d[0], -d[1]] } else { d }
}

/// What every stroke of one command shares.
struct Tracer<'a, L: Fn(f32, f32) -> Option<f32>> {
    light: &'a L,
    size: f32,
    /// Distance between a full press's dabs, see [`Tip::dab_step`].
    dab_step: f32,
    /// See [`Tip::across`].
    across: f32,
    style: Style,
    seed: u32,
    scales: PressureFor,
    /// Which way curls turn: one side for the whole command.
    turn_sign: f32,
    out: Generated,
}

impl<L: Fn(f32, f32) -> Option<f32>> Tracer<'_, L> {
    /// Adds stroke number `idx`, starting at `start`. Its way follows the level lines of the
    /// source, running with `heading`; on a flat source it takes `fallback`. With size pressure
    /// the stroke of a lighter press is the full one scaled down: its dabs, their distance, its
    /// length and the spread of its colour average.
    fn trace(&mut self, idx: u32, start: [f32; 2], heading: [f32; 2], fallback: [f32; 2], pressure: f32) -> Result<(), StampError> {
        if !(start[0].is_finite() && start[1].is_finite() && pressure.is_finite()) {
            return Err(StampError::Empty);
        }
        let pressure = pressure.clamp(0.0, 1.0);
        let scale = if self.scales.size { pressure } else { 1.0 };
        let tip = self.size * scale;
        let radius = tip * 0.5;
        let opacity = if self.scales.opacity { pressure } else { 1.0 };
        let reach = (0.5 * self.size).max(4.0);
        // The full tip's length times the pressure, not the shorter tip's length: that one shrinks
        // more slowly than the tip.
        let full = stroke_length(self.size, self.style).ok_or(StampError::TooLarge)?;
        let len = full * scale * (1.0 + LENGTH_JITTER * signed01(self.seed, idx, 9));
        // The full tip's distance (with its 1 px floor) scaled by the pressure, like the length:
        // a floor on the pressed tip's own distance would space a light stroke's dabs further
        // apart than its tip shrank, and break it up.
        let step = turn_step(self.size) * scale;
        let every = self.dab_step * scale;
        let first = self.out.dabs.len();
        let mut dir = level_dir(self.light, start[0], start[1], reach).map_or(fallback, |d| orient(d, heading));
        let mut angle = dir[1].atan2(dir[0]);
        let (mut x, mut y) = (start[0], start[1]);
        let push = |out: &mut Generated, x: f32, y: f32, theta: f32| -> Result<(), StampError> {
            if !(x.is_finite() && y.is_finite()) {
                return Err(StampError::TooLarge);
            }
            if out.dabs.len() >= MAX_GENERATED_DABS {
                return Err(StampError::TooLarge);
            }
            out.dabs.push(Dab { x, y, theta, radius, pressure: opacity });
            Ok(())
        };
        push(&mut self.out, x, y, angle)?;
        let mut angle_at_end = angle;
        let turn = self.style.turn();
        let wiggle = self.style.wiggle();
        let mut walked = 0.0f32;
        // How far along the stroke its last dab lies.
        let mut last = 0.0f32;
        let mut k = 0u32;
        while walked + 1.0e-3 < len {
            let d = step.min(len - walked);
            k = k.saturating_add(1);
            let theta = if turn != 0.0 {
                // A curl starts along the level line and keeps turning to one side.
                angle += self.turn_sign * turn * d / len;
                angle
            } else {
                if let Some(level) = level_dir(self.light, x, y, reach) {
                    dir = orient(level, dir);
                    angle = dir[1].atan2(dir[0]);
                }
                angle + wiggle * signed01(self.seed, idx, 10u32.saturating_add(k))
            };
            // The dabs that lie on this piece of the way.
            while last + every <= walked + d {
                last += every;
                let along = last - walked;
                push(&mut self.out, x + along * theta.cos(), y + along * theta.sin(), theta)?;
            }
            x += d * theta.cos();
            y += d * theta.sin();
            walked += d;
            angle_at_end = theta;
        }
        // Dabs that touch make a line, which runs its whole length; separate ones keep their distance.
        // The dabs' step never goes below the full tip's 1 px, so neither does the width it is held to.
        if every <= (tip * self.across).max(scale) && len - last > 1.0e-3 * len {
            push(&mut self.out, x, y, angle_at_end)?;
        }
        let len = self.out.dabs.len() - first;
        self.out.strokes.push(Stroke { start, first, len, sigma: colour_sigma(tip) });
        Ok(())
    }
}

/// The strokes an Art History Brush press paints (#18336). The press point starts a burst:
/// [`burst_count`] strokes whose starts are spread over the Area circle around it (at Area 0 one
/// stroke, starting at the point). Every later stroke point that [`place_dabs`] would pose along
/// the path starts one more stroke. A stroke is a run of tip dabs [`stroke_length`] long, set
/// apart by the tip's Spacing, that follows the level lines of the source's brightness (`light`,
/// `None` outside the source); on a flat source its way is random. Each event's pressure scales
/// what `scales` names, as with [`place_dabs_with_pressure_for`]. The same arguments give the same
/// strokes.
pub fn generate_strokes(
    points: &[[f32; 3]],
    tip: Tip,
    area: f32,
    style: Style,
    seed: u32,
    scales: PressureFor,
    light: impl Fn(f32, f32) -> Option<f32>,
) -> Result<Generated, StampError> {
    generate(points, tip, area, style, seed, (scales, false), light)
}

/// [`generate_strokes`] for a path tapered by size pressure (#29342): where the pressure shrinks
/// the strokes, they also start closer together along the path and scatter less, so the narrow
/// parts stay as dense as the full ones. The burst's Area circle is no wider than the tip and
/// shrinks with the first point's pressure; on a flat source the burst's strokes run along the
/// path. Placement widens the spacing as needed for the [`MAX_DABS`] limit and retries up to the
/// full spacing if pressure changes emit more dabs than estimated. Without `scales.size` this is
/// [`generate_strokes`].
pub fn generate_tapered_strokes(
    points: &[[f32; 3]],
    tip: Tip,
    area: f32,
    style: Style,
    seed: u32,
    scales: PressureFor,
    light: impl Fn(f32, f32) -> Option<f32>,
) -> Result<Generated, StampError> {
    generate(points, tip, area, style, seed, (scales, true), light)
}

fn generate(
    points: &[[f32; 3]],
    tip: Tip,
    area: f32,
    style: Style,
    seed: u32,
    (scales, taper): (PressureFor, bool),
    light: impl Fn(f32, f32) -> Option<f32>,
) -> Result<Generated, StampError> {
    let size = tip.size;
    let relief = (taper && scales.size).then(|| taper_relief(points, spacing_px(size, area, style).unwrap_or(1.0)));
    // Posed with the raw pressure as opacity: [`Tracer::trace`] applies `scales` itself.
    let place = |relief| place_dabs_from_points(points.iter().copied(), size, area, style, seed, PressureFor { size: false, opacity: true }, relief);
    let mut anchors = place(relief);
    if let Some(relief) = relief
        && relief < 1.0
        && matches!(anchors, Err(StampError::TooLarge))
    {
        // Retry with wider spacing, retaining the taper in size and scatter even at full spacing.
        let wider = relief.midpoint(1.0);
        anchors = place(Some(wider));
        if wider < 1.0 && matches!(anchors, Err(StampError::TooLarge)) {
            anchors = place(Some(1.0));
        }
    }
    let anchors = anchors?;
    let first = *points.first().ok_or(StampError::Empty)?;
    // The burst's heading: the side every stroke of the click runs to along the level lines.
    let heading_angle = std::f32::consts::PI * signed01(seed, 0, 7);
    let heading = [heading_angle.cos(), heading_angle.sin()];
    let n = burst_count(size, area, style);
    // A narrow Spacing never makes a long press fail: its strokes share the dabs one command may emit.
    let strokes = n.saturating_add(anchors.len().saturating_sub(1)).max(1);
    let dab_step = tip.dab_step(style, MAX_GENERATED_DABS / strokes).ok_or(StampError::TooLarge)?;
    let mut tracer = Tracer {
        light: &light,
        size,
        dab_step,
        across: tip.across,
        style,
        seed,
        scales,
        turn_sign: if signed01(seed, 0, 8) < 0.0 { -1.0 } else { 1.0 },
        out: Generated::default(),
    };
    let r = area.max(0.0) / 2.0;
    // A tapered path's burst reaches no farther than the tip is wide, shrunk by its pressure: a
    // large Area against the tip would make the narrowed end the widest part.
    let r = if relief.is_some() { r.min(size / 2.0) * first[2].clamp(0.0, 1.0) } else { r };
    // A tapered path's burst runs along the path on a flat source: strokes going their own ways
    // would reach wider than the narrowed end.
    let along = relief.and_then(|_| anchors.first()).map(|a| [a.theta.cos(), a.theta.sin()]);
    const GOLDEN: f32 = 2.399_963_2;
    for i in 0..n {
        let idx = u32::try_from(i).unwrap_or(u32::MAX);
        // Evenly over the circle, the first at its centre: the click point.
        let d = r * (i as f32 / n as f32).sqrt();
        let a = i as f32 * GOLDEN + heading_angle + 0.3 * signed01(seed, idx, 5);
        let start = [first[0] + d * a.cos(), first[1] + d * a.sin()];
        // On a flat source each stroke takes its own way, a tapered path's the path's (`along`).
        let w = std::f32::consts::PI * signed01(seed, idx, 6);
        tracer.trace(idx, start, heading, along.unwrap_or([w.cos(), w.sin()]), first[2])?;
    }
    // The path's later stroke points: one stroke each, the first is the burst's.
    for (j, anchor) in anchors.iter().enumerate().skip(1) {
        let idx = u32::try_from(MAX_BURST + j).unwrap_or(u32::MAX);
        let tangent = [anchor.theta.cos(), anchor.theta.sin()];
        tracer.trace(idx, [anchor.x, anchor.y], tangent, tangent, anchor.pressure)?;
    }
    Ok(tracer.out)
}

/// Bounding rectangle of a dab, in document pixels (1 px of anti-alias slack).
pub fn dab_bounds(dab: &Dab) -> Option<(i32, i32, i32, i32)> {
    let r = dab.radius + 1.0;
    if !r.is_finite() {
        return None;
    }
    let x0 = (dab.x - r).floor();
    let y0 = (dab.y - r).floor();
    let x1 = (dab.x + r).ceil();
    let y1 = (dab.y + r).ceil();
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return None;
    }
    let clamp = |v: f32| v.clamp(i32::MIN as f32, i32::MAX as f32) as i32;
    Some((clamp(x0), clamp(y0), clamp(x1), clamp(y1)))
}

fn coverage_at(dab: &Dab, x: i32, y: i32, hardness: f32) -> f32 {
    let dx = x as f32 + 0.5 - dab.x;
    let dy = y as f32 + 0.5 - dab.y;
    let d = dx.hypot(dy);
    // A dab pressed down to nothing covers nothing, not half the pixel it is centred on.
    if !d.is_finite() || dab.radius <= 0.0 || d >= dab.radius + 0.5 {
        return 0.0;
    }
    let edge = (dab.radius + 0.5 - d).clamp(0.0, 1.0);
    let h = hardness.clamp(0.0, 1.0);
    let inner = dab.radius * h;
    let falloff = if d <= inner || dab.radius - inner < 1.0e-3 {
        1.0
    } else {
        let t = ((d - inner) / (dab.radius - inner)).clamp(0.0, 1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    };
    edge * falloff
}

fn pixel_index(x: usize, y: usize, w: usize, h: usize, ch: usize) -> Option<usize> {
    if x >= w || y >= h || ch == 0 {
        return None;
    }
    y.checked_mul(w)?.checked_add(x)?.checked_mul(ch)
}

fn origin_index(origin: (i32, i32), x: i32, y: i32, w: usize, h: usize, ch: usize) -> Option<usize> {
    let dx = x.checked_sub(origin.0)?;
    let dy = y.checked_sub(origin.1)?;
    pixel_index(usize::try_from(dx).ok()?, usize::try_from(dy).ok()?, w, h, ch)
}

fn floor_i32(v: f32) -> i32 {
    v.clamp(-2_147_483_648.0, 2_147_483_647.0).floor() as i32
}

struct SrcView<'a> {
    data: &'a [f32],
    w: usize,
    h: usize,
    origin: (i32, i32),
    ch: usize,
    alpha: Option<usize>,
}

fn sample_bilinear(src: SrcView<'_>, sx: f32, sy: f32, out: &mut [f32]) -> bool {
    let ch = src.ch;
    let alpha = src.alpha.filter(|&a| a < ch);
    if ch == 0 || out.len() < ch {
        return false;
    }
    let dst = &mut out[..ch];
    dst.fill(0.0);
    if !(sx.is_finite() && sy.is_finite()) {
        return false;
    }
    // `sx, sy` are continuous coordinates; pixel `i` has its centre at `i + 0.5`.
    let lx = sx - src.origin.0 as f32 - 0.5;
    let ly = sy - src.origin.1 as f32 - 0.5;
    if !(lx.is_finite() && ly.is_finite()) {
        return false;
    }
    let x0 = floor_i32(lx);
    let y0 = floor_i32(ly);
    let fx = (lx - x0 as f32).clamp(0.0, 1.0);
    let fy = (ly - y0 as f32).clamp(0.0, 1.0);
    let mut any = false;
    for (iy, wy) in [(0i32, 1.0 - fy), (1i32, fy)] {
        for (ix, wx) in [(0i32, 1.0 - fx), (1i32, fx)] {
            let wt = wx * wy;
            if wt <= 0.0 {
                continue;
            }
            let px = x0.saturating_add(ix);
            let py = y0.saturating_add(iy);
            if px < 0 || py < 0 {
                continue;
            }
            let (Ok(ux), Ok(uy)) = (usize::try_from(px), usize::try_from(py)) else { continue };
            let Some(base) = pixel_index(ux, uy, src.w, src.h, ch) else { continue };
            let Some(pxs) = src.data.get(base..base.saturating_add(ch)) else { continue };
            let coverage = alpha.and_then(|a| pxs.get(a)).copied().unwrap_or(1.0);
            for (c, (d, s)) in dst.iter_mut().zip(pxs.iter()).enumerate() {
                *d += *s * wt * if alpha.is_some_and(|a| c < a) { coverage } else { 1.0 };
            }
            any = true;
        }
    }
    if let Some(a) = alpha {
        let coverage = dst.get(a).copied().unwrap_or(0.0);
        for value in dst.iter_mut().take(a) {
            *value = if coverage > 0.0 { *value / coverage } else { 0.0 };
        }
    }
    any
}

fn rotated_source(dab: &Dab, x: i32, y: i32) -> (f32, f32) {
    let dx = x as f32 + 0.5 - dab.x;
    let dy = y as f32 + 0.5 - dab.y;
    let (c, s) = (dab.theta.cos(), dab.theta.sin());
    (dab.x + c * dx + s * dy, dab.y - s * dx + c * dy)
}

fn over_native(dst: &mut [f32], src: &[f32], k: f32, alpha: Option<usize>, lock: bool) {
    if k <= 0.0 {
        return;
    }
    match alpha {
        Some(a) => {
            let Some((&da, &sa0)) = dst.get(a).zip(src.get(a)) else { return };
            let sa = sa0 * k;
            let oa = sa + da * (1.0 - sa);
            if oa > 0.0 {
                for c in 0..a {
                    let Some(d) = dst.get_mut(c) else { continue };
                    let Some(&s) = src.get(c) else { continue };
                    *d = (s * sa + *d * da * (1.0 - sa)) / oa;
                }
            }
            if !lock && let Some(d) = dst.get_mut(a) {
                *d = oa;
            }
        }
        None => {
            for (d, s) in dst.iter_mut().zip(src.iter()) {
                *d += (*s - *d) * k;
            }
        }
    }
}

/// A Hue, Saturation, Color or Luminosity stroke in a Lab or CMYK document, worked on the
/// document's own channels (#18330).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeBlend {
    mode: BlendMode,
    space: ColorMode,
}

impl NativeBlend {
    /// `None` unless `mode` is one of the four and `space` is Lab or CMYK; the other pairs were
    /// not measured and keep the plain coverage mix.
    pub fn new(mode: BlendMode, space: ColorMode) -> Option<Self> {
        let ok_mode = matches!(mode, BlendMode::Hue | BlendMode::Saturation | BlendMode::Color | BlendMode::Luminosity);
        let ok_space = matches!(space, ColorMode::Lab | ColorMode::Cmyk);
        (ok_mode && ok_space).then_some(Self { mode, space })
    }

    /// Replace the colour channels of `sampled` (the history state's pixel) by the blend of the
    /// destination pixel `dst` (the base) with it. Over a partly transparent base the result
    /// fades to the plain source.
    fn apply(self, dst: &[f32], sampled: &mut [f32], alpha: Option<usize>) {
        let base_alpha = alpha.and_then(|a| dst.get(a)).copied().unwrap_or(1.0).clamp(0.0, 1.0);
        if base_alpha <= 0.0 {
            return;
        }
        let blended = match self.space {
            ColorMode::Lab => self.lab(dst, sampled),
            _ => self.cmyk(dst, sampled),
        };
        let Some(blended) = blended else { return };
        for (s, b) in sampled.iter_mut().zip(blended) {
            *s += (b - *s) * base_alpha;
        }
        if self.space == ColorMode::Cmyk
            && self.mode != BlendMode::Luminosity
            && let (Some(s), Some(&b)) = (sampled.get_mut(3), dst.get(3))
        {
            *s += (b - *s) * base_alpha;
        }
    }

    /// Lab: L from the source (Luminosity) or the base; a and b rescaled so that their larger
    /// magnitude equals the other pixel's (Hue keeps the source's direction at the base's
    /// strength, Saturation the base's at the source's).
    fn lab(self, dst: &[f32], src: &[f32]) -> Option<[f32; 3]> {
        let lab = |px: &[f32]| Some([*px.first()? * 100.0, *px.get(1)? * 255.0 - 128.0, *px.get(2)? * 255.0 - 128.0]);
        let (b, s) = (lab(dst)?, lab(src)?);
        let reach = |c: [f32; 3]| c[1].abs().max(c[2].abs());
        let scaled = |c: [f32; 3], to: f32| {
            let from = reach(c);
            let k = if from > 0.0 { to / from } else { 0.0 };
            [c[1] * k, c[2] * k]
        };
        let (l, ab) = match self.mode {
            BlendMode::Hue => (b[0], scaled(s, reach(b))),
            BlendMode::Saturation => (b[0], scaled(b, reach(s))),
            BlendMode::Color => (b[0], [s[1], s[2]]),
            _ => (s[0], [b[1], b[2]]),
        };
        Some([l / 100.0, (ab[0] + 128.0) / 255.0, (ab[1] + 128.0) / 255.0])
    }

    /// CMYK: the RGB blend formulas on the inverted C, M and Y. [`Self::apply`] takes K from the
    /// source in Luminosity, else from the base.
    fn cmyk(self, dst: &[f32], src: &[f32]) -> Option<[f32; 3]> {
        let inv = |px: &[f32]| Some([1.0 - *px.first()?, 1.0 - *px.get(1)?, 1.0 - *px.get(2)?]);
        let out = blend_rgb(self.mode, inv(dst)?, inv(src)?);
        Some([1.0 - out[0], 1.0 - out[1], 1.0 - out[2]])
    }
}

fn buf_len(w: usize, h: usize, ch: usize) -> Option<usize> {
    w.checked_mul(h)?.checked_mul(ch)
}

/// Parameters for [`stamp`].
pub struct StampParams<'a> {
    pub dest: &'a mut [f32],
    pub dest_w: usize,
    pub dest_h: usize,
    pub dest_origin: (i32, i32),
    pub src: &'a [f32],
    pub src_w: usize,
    pub src_h: usize,
    pub src_origin: (i32, i32),
    pub ch: usize,
    pub dabs: &'a [Dab],
    pub hardness: f32,
    pub opacity: f32,
    pub flow: f32,
    /// Tolerance as a fraction (Tolerance 50 % is `0.5`).
    pub tolerance: f32,
    /// Destination tile edge; `0` processes the whole buffer as one tile.
    pub tile: i32,
    pub selection: Option<&'a [f32]>,
    pub lock_transparent: bool,
    pub alpha: Option<usize>,
    /// White in the destination's colour channels: a stroke also starts where the destination is
    /// closer to it than Tolerance, and see-through pixels are compared as they look over it.
    /// `None` leaves both out.
    pub white: Option<&'a [f32]>,
}

fn dest_pixels(p: &StampParams<'_>) -> Result<u64, StampError> {
    let n = buf_len(p.dest_w, p.dest_h, p.ch).ok_or(StampError::TooLarge)?;
    if p.dest.len() < n {
        return Err(StampError::Empty);
    }
    let sn = buf_len(p.src_w, p.src_h, p.ch).ok_or(StampError::TooLarge)?;
    if p.src.len() < sn {
        return Err(StampError::Empty);
    }
    if p.ch == 0 || p.dest_w == 0 || p.dest_h == 0 {
        return Err(StampError::Empty);
    }
    Ok(n as u64)
}

fn tile_grid(w: usize, h: usize, origin: (i32, i32), tile: i32) -> Vec<(i32, i32, i32, i32)> {
    let (x0, y0) = origin;
    let x1 = x0.saturating_add(w.min(i32::MAX as usize) as i32);
    let y1 = y0.saturating_add(h.min(i32::MAX as usize) as i32);
    if tile <= 0 {
        return vec![(x0, y0, x1, y1)];
    }
    let mut tiles = Vec::new();
    let mut y = y0;
    while y < y1 {
        let ny = y.saturating_add(tile).min(y1);
        let mut x = x0;
        while x < x1 {
            let nx = x.saturating_add(tile).min(x1);
            tiles.push((x, y, nx, ny));
            x = nx;
        }
        y = ny;
    }
    tiles
}

/// Stamps `dab` into `rect` of the destination: a copy of the source turned by the dab's angle.
fn stamp_dab_on_rect(p: &mut StampParams<'_>, dab: &Dab, rect: (i32, i32, i32, i32), blend: Option<NativeBlend>) -> Result<u32, StampError> {
    let (x0, y0, x1, y1) = rect;
    if x1 <= x0 || y1 <= y0 {
        return Ok(0);
    }
    let Some(tw) = (x1 as i64 - x0 as i64).try_into().ok().filter(|w: &usize| *w > 0) else {
        return Err(StampError::TooLarge);
    };
    let Some(th) = (y1 as i64 - y0 as i64).try_into().ok().filter(|h: &usize| *h > 0) else {
        return Err(StampError::TooLarge);
    };
    let area = (tw as u64).saturating_mul(th as u64);
    if area > MAX_COVERAGE {
        return Err(StampError::TooLarge);
    }
    let n = tw.checked_mul(th).and_then(|m| m.checked_mul(p.ch)).ok_or(StampError::TooLarge)?;
    let mut local = vec![0.0f32; n];
    let mut cov = vec![0.0f32; tw.checked_mul(th).ok_or(StampError::TooLarge)?];
    // Copy dest tile into local.
    for y in y0..y1 {
        for x in x0..x1 {
            let lx = (x - x0) as usize;
            let ly = (y - y0) as usize;
            let Some(di) = origin_index(p.dest_origin, x, y, p.dest_w, p.dest_h, p.ch) else { continue };
            let Some(li) = pixel_index(lx, ly, tw, th, p.ch) else { continue };
            if let (Some(dst), Some(src)) = (local.get_mut(li..li + p.ch), p.dest.get(di..di + p.ch)) {
                dst.copy_from_slice(src);
            }
            if let Some(c) = cov.get_mut(ly.saturating_mul(tw).saturating_add(lx)) {
                *c = coverage_at(dab, x, y, p.hardness);
            }
        }
    }

    // The rotated read keeps the distance to the dab centre, so it stays inside the dab's bounds:
    // sample the source directly, whichever tile the destination pixel is in.
    let mut sampled = vec![0.0f32; p.ch];
    let mut written = 0u32;
    let k_stroke = (p.opacity * p.flow * dab.pressure).clamp(0.0, 1.0);
    for y in y0..y1 {
        for x in x0..x1 {
            let lx = (x - x0) as usize;
            let ly = (y - y0) as usize;
            let Some(&c) = cov.get(ly.saturating_mul(tw).saturating_add(lx)) else { continue };
            if c <= 0.0 {
                continue;
            }
            let mut k = c * k_stroke;
            if let Some(sel) = p.selection {
                let Some(si) = origin_index(p.dest_origin, x, y, p.dest_w, p.dest_h, 1) else { continue };
                let Some(&sv) = sel.get(si) else { continue };
                k *= sv.clamp(0.0, 1.0);
            }
            if k <= 0.0 {
                continue;
            }
            let (sx, sy) = rotated_source(dab, x, y);
            if !sample_bilinear(SrcView { data: p.src, w: p.src_w, h: p.src_h, origin: p.src_origin, ch: p.ch, alpha: p.alpha }, sx, sy, &mut sampled) {
                continue;
            }
            // Stamping a fully transparent sample leaves the pixel as it is.
            if p.alpha.is_some_and(|a| sampled.get(a).is_some_and(|&v| v == 0.0)) {
                continue;
            }
            let Some(li) = pixel_index(lx, ly, tw, th, p.ch) else { continue };
            let Some(dst) = local.get_mut(li..li + p.ch) else { continue };
            if p.lock_transparent && p.alpha.is_some_and(|a| dst.get(a).is_some_and(|&v| v <= 0.0)) {
                continue;
            }
            if let Some(b) = blend {
                b.apply(dst, &mut sampled, p.alpha);
            }
            over_native(dst, &sampled, k, p.alpha, p.lock_transparent);
            written = written.saturating_add(1);
        }
    }

    // Write the dest tile back.
    for y in y0..y1 {
        for x in x0..x1 {
            let lx = (x - x0) as usize;
            let ly = (y - y0) as usize;
            let Some(di) = origin_index(p.dest_origin, x, y, p.dest_w, p.dest_h, p.ch) else { continue };
            let Some(li) = pixel_index(lx, ly, tw, th, p.ch) else { continue };
            if let (Some(dst), Some(src)) = (p.dest.get_mut(di..di + p.ch), local.get(li..li + p.ch)) {
                dst.copy_from_slice(src);
            }
        }
    }
    Ok(written)
}

/// Paints one generated stroke's `dabs` into `rect` of the destination in `colour` (one pixel of
/// its channels). The dabs build up the stroke's own coverage first, which is then mixed in once, so
/// overlapping dabs never paint past the Opacity (#31192).
fn stamp_stroke_on_rect(p: &mut StampParams<'_>, dabs: &[Dab], tip: &TipShape, rect: (i32, i32, i32, i32), blend: Option<NativeBlend>, colour: &[f32]) -> u32 {
    let (x0, y0, x1, y1) = rect;
    let (Ok(w), Ok(h)) = (usize::try_from(i64::from(x1) - i64::from(x0)), usize::try_from(i64::from(y1) - i64::from(y0))) else { return 0 };
    // A fully transparent colour leaves the pixels as they are.
    let Some(colour) = colour.get(..p.ch).filter(|c| !p.alpha.is_some_and(|a| c.get(a).is_some_and(|&v| v == 0.0))) else { return 0 };
    // A stroke has one pressure: its event's.
    let Some(pressure) = dabs.first().map(|d| d.pressure) else { return 0 };
    if w == 0 || h == 0 {
        return 0;
    }
    let mut coverage = vec![0.0f32; w.saturating_mul(h)];
    let flow = p.flow.clamp(0.0, 1.0);
    for dab in dabs {
        let Some((bx0, by0, bx1, by1)) = tip.bounds(dab) else { continue };
        let (cx0, cx1) = (bx0.max(x0), bx1.min(x1));
        for y in by0.max(y0)..by1.min(y1) {
            for x in cx0..cx1 {
                let Some(c) = coverage.get_mut((y - y0) as usize * w + (x - x0) as usize) else { continue };
                *c += (1.0 - *c) * tip.coverage(dab, x, y, p.hardness) * flow;
            }
        }
    }

    let strength = (p.opacity * pressure).clamp(0.0, 1.0);
    let mut painted = vec![0.0f32; p.ch];
    let mut written = 0u32;
    for (row, y) in coverage.chunks_exact(w).zip(y0..y1) {
        for (&c, x) in row.iter().zip(x0..x1) {
            let mut k = c * strength;
            if let Some(sel) = p.selection {
                let Some(&sv) = origin_index(p.dest_origin, x, y, p.dest_w, p.dest_h, 1).and_then(|i| sel.get(i)) else { continue };
                k *= sv.clamp(0.0, 1.0);
            }
            if k <= 0.0 {
                continue;
            }
            let Some(i) = origin_index(p.dest_origin, x, y, p.dest_w, p.dest_h, p.ch) else { continue };
            let Some(dst) = p.dest.get_mut(i..i + p.ch) else { continue };
            if p.lock_transparent && p.alpha.is_some_and(|a| dst.get(a).is_some_and(|&v| v <= 0.0)) {
                continue;
            }
            painted.copy_from_slice(colour);
            if let Some(b) = blend {
                b.apply(dst, &mut painted, p.alpha);
            }
            over_native(dst, &painted, k, p.alpha, p.lock_transparent);
            written = written.saturating_add(1);
        }
    }
    written
}

/// The smallest rectangle around the bounds of `dabs`.
fn stroke_bounds(dabs: &[Dab], tip: &TipShape) -> Option<(i32, i32, i32, i32)> {
    dabs.iter().filter_map(|d| tip.bounds(d)).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
}

fn intersects(bounds: Option<(i32, i32, i32, i32)>, tile: (i32, i32, i32, i32)) -> bool {
    let Some((x0, y0, x1, y1)) = bounds else { return false };
    x0 < tile.2 && x1 > tile.0 && y0 < tile.3 && y1 > tile.1
}

/// Radius, in pixels, of the neighbourhood around a stroke's start that Tolerance measures.
const START_RADIUS: f32 = 2.5;

/// Keep the existing alpha threshold in working-space units. Colour distances use this same
/// scale, so their threshold is equivalent to Euclidean distance greater than Tolerance.
const TOLERANCE_SCALE: f32 = 0.6;

/// Alpha from which a pixel counts as opaque: full coverage, less only the rounding error of
/// interpolating it.
const OPAQUE: f32 = 1.0 - 1.0e-6;

/// What Tolerance measures around a stroke's start.
struct StartDiff {
    /// Mean difference between the source and the destination, in working-space units.
    source: f32,
    /// Whether colour contributes to `source`: colour has to exceed the threshold, while alpha-only
    /// changes may also meet it.
    colour: bool,
    /// Mean Euclidean distance between the destination and white, `None` where the near-white rule
    /// does not apply: no white given, or see-through pixels that are not composited over it.
    white: Option<f32>,
}

impl StartDiff {
    /// Whether a stroke starts here: far enough from the source, or close enough to white (#28459).
    fn starts(&self, tolerance: f32) -> bool {
        let threshold = tolerance * TOLERANCE_SCALE;
        self.source > threshold || (!self.colour && self.source == threshold) || self.white.is_some_and(|d| d < tolerance)
    }
}

/// Euclidean distance between the colour channels of `px` and `white`, `None` when `white` has
/// fewer channels.
fn white_distance(px: &[f32], white: &[f32], alpha: Option<usize>) -> Option<f32> {
    let mut sum = 0.0f32;
    for (i, &v) in px.iter().enumerate() {
        if alpha != Some(i) {
            let d = v - white.get(i)?;
            sum += d * d;
        }
    }
    Some(sum.sqrt())
}

/// Composite the colour channels of `px` over `white` and make it opaque (#28460).
fn flatten_over(px: &mut [f32], white: &[f32], alpha: usize) {
    let Some(coverage) = px.get(alpha).copied() else { return };
    for ((_, v), w) in px.iter_mut().enumerate().filter(|(i, _)| *i != alpha).zip(white) {
        *v = *v * coverage + w * (1.0 - coverage);
    }
    if let Some(a) = px.get_mut(alpha) {
        *a = 1.0;
    }
}

/// Mean differences around the dab's centre, where its stroke starts (working-space peak is 1).
/// Both pixels are composited over [`StampParams::white`] first, so transparency counts as the
/// colour it shows there. Without a white, or with transparent pixels locked, the difference
/// between `src` and `dest` is instead the larger of the scaled Euclidean colour distance and the
/// alpha change. Fully transparent source samples are left out; an entirely transparent start has
/// a mean of `0.0`.
fn start_diff(p: &StampParams<'_>, dab: &Dab) -> Option<StartDiff> {
    if !(dab.x.is_finite() && dab.y.is_finite()) {
        return None;
    }
    let x0 = floor_i32(dab.x - START_RADIUS);
    let y0 = floor_i32(dab.y - START_RADIUS);
    let x1 = floor_i32(dab.x + START_RADIUS).saturating_add(1);
    let y1 = floor_i32(dab.y + START_RADIUS).saturating_add(1);
    let mut sampled = vec![0.0f32; p.ch];
    let mut current = vec![0.0f32; p.ch];
    // Locked transparency was not measured and keeps its alpha threshold.
    let over = p.alpha.zip(p.white).filter(|(_, white)| !p.lock_transparent && white.len() >= p.ch.saturating_sub(1));
    // Avoid summation drift turning equal per-pixel distances into a larger neighbourhood mean.
    let mut sum = 0.0f64;
    let mut white_sum = p.white.map(|_| 0.0f64);
    let mut count = 0u32;
    let mut transparent = 0u32;
    let mut colour_contributes = false;
    for y in y0..y1 {
        for x in x0..x1 {
            // The history state at the same position, not the dab's rotated read.
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            if (cx - dab.x).hypot(cy - dab.y) > START_RADIUS {
                continue;
            }
            let Some(di) = origin_index(p.dest_origin, x, y, p.dest_w, p.dest_h, p.ch) else { continue };
            let Some(dst) = p.dest.get(di..di.saturating_add(p.ch)) else { continue };
            if !sample_bilinear(SrcView { data: p.src, w: p.src_w, h: p.src_h, origin: p.src_origin, ch: p.ch, alpha: p.alpha }, cx, cy, &mut sampled) {
                continue;
            }
            let nch = p.ch.min(dst.len()).min(sampled.len());
            if nch == 0 {
                continue;
            }
            if p.alpha.is_some_and(|a| sampled.get(a).is_some_and(|&v| v == 0.0)) {
                transparent = transparent.saturating_add(1);
                white_sum = None;
                continue;
            }
            let dst = if let Some((alpha, white)) = over {
                current.copy_from_slice(dst);
                flatten_over(&mut current, white, alpha);
                flatten_over(&mut sampled, white, alpha);
                current.as_slice()
            } else {
                dst
            };
            // Partly transparent pixels that are not composited keep the source rule alone.
            let opaque = p.alpha.is_none_or(|a| [dst.get(a), sampled.get(a)].into_iter().flatten().all(|&v| v >= OPAQUE));
            let to_white = p.white.filter(|_| opaque).and_then(|white| white_distance(dst, white, p.alpha));
            white_sum = white_sum.zip(to_white).map(|(sum, d)| sum + f64::from(d));
            let (mut colour, mut alpha) = (0.0f32, 0.0f32);
            for i in 0..nch {
                let Some((&s, &d)) = sampled.get(i).zip(dst.get(i)) else { continue };
                if p.alpha == Some(i) {
                    alpha = (s - d).abs();
                } else {
                    colour += (s - d) * (s - d);
                }
            }
            let colour = colour.sqrt() * TOLERANCE_SCALE;
            colour_contributes |= colour > alpha;
            sum += f64::from(colour.max(alpha));
            count = count.saturating_add(1);
        }
    }
    if count == 0 {
        // Stamping a fully transparent sample leaves the pixel as it is.
        return (transparent > 0).then_some(StartDiff { source: 0.0, colour: false, white: None });
    }
    let source = (sum / f64::from(count)) as f32;
    let white = white_sum.map(|sum| (sum / f64::from(count)) as f32);
    source.is_finite().then_some(StartDiff { source, colour: colour_contributes, white })
}

/// Stamp posed dabs into `dest`, tile by tile, reading `src` at each dab's rotated positions.
///
/// Sequential dabs overlap: dab *n* sees dab *n − 1*. Tolerance is decided where a dab starts
/// (around its centre), so a dab that starts on a changed area also paints the unchanged pixels
/// it reaches. Returns how many destination pixels were written (tolerance-skipped dabs count as
/// zero).
pub fn stamp(p: &mut StampParams<'_>) -> Result<u32, StampError> {
    stamp_blended(p, None)
}

/// [`stamp`] with each dab blended into the destination by `blend`, as a Hue, Saturation, Color or
/// Luminosity stroke (`None`: the plain Normal mix).
pub fn stamp_blended(p: &mut StampParams<'_>, blend: Option<NativeBlend>) -> Result<u32, StampError> {
    dest_pixels(p)?;
    if p.src_w == 0 || p.src_h == 0 {
        return Err(StampError::Empty);
    }
    if p.dabs.is_empty() {
        return Err(StampError::Empty);
    }
    let dest_area = (p.dest_w as u64).saturating_mul(p.dest_h as u64);
    if dest_area > MAX_COVERAGE {
        return Err(StampError::TooLarge);
    }
    let tiles = tile_grid(p.dest_w, p.dest_h, p.dest_origin, p.tile);
    let mut written = 0u32;
    let dabs: Vec<Dab> = p.dabs.to_vec();
    for dab in &dabs {
        let Some(bounds) = dab_bounds(dab) else { continue };
        if p.tolerance > 0.0 && start_diff(p, dab).is_some_and(|d| !d.starts(p.tolerance)) {
            continue;
        }
        let overlapping: Vec<(i32, i32, i32, i32)> = tiles.iter().copied().filter(|t| intersects(Some(bounds), *t)).collect();
        if overlapping.is_empty() {
            continue;
        }
        // Sequential tiles: each writes dest before the next dab. Parallel tiles of one dab do not
        // share destination pixels, so they can run independently; we still apply them in order
        // here so overlapping dabs stay deterministic.
        for tile in overlapping {
            let (bx0, by0, bx1, by1) = bounds;
            let dest_rect = (tile.0.max(bx0), tile.1.max(by0), tile.2.min(bx1), tile.3.min(by1));
            written = written.saturating_add(stamp_dab_on_rect(p, dab, dest_rect, blend)?);
        }
    }
    Ok(written)
}

/// The source's colour around `at`, averaged with a Gaussian of spread `sigma` (by coverage where
/// the source has alpha), or `None` where the source has nothing there. Wide kernels read a grid
/// of at most about 25 x 25 pixels.
fn stroke_colour(p: &StampParams<'_>, at: [f32; 2], sigma: f32) -> Option<Vec<f32>> {
    if !(at[0].is_finite() && at[1].is_finite() && sigma.is_finite()) || sigma <= 0.0 {
        return None;
    }
    let reach = 3.0 * sigma;
    let stride = ((reach / 12.0).ceil() as i32).max(1);
    let (x0, y0) = (floor_i32(at[0] - reach), floor_i32(at[1] - reach));
    let (x1, y1) = (floor_i32(at[0] + reach), floor_i32(at[1] + reach));
    let alpha = p.alpha.filter(|&a| a < p.ch);
    let mut sum = vec![0.0f64; p.ch];
    let mut weight = 0.0f64;
    let mut y = y0;
    while y <= y1 {
        let mut x = x0;
        while x <= x1 {
            let (dx, dy) = (x as f32 + 0.5 - at[0], y as f32 + 0.5 - at[1]);
            let w = f64::from((-(dx * dx + dy * dy) / (2.0 * sigma * sigma)).exp());
            if let Some(px) = origin_index(p.src_origin, x, y, p.src_w, p.src_h, p.ch).and_then(|i| p.src.get(i..i.saturating_add(p.ch))) {
                let coverage = f64::from(alpha.and_then(|a| px.get(a)).copied().unwrap_or(1.0));
                for (c, (acc, v)) in sum.iter_mut().zip(px).enumerate() {
                    *acc += w * f64::from(*v) * if alpha.is_some_and(|a| c < a) { coverage } else { 1.0 };
                }
                weight += w;
            }
            x = x.saturating_add(stride);
        }
        y = y.saturating_add(stride);
    }
    if weight <= 0.0 {
        return None;
    }
    let mut out: Vec<f32> = sum.iter().map(|v| (v / weight) as f32).collect();
    if let Some(a) = alpha {
        let coverage = out.get(a).copied().unwrap_or(0.0);
        for v in out.iter_mut().take(a) {
            *v = if coverage > 0.0 { *v / coverage } else { 0.0 };
        }
    }
    out.iter().all(|v| v.is_finite()).then_some(out)
}

/// Stamp generated `strokes` (their dabs are `p.dabs`, see [`generate_strokes`]) into `dest`,
/// each in one colour: the source averaged around the stroke's start (#18336), and with dabs of
/// the `tip`'s shape (`p.hardness` is that of a computed one, #31944). Tolerance is
/// decided once per stroke, where it starts; `blend` works as in [`stamp_blended`]. Returns how
/// many destination pixels were written.
pub fn stamp_strokes(p: &mut StampParams<'_>, strokes: &[Stroke], tip: &TipShape, blend: Option<NativeBlend>) -> Result<u32, StampError> {
    dest_pixels(p)?;
    if p.src_w == 0 || p.src_h == 0 || p.dabs.is_empty() || strokes.is_empty() {
        return Err(StampError::Empty);
    }
    let dest_area = (p.dest_w as u64).saturating_mul(p.dest_h as u64);
    if dest_area > MAX_COVERAGE {
        return Err(StampError::TooLarge);
    }
    let tiles = tile_grid(p.dest_w, p.dest_h, p.dest_origin, p.tile);
    let all: &[Dab] = p.dabs;
    let mut written = 0u32;
    for stroke in strokes {
        let Some(dabs) = all.get(stroke.first..stroke.first.saturating_add(stroke.len)) else { return Err(StampError::Mismatched) };
        let Some(head) = dabs.first() else { continue };
        // A start with no source pixel to compare (beyond the source's edge) changed nothing there.
        if p.tolerance > 0.0 && start_diff(p, head).is_none_or(|d| !d.starts(p.tolerance)) {
            continue;
        }
        let Some(colour) = stroke_colour(p, stroke.start, stroke.sigma) else { continue };
        let Some((bx0, by0, bx1, by1)) = stroke_bounds(dabs, tip) else { continue };
        for tile in &tiles {
            let rect = (tile.0.max(bx0), tile.1.max(by0), tile.2.min(bx1), tile.3.min(by1));
            if rect.0 < rect.2 && rect.1 < rect.3 && dabs.iter().any(|d| intersects(tip.bounds(d), rect)) {
                written = written.saturating_add(stamp_stroke_on_rect(p, dabs, tip, rect, blend, &colour));
            }
        }
    }
    Ok(written)
}

#[cfg(test)]
#[path = "art_history_pen_pressure_size_tests.rs"]
mod art_history_pen_pressure_size_tests;
#[cfg(test)]
#[path = "art_history_pressure_for_opacity_tests.rs"]
mod art_history_pressure_for_opacity_tests;
#[cfg(test)]
mod spacing_tests;
#[cfg(test)]
mod stroke_generator_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tolerance_distance_tests;
#[cfg(test)]
mod tolerance_near_white_tests;
#[cfg(test)]
mod tolerance_tests;
#[cfg(test)]
mod tolerance_transparency_tests;
