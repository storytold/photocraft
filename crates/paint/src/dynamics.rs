//! From input points to dabs: smoothing, brush pose, path walking (spacing, airbrush build-up) and
//! the per-dab dynamics (shape, scattering, transfer, colour, texture depth).
//!
//! Everything is incremental (feed points in any chunking, get the same dabs) and deterministic:
//! jitter comes from [`crate::rng`] keyed by the stroke seed and the step/dab index.

use photocraft_geom::Point;

use crate::brush::{BrushSettings, Control, Dynamic, MAX_BRUSH_SIZE, Smoothing};
use crate::rng::{rand_signed, rand01, stream};
use crate::{Dab, FineDab, StrokePoint};

/// Maximum pulled-string length at 100 % smoothing, in screen pixels: 150 px at 50 %, as measured
/// in the reference application (#11888).
pub const MAX_STRING_PX: f64 = 300.0;
/// How far exponential smoothing moves the brush towards the pointer per pointer sample, by
/// Smoothing amount, as measured in the reference application with pen samples 8, 16 and 32 ms
/// apart (the same pull at each: it counts samples, not time). Between the measured amounts the
/// pull is interpolated on a log scale; from 55 % or so on it stays at its floor.
const SMOOTHING_PULLS: [(f64, f64); 8] = [(0.01, 0.47), (0.03, 0.43), (0.05, 0.40), (0.10, 0.31), (0.25, 0.158), (0.50, 0.066), (0.75, 0.05), (1.0, 0.05)];
/// While the pointer brings no new position, Stroke Catch-Up takes one more step towards it every
/// this many milliseconds (measured: 6 steps in a 320 ms hold, 13 in 600 ms).
pub const CATCH_UP_STEP_MS: f64 = 50.0;
/// A mouse reports faster than the reference application reads it, and it reads the newest
/// position about once a frame: a mouse sample this soon (ms) after the last step only moves the
/// target. Pen samples each take their step (measured 8 ms apart). With moves 8 ms apart this
/// reproduces the lags and the wobble damping measured with a mouse (#17732).
pub const MOUSE_SAMPLE_MS: f64 = 16.0;
/// Most catch-up steps one report takes (a pointer held for minutes has caught up long before).
const MAX_CATCH_UP_STEPS: f64 = 400.0;

/// The fraction of the way to the pointer exponential smoothing moves per pointer sample at
/// `amount` (see [`SMOOTHING_PULLS`]). At 0 (or NaN) it is 1.0: no smoothing.
pub fn smoothing_pull(amount: f64) -> f64 {
    if amount.is_nan() || amount <= 0.0 {
        return 1.0;
    }
    let a = amount.min(1.0);
    let (first, last) = (SMOOTHING_PULLS[0], SMOOTHING_PULLS[SMOOTHING_PULLS.len() - 1]);
    if a <= first.0 {
        return first.1;
    }
    SMOOTHING_PULLS.windows(2).find(|w| a <= w[1].0).map_or(last.1, |w| {
        let f = (a - w[0].0) / (w[1].0 - w[0].0);
        (w[0].1.ln() + (w[1].1.ln() - w[0].1.ln()) * f).exp()
    })
}

/// With Spacing unchecked, one dab per this many milliseconds of stroke time, so faster strokes
/// space their dabs further apart (Photoshop: "the speed of the cursor determines the spacing").
pub const SPEED_SPACING_MS: f64 = 8.0;

/// Longest pixel-grid segment (in pixels) before falling back to distance spacing.
const MAX_GRID_STEPS: f64 = 1e7;
/// Widest gap (in pixels) [`PathWalker::bridge`] fills between two pixel-grid segments.
const MAX_BRIDGE: f64 = 4.0;

/// Densest speed spacing, in pixels between dabs (a slow, long stroke never floods the buffer).
const MIN_SPEED_STEP: f64 = 0.5;
/// Maximum airbrush catch-up dabs for one input segment.
const MAX_AIRBRUSH_DABS_PER_SEGMENT: usize = 512;
/// Most steps one distance-spaced segment emits: two far-apart points at a quarter-pixel spacing
/// would otherwise be billions of steps, all buffered before the first is drawn.
const MAX_DISTANCE_STEPS_PER_SEGMENT: usize = 1 << 20;
/// Most steps one stroke emits in total, over all its segments and spacing modes; later ones are
/// dropped (a real stroke is orders of magnitude shorter).
const MAX_STEPS_PER_STROKE: u64 = 1 << 21;
/// Bounds work on a hostile segment even when variable pitch prevents skipping rejected candidates.
const MAX_BACKGROUND_CANDIDATES_PER_SEGMENT: usize = 2 * MAX_DISTANCE_STEPS_PER_SEGMENT;
const MIN_BACKGROUND_GRID_STEP: f64 = 0.0001;
/// The shortest step, in document pixels, of a Block square smaller than a pixel: a screen pixel at 3200 % zoom.
const MIN_BLOCK_STEP: f64 = 1.0 / 32.0;
/// Relative slack at a segment's end for the Background Eraser's summed grid positions.
const GRID_END_SLACK: f64 = 1e-6;

/// The dab centre of the pixel-grid cell holding `v` (see [`PathWalker::pixel_grid`]): the
/// pixel's centre for `offset` 0.5, the nearest pixel corner for 0. A value within rounding
/// noise of a cell boundary counts as on it, so snapping and line stepping agree.
pub(crate) fn grid_cell(v: f64, offset: f64) -> f64 {
    let w = v - offset + 0.5;
    let w = if (w - w.round()).abs() < 1e-7 { w.round() } else { w };
    w.floor() + offset
}

#[inline]
fn lerp_pt(a: &StrokePoint, b: &StrokePoint, f: f64) -> StrokePoint {
    let ff = f as f32;
    StrokePoint {
        x: a.x + (b.x - a.x) * f,
        y: a.y + (b.y - a.y) * f,
        pressure: a.pressure + (b.pressure - a.pressure) * ff,
        pressure_present: if f <= 0.0 {
            a.pressure_present
        } else if f >= 1.0 {
            b.pressure_present
        } else {
            a.pressure_present || b.pressure_present
        },
        tilt_x: a.tilt_x + (b.tilt_x - a.tilt_x) * ff,
        tilt_y: a.tilt_y + (b.tilt_y - a.tilt_y) * ff,
        rotation: a.rotation + (b.rotation - a.rotation) * ff,
        // Resolve legacy presence from the original endpoint, before numeric interpolation
        // can turn an unknown zero into a nonzero residue.
        rotation_present: Some(if f <= 0.0 { a.rotation_present.unwrap_or(a.rotation != 0.0) } else { b.rotation_present.unwrap_or(b.rotation != 0.0) }),
        wheel: a.wheel + (b.wheel - a.wheel) * ff,
        time: a.time + (b.time - a.time) * f,
    }
}

// ---------------------------------------------------------------------------
// Smoothing
// ---------------------------------------------------------------------------

/// The smoothed brush moved `f` of the way from `brush` towards the pointer `p`. Its pose
/// (pressure, tilt, rotation, wheel) moves with it, so the lagging brush paints with the pose the
/// pen had along the way, not the pointer's newest one. Taking the pointer's pressure made a fast
/// stroke's lift thin the brush while it still trailed far behind, and the end catch-up a hairline
/// (#5713). Time is the pointer's.
fn pull(brush: &StrokePoint, p: &StrokePoint, f: f64) -> StrokePoint {
    let ff = f as f32;
    // Barrel rotation takes the shorter way round.
    let dr = (p.rotation - brush.rotation + 540.0).rem_euclid(360.0) - 180.0;
    StrokePoint {
        x: brush.x + (p.x - brush.x) * f,
        y: brush.y + (p.y - brush.y) * f,
        pressure: brush.pressure + (p.pressure - brush.pressure) * ff,
        pressure_present: brush.pressure_present || p.pressure_present,
        tilt_x: brush.tilt_x + (p.tilt_x - brush.tilt_x) * ff,
        tilt_y: brush.tilt_y + (p.tilt_y - brush.tilt_y) * ff,
        rotation: (brush.rotation + dr * ff).rem_euclid(360.0),
        // Availability belongs to this pointer, not the smoother's retained brush state.
        rotation_present: Some(p.rotation_present.unwrap_or(p.rotation != 0.0)),
        wheel: brush.wheel + (p.wheel - brush.wheel) * ff,
        time: p.time,
    }
}

/// Does the brush's pose (pressure, tilt, rotation, wheel) differ from `p`'s by more than `eps`?
/// [`pull`] moves the pose with the position, so a pen that only changes pressure or tilt in place
/// leaves the brush behind too (#7747).
fn pose_differs(brush: &StrokePoint, p: &StrokePoint, eps: f32) -> bool {
    let dr = (p.rotation - brush.rotation + 540.0).rem_euclid(360.0) - 180.0;
    (p.pressure - brush.pressure).abs() > eps
        || (p.tilt_x - brush.tilt_x).abs() > eps
        || (p.tilt_y - brush.tilt_y).abs() > eps
        || dr.abs() > eps
        || (p.wheel - brush.wheel).abs() > eps
}

/// Incremental stroke smoothing: exponential (with optional time-based catch-up) or pulled string.
#[derive(Clone, Debug)]
pub struct Smoother {
    cfg: Smoothing,
    zoom: f64,
    pos: Option<StrokePoint>,
    last_input: Option<StrokePoint>,
    /// Has time passed between two input points? Then the stroke is timed, and a later point
    /// with no time since the last one moves the brush no further (not by the untimed pull).
    timed: bool,
    /// Timed input: the pointer sample the brush steps towards. A sample's step goes towards the
    /// one before it, so the newest sample's step waits for the next report (measured: a released
    /// stroke ends one step short of where the last sample would have taken it).
    target: Option<StrokePoint>,
    /// Timed input: when the pointer last moved, and how many Stroke Catch-Up steps
    /// ([`CATCH_UP_STEP_MS`]) the brush has taken since.
    moved_at: f64,
    catch_up_steps: f64,
    /// Timed input: when the brush last took a sample's step (see [`MOUSE_SAMPLE_MS`]).
    stepped_at: f64,
}

impl Smoother {
    /// `zoom` is the view zoom (only used with `adjust_for_zoom`).
    pub fn new(cfg: &Smoothing, zoom: f32) -> Self {
        Self {
            cfg: cfg.clone(),
            zoom: f64::from(zoom.max(0.01)),
            pos: None,
            last_input: None,
            timed: false,
            target: None,
            moved_at: 0.0,
            catch_up_steps: 0.0,
            stepped_at: 0.0,
        }
    }

    fn active(&self) -> bool {
        self.cfg.enabled && self.cfg.amount > 0.0
    }

    /// Feed one input point; returns the brush positions to paint through. A point without pen
    /// pressure is a mouse sample (see [`Self::push_sample`]).
    pub fn push(&mut self, p: StrokePoint, out: &mut Vec<StrokePoint>) {
        self.push_sample(p, p.pressure_present, out);
    }

    /// [`Self::push`] for a point that came from a pen (`pen`) or a mouse, which the point itself
    /// no longer says once Brush Pose has given it a pressure.
    pub fn push_sample(&mut self, p: StrokePoint, pen: bool, out: &mut Vec<StrokePoint>) {
        // A point without a position is dropped: kept, it would make every later smoothed position NaN.
        if !(p.x.is_finite() && p.y.is_finite()) {
            return;
        }
        let prev_input = self.last_input.replace(p);
        if !self.active() {
            out.push(p);
            return;
        }
        let Some(pos) = self.pos else {
            self.pos = Some(p);
            (self.target, self.moved_at, self.stepped_at) = (Some(p), p.time, p.time);
            out.push(p);
            return;
        };
        let amount = f64::from(self.cfg.amount.clamp(0.0, 1.0));
        if self.cfg.pulled_string {
            let len = self.string_length();
            let (dx, dy) = (p.x - pos.x, p.y - pos.y);
            let d = (dx * dx + dy * dy).sqrt();
            if d > len {
                let k = (d - len) / d;
                let np = pull(&pos, &p, k);
                self.pos = Some(np);
                out.push(np);
            }
            return;
        }
        // Exponential, as measured in the reference application: each pointer sample moves the brush
        // `smoothing_pull` of the way towards the sample before it, whatever the time between them
        // (8 to 32 ms measured), so a fast stroke lags by samples, not by time. With Stroke
        // Catch-Up, every CATCH_UP_STEP_MS without a new position takes one more step. Input without
        // timestamps was never measured: it takes one step per point with the pull it always had.
        let dt = prev_input.map_or(0.0, |q| p.time - q.time);
        let still = prev_input.is_some_and(|q| q.x == p.x && q.y == p.y);
        if still && !self.cfg.catch_up {
            // Without Stroke Catch-Up the brush stops while the pointer pauses (Photoshop).
            return;
        }
        let has_time = dt > 0.0 && dt.is_finite();
        self.timed |= has_time;
        if !self.timed {
            let cur = pull(&pos, &p, 1.0 - amount.min(0.95));
            self.pos = Some(cur);
            out.push(cur);
            // The newest sample, so the first timed step heads on from it.
            (self.target, self.moved_at, self.stepped_at) = (Some(p), p.time, p.time);
            return;
        }
        // Every pen sample is a sample of its own: the canvas stamps the samples of one frame with
        // the frame's time, and a tablet reports several per frame. A mouse move is a new sample
        // once time has passed since the last move (and see MOUSE_SAMPLE_MS); the canvas repeats a
        // held position every frame while the brush catches up, and the next move can carry that
        // repeat's time.
        let since_move = p.time - self.moved_at;
        if !(if still { has_time } else { pen || (since_move > 0.0 && since_move.is_finite()) }) {
            // No time passed: the same report as the last one, so its position is the newest
            // sample without a step of its own.
            if !still {
                self.target = Some(p);
            }
            return;
        }
        let a = smoothing_pull(amount);
        let target = self.target.unwrap_or(p);
        // Stroke Catch-Up's steps for the time since the pointer last moved, towards where it was.
        let since = (p.time - self.moved_at) / CATCH_UP_STEP_MS;
        let due = if self.cfg.catch_up && since.is_finite() { since.floor().max(0.0) } else { 0.0 };
        let mut cur = pos;
        // At most MAX_CATCH_UP_STEPS per report; the rest of a long gap is skipped, not owed, so a
        // pointer held for minutes keeps stepping (and an airbrush keeps building up).
        for _ in 0..(due - self.catch_up_steps).clamp(0.0, MAX_CATCH_UP_STEPS) as usize {
            // A step taken while the pointer is held happens now: it carries this report's time, not
            // the older sample's it steps towards, so an airbrush's clock keeps running (a hold's first
            // interval was lost) and never runs back past the held points the walker is given.
            cur = StrokePoint { time: p.time, ..pull(&cur, &target, a) };
            out.push(cur);
        }
        self.catch_up_steps = self.catch_up_steps.max(due);
        if still {
            // The pose may still change in place (#7747): the next step takes it along.
            self.target = Some(p);
        } else {
            if pen || p.time - self.stepped_at >= MOUSE_SAMPLE_MS {
                cur = pull(&cur, &target, a);
                out.push(cur);
                self.stepped_at = p.time;
            }
            (self.target, self.moved_at, self.catch_up_steps) = (Some(p), p.time, 0.0);
        }
        self.pos = Some(cur);
    }

    /// Advance a held airbrush without letting its repeat timestamps switch
    /// the rest of the path to timed smoothing.
    fn hold_airbrush(&mut self, point: StrokePoint, steps: f64) -> StrokePoint {
        let point = StrokePoint { time: 0.0, ..point };
        self.last_input = Some(point);
        let Some(brush) = &mut self.pos else { return point };
        let per_step = smoothing_pull(f64::from(self.cfg.amount));
        let fraction = 1.0 - (1.0 - per_step).powf(steps.min(MAX_CATCH_UP_STEPS));
        if self.cfg.catch_up && !self.cfg.pulled_string {
            *brush = pull(brush, &point, fraction);
        } else {
            // A parked tip can still respond to changes in pen pressure.
            brush.pressure += (point.pressure - brush.pressure) * fraction as f32;
            brush.pressure_present |= point.pressure_present;
        }
        *brush
    }

    /// Is Stroke Catch-Up still pulling the brush towards a pointer that has stopped? Then the
    /// stroke needs time to keep passing (repeats of the last point) while the pointer is held.
    pub fn lagging(&self) -> bool {
        match (self.active() && self.cfg.catch_up && !self.cfg.pulled_string, self.pos, self.last_input) {
            (true, Some(pos), Some(last)) => (pos.x - last.x).abs() + (pos.y - last.y).abs() > 0.01 || pose_differs(&pos, &last, 1e-3),
            _ => false,
        }
    }

    /// Where smoothing has the brush now, once the stroke has begun.
    fn brush_position(&self) -> Option<StrokePoint> {
        self.pos
    }

    /// The string between the brush and the pointer: `(brush, pointer)` document positions while
    /// smoothing holds the brush back from the last input point, `None` when they coincide (or
    /// smoothing is off). The canvas draws it, as Photoshop does for Pulled String Mode.
    pub fn string(&self) -> Option<([f64; 2], [f64; 2])> {
        let (pos, last) = (self.pos?, self.last_input?);
        (self.active() && (pos.x != last.x || pos.y != last.y)).then_some(([pos.x, pos.y], [last.x, last.y]))
    }

    /// The length of Pulled String Mode's string, in document units: `amount × MAX_STRING_PX` screen pixels, over
    /// the view zoom with Adjust for Zoom.
    fn string_length(&self) -> f64 {
        let len = f64::from(self.cfg.amount.clamp(0.0, 1.0)) * MAX_STRING_PX;
        if self.cfg.adjust_for_zoom { len / self.zoom } else { len }
    }

    /// Pulled String Mode's string while the stroke runs: the brush end and the string length, in document units.
    /// The canvas rings the brush end with it from the press on, as the reference application does (#21276). `None`
    /// without Pulled String Mode, with smoothing off, or before the first point.
    pub fn pulled_string(&self) -> Option<([f64; 2], f64)> {
        let pos = self.pos.filter(|_| self.active() && self.cfg.pulled_string)?;
        Some(([pos.x, pos.y], self.string_length()))
    }

    /// End of stroke: with Catch-Up On Stroke End the brush finishes at the last pointer position
    /// and pose. Not in Pulled String Mode: the brush stays the string's length behind the pointer
    /// (measured, #11888).
    pub fn finish(&mut self, out: &mut Vec<StrokePoint>) {
        if !self.active() || !self.cfg.catch_up_on_end || self.cfg.pulled_string {
            return;
        }
        if let (Some(pos), Some(last)) = (self.pos, self.last_input)
            && (pos.x != last.x || pos.y != last.y || pose_differs(&pos, &last, 0.0))
        {
            self.pos = Some(last);
            out.push(last);
        }
    }
}

/// Smooth a whole point list with the brush's smoothing settings.
pub fn smooth_points(cfg: &Smoothing, zoom: f32, pts: &[StrokePoint]) -> Vec<StrokePoint> {
    let mut s = Smoother::new(cfg, zoom);
    let mut out = Vec::with_capacity(pts.len());
    for p in pts {
        s.push(*p, &mut out);
    }
    s.finish(&mut out);
    out
}

/// Longest straight piece, in pixels, a [`CornerCurve`] arc is split into.
const CURVE_STEP_PX: f64 = 2.0;
/// Most pieces one [`CornerCurve`] arc is split into.
const MAX_CURVE_STEPS: usize = 64;
/// Longest arc handle, as a multiple of the shorter chord at its point. Centripetal Catmull-Rom
/// handles can outgrow a short chord between two long ones, and a long chord's handle can swing
/// far out to meet the heading a short chord next to it sets. Capped by both chords at the point,
/// a short arc can't loop, and a corner is rounded only within its shorter leg: a small turn at
/// the end of a long, fast move bends the move's last few pixels, not hundreds of them.
const MAX_HANDLE_PER_CHORD: f64 = 1.5;

/// Rounds the corners of the pointer's path (#2138). Pointer samples arrive far apart on a fast
/// stroke (a touchpad or a 60 Hz pointer reports a fast circle a dozen times), and joining them
/// with straight lines turns a quick curve into a polygon. This joins them with a centripetal
/// Catmull-Rom spline instead: the path passes through every point, heading at each one along the
/// line from the point before it to the point after it, so the direction of travel never jumps
/// and each bend goes the way the samples around it go. Straight input stays straight.
///
/// It runs on the smoother's output, so above 0 % it joins the smoothed positions. There, as in
/// the reference application, a stretch between two points whose turns go opposite ways (a
/// zigzag's legs, the middle of an S) stays a straight line: the path is rounded only where it
/// keeps turning one way. At 0 % every stretch is rounded.
///
/// The arc into a point waits for the point after it, since that decides the heading there. The
/// live stroke's tail preview (`DabGenerator::finish` on a copy) draws that last arc, ending
/// along its chord, every frame, so the brush does not visibly trail the pointer by a sample. A
/// point that doesn't move (a held pointer repeating itself) and the end of the stroke draw the
/// waiting arc that same way at once. Guessing the heading at the newest point instead, without
/// waiting, put an S-bend into every arc whose guess the next sample proved wrong.
#[derive(Clone, Debug, Default)]
struct CornerCurve {
    /// The point before `prev`, which tells which way the path turns at `prev`.
    before: Option<StrokePoint>,
    /// Start of the arc that waits for the next point (with `pending`).
    prev: Option<StrokePoint>,
    /// The newest point.
    last: Option<StrokePoint>,
    /// The path's velocity (per unit of centripetal knot) at the start of the next arc, when it
    /// is already fixed: by the arc drawn into that point. `None` starts along the chord.
    start_vel: Option<(f64, f64)>,
    /// Length of the chord that ends where the next arc starts, which caps that arc's start
    /// handle (see [`MAX_HANDLE_PER_CHORD`]). `None`: no chord before it.
    start_chord: Option<f64>,
    /// The arc `prev` → `last` is not drawn yet.
    pending: bool,
    /// Longest leg time, in ms, that is still split into an arc. A longer leg stays one straight
    /// chord, so the walker's stalled-backlog guard sees the whole gap rather than one piece of it.
    max_gap_ms: Option<f64>,
    /// Draw a stretch straight where the turns at its ends go opposite ways (Smoothing above 0 %).
    /// So is the first stretch, which has no turn before it to go by, as in the reference.
    straight_at_flips: bool,
    /// Which way the path turns at `before` and at `prev` (see [`turn_sign`]), once known.
    turn_at_before: Option<i8>,
    turn_at_prev: Option<i8>,
}

/// Centripetal knot interval between two points: the square root of their distance.
fn knot(a: &StrokePoint, b: &StrokePoint) -> f64 {
    (b.x - a.x).hypot(b.y - a.y).sqrt()
}

/// Which way the path `a` → `b` → `c` turns at `b`: 1 or -1, or 0 when it goes straight on.
fn turn_sign(a: &StrokePoint, b: &StrokePoint, c: &StrokePoint) -> i8 {
    let (ux, uy, vx, vy) = (b.x - a.x, b.y - a.y, c.x - b.x, c.y - b.y);
    let cross = ux * vy - uy * vx;
    if cross.abs() <= 1e-9 * ux.hypot(uy) * vx.hypot(vy) {
        0
    } else if cross > 0.0 {
        1
    } else {
        -1
    }
}

impl CornerCurve {
    fn new(max_gap_ms: Option<f64>, straight_at_flips: bool) -> Self {
        Self { max_gap_ms, straight_at_flips, ..Self::default() }
    }

    /// Feed one point; appends the path points up to the newest one whose heading is known.
    fn push(&mut self, p: StrokePoint, out: &mut Vec<StrokePoint>) {
        let Some(b) = self.last else {
            self.last = Some(p);
            out.push(p);
            return;
        };
        let len = (p.x - b.x).hypot(p.y - b.y);
        if len <= 1e-9 {
            // Held still: the waiting arc ends here.
            self.finish(out);
            self.last = Some(p);
            out.push(p);
            return;
        }
        if self.max_gap_ms.is_some_and(|g| p.time - b.time > g) {
            // A long gap is one straight chord; the next arc starts along it.
            self.finish(out);
            let h = knot(&b, &p);
            self.start_vel = Some(((p.x - b.x) / h, (p.y - b.y) / h));
            self.start_chord = Some(len);
            self.last = Some(p);
            out.push(p);
            return;
        }
        if let (true, Some(a)) = (self.pending, self.prev) {
            let at_b = turn_sign(&a, &b, &p);
            let flips = self.straight_at_flips && self.turn_at_prev.is_none_or(|at_a| at_a != 0 && at_b != 0 && at_a != at_b);
            (self.turn_at_before, self.turn_at_prev) = (self.turn_at_prev, Some(at_b));
            if flips {
                // The turns at `a` and `b` go opposite ways: a straight stretch, and the next arc
                // sets off along it.
                out.push(b);
                let h = knot(&a, &b);
                self.start_vel = Some(((b.x - a.x) / h, (b.y - a.y) / h));
            } else {
                // Now the heading at `b` is known: along `a` → `p`, with centripetal weights.
                let (h0, h1) = (knot(&a, &b), knot(&b, &p));
                let v = |k: fn(&StrokePoint) -> f64| (k(&b) - k(&a)) / h0 - (k(&p) - k(&a)) / (h0 + h1) + (k(&p) - k(&b)) / h1;
                self.start_vel = Some(self.arc(a, b, Some(((v(|q| q.x), v(|q| q.y)), len)), out));
            }
            self.start_chord = Some((b.x - a.x).hypot(b.y - a.y));
        }
        self.before = self.prev;
        self.prev = Some(b);
        self.last = Some(p);
        self.pending = true;
    }

    /// Draws the waiting arc, with a natural end (see [`Self::arc`]). With
    /// [`Self::straight_at_flips`] it is straight when the path turned the other way at its start
    /// than just before (or hasn't turned yet): with no point after it, that is all there is to go by.
    fn finish(&mut self, out: &mut Vec<StrokePoint>) {
        if let (true, Some(a), Some(b)) = (self.pending, self.prev, self.last) {
            let flips = self.straight_at_flips
                && match (self.turn_at_before, self.turn_at_prev) {
                    (Some(z), Some(at_a)) => z != 0 && at_a != 0 && z != at_a,
                    (_, at_a) => at_a.is_none(),
                };
            if flips {
                out.push(b);
                let h = knot(&a, &b);
                self.start_vel = Some(((b.x - a.x) / h, (b.y - a.y) / h));
            } else {
                self.start_vel = Some(self.arc(a, b, None, out));
            }
            self.start_chord = Some((b.x - a.x).hypot(b.y - a.y));
        }
        self.pending = false;
    }

    /// The arc `a` → `b` leaving `a` at `start_vel` and arriving at velocity `end_vel` (with the
    /// length of the chord after `b`), as path points after `a` up to and including `b`; returns
    /// the velocity it arrives with. An end without a velocity (the stroke's first point, the
    /// newest one) is natural: it bends as the other end does, not straight along the chord,
    /// which put a slight S into the first arc.
    fn arc(&self, a: StrokePoint, b: StrokePoint, end_vel: Option<((f64, f64), f64)>, out: &mut Vec<StrokePoint>) -> (f64, f64) {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = dx.hypot(dy);
        let h = len.sqrt();
        // Bézier handles: a third of each end's derivative over this knot interval, capped by the
        // shorter chord at that end (this one, or its neighbour).
        let handle = |v: (f64, f64), other: Option<f64>| {
            let (x, y) = (v.0 * h / 3.0, v.1 * h / 3.0);
            let m = x.hypot(y);
            let cap = other.map_or(len, |o| len.min(o)) * MAX_HANDLE_PER_CHORD / 3.0;
            if m > cap && m.is_finite() { (x * cap / m, y * cap / m) } else { (x, y) }
        };
        // A natural end's derivative is (3·chord − m)/2, m the other end's, so the curve's second
        // derivative is zero there: as handles (a third of each), (chord − other handle)/2.
        let natural = |other: (f64, f64)| ((dx - other.0) / 2.0, (dy - other.1) / 2.0);
        let (s, e) = match (self.start_vel.map(|v| handle(v, self.start_chord)), end_vel.map(|(v, next)| handle(v, Some(next)))) {
            (Some(s), Some(e)) => (s, e),
            (Some(s), None) => (s, natural(s)),
            (None, Some(e)) => (natural(e), e),
            (None, None) => ((dx / 3.0, dy / 3.0), (dx / 3.0, dy / 3.0)),
        };
        let c1 = (a.x + s.0, a.y + s.1);
        let c2 = (b.x - e.0, b.y - e.1);
        // How far the handles sit off the chord: straight input stays a single straight piece.
        let off = |c: (f64, f64)| ((c.0 - a.x) * dy - (c.1 - a.y) * dx).abs() / len;
        let bend = off(c1).max(off(c2));
        let reach = s.0.hypot(s.1) + (c2.0 - c1.0).hypot(c2.1 - c1.1) + e.0.hypot(e.1);
        let n = ((reach / CURVE_STEP_PX).ceil() as usize).clamp(1, MAX_CURVE_STEPS);
        let arrive = (e.0 * 3.0 / h, e.1 * 3.0 / h);
        if bend.is_nan() || bend <= 0.05 || n == 1 {
            out.push(b);
            return arrive;
        }
        for i in 1..n {
            let f = i as f64 / n as f64;
            let g = 1.0 - f;
            let (w0, w1, w2, w3) = (g * g * g, 3.0 * g * g * f, 3.0 * g * f * f, f * f * f);
            // Only the position follows the arc; pose and time run evenly from `a` to `b`, barrel
            // rotation the shorter way round (as `pull` turns it), not back through 180° at 0°/360°.
            let x = w0 * a.x + w1 * c1.0 + w2 * c2.0 + w3 * b.x;
            let y = w0 * a.y + w1 * c1.1 + w2 * c2.1 + w3 * b.y;
            let dr = (b.rotation - a.rotation + 540.0).rem_euclid(360.0) - 180.0;
            let rotation = (a.rotation + dr * f as f32).rem_euclid(360.0);
            out.push(StrokePoint { x, y, rotation, ..lerp_pt(&a, &b, f) });
        }
        out.push(b);
        arrive
    }
}

// ---------------------------------------------------------------------------
// Path walking
// ---------------------------------------------------------------------------

/// One spacing (or airbrush time) step along the path.
#[derive(Clone, Copy, Debug)]
pub struct StepInput {
    pub point: StrokePoint,
    /// Visual (counter-clockwise, y-up) direction of travel in radians.
    pub direction: f32,
    pub initial_direction: f32,
    /// Sequential step number (0 = first).
    pub step: u64,
    /// Path length walked from the stroke's start to this step, in px: the polyline's own length,
    /// not the straight distance between dab centres, so a pointer that doubles back still adds to it.
    pub path: f64,
    /// Laid by the airbrush's clock (Build-up) rather than by distance along the path: the dabs
    /// a pointer held still keeps adding. Dodge's held build-up goes past its stroke's cap with
    /// these dabs only (#12682).
    pub timed: bool,
}

/// Walks a polyline and emits steps every `step_len(point)` pixels, plus airbrush steps in time.
#[derive(Clone, Debug)]
pub struct PathWalker {
    last: Option<StrokePoint>,
    /// Path distance from `last` to the next step.
    next_at: f64,
    min_distance_step: f64,
    /// First point, emitted lazily once the initial direction is known.
    pending_first: Option<StrokePoint>,
    /// Hold the first step until the path moves, so it has a direction (see `PathWalker::aim_first`).
    aim_first: bool,
    initial_dir: Option<f32>,
    dir: f32,
    step: u64,
    /// Length of the polyline up to `last`, in px.
    walked: f64,
    /// How far along its segment (from `last`) the last pixel-grid step was, in px: 0 once the
    /// segment has just begun, since the step then belongs to the segment before.
    cell_along: f64,
    /// Airbrush interval in ms (None = off).
    interval: Option<f64>,
    time_acc: f64,
    /// Speed spacing (Spacing unchecked): one step per this many ms of stroke time.
    speed: Option<f64>,
    speed_acc: f64,
    /// Pixel-grid stepping for small aliased tips: the dab-centre offset inside a pixel (see
    /// [`PathWalker::pixel_grid`]).
    grid: Option<f64>,
    /// The last pixel-grid step, on its grid cell, so the next segment joins it (#8040). Only pixel
    /// steps set it: speed spacing and airbrush build-up leave their gaps on purpose.
    cell: Option<StrokePoint>,
    /// Step on the stroke's last point too, where spacing left it (see [`PathWalker::end_step`]).
    end_step_tolerance: Option<f64>,
    /// Where the last step along the path was, for [`PathWalker::end_step`]. An airbrush dab short
    /// of a segment's end does not move it, so an end that spacing reached is not stepped twice.
    stepped: Option<(f64, f64)>,
    /// Maximum steps this stroke may emit (defaults to [`MAX_STEPS_PER_STROKE`]).
    max_steps: u64,
    /// Whether any due step was dropped because a step or airbrush budget ran out (not speed
    /// spacing's [`MIN_SPEED_STEP`] sub-pixel spatial density clamp).
    dropped: bool,
    /// Primary brush settings when driven by [`DabGenerator`], used to recognise terminal zero
    /// Size Fade steps so normal stroke fade-out is not reported as budget truncation.
    size_fade_brush: Option<std::sync::Arc<BrushSettings>>,
    /// Hold back a distance step that falls on the last point so far until the path runs past it
    /// (see [`DabGenerator::for_color_replacement`]).
    open_end: bool,
    /// The step [`PathWalker::open_end`] holds back, with the direction of travel and the path length
    /// ([`StepInput::path`]) it was due with.
    held: Option<(StrokePoint, f32, f64)>,
}

/// How close to the path's end, in pixels, a step counts as on it ([`PathWalker::open_end`]): the
/// summed `f32` spacing drifts, and a screen round trip moves the end by a fraction of a pixel.
const OPEN_END_SLACK: f64 = 1.0 / 256.0;

impl PathWalker {
    pub fn new(build_up_interval_ms: Option<f64>) -> Self {
        Self {
            last: None,
            next_at: 0.0,
            min_distance_step: 0.25,
            pending_first: None,
            aim_first: false,
            initial_dir: None,
            dir: 0.0,
            step: 0,
            walked: 0.0,
            cell_along: 0.0,
            interval: build_up_interval_ms,
            time_acc: 0.0,
            speed: None,
            speed_acc: 0.0,
            grid: None,
            cell: None,
            end_step_tolerance: None,
            stepped: None,
            max_steps: MAX_STEPS_PER_STROKE,
            dropped: false,
            size_fade_brush: None,
            open_end: false,
            held: None,
        }
    }

    fn would_emit(&self, point: StrokePoint, emitted_step: u64) -> bool {
        self.size_fade_brush.as_deref().is_none_or(|b| !is_zero_size_fade(b, point, emitted_step))
    }

    /// Override the total step budget ([`MAX_STEPS_PER_STROKE`]) for this stroke.
    #[must_use]
    pub fn with_max_steps(mut self, max_steps: u64) -> Self {
        self.max_steps = max_steps;
        self
    }

    /// Whether any due step was dropped because the per-segment or per-stroke step or airbrush
    /// budget ran out (excluding speed spacing's [`MIN_SPEED_STEP`] spatial density clamp).
    pub fn dabs_dropped(&self) -> bool {
        self.dropped
    }

    /// Wait with the first step while the path rests on its first point, for a tip that turns with the
    /// stroke: Smoothing repeats the press point before it moves on, and a step taken there has no
    /// direction (#35266). A stroke that never moves takes the step in [`PathWalker::finish`].
    fn aim_first(mut self) -> Self {
        self.aim_first = true;
        self
    }
    /// Also step on the stroke's last point when spacing did not land on it, so the stroke ends
    /// where the pointer did: the Eraser's Block, whose square follows the pointer's sub-pixel
    /// position (#17667).
    pub fn end_step(mut self) -> Self {
        self.end_step_tolerance = Some(0.0);
        self
    }

    /// Step pixel by pixel instead of by distance: one step per pixel along the segment's major
    /// axis, each at the dab centre (`offset` 0.5 for odd tip diameters, 0 for even ones, as
    /// `render::grid_center` snaps) of the pixel the segment's line crosses at that column (or
    /// row, when steep). A small aliased tip (the Pencil) then draws a clean 8-connected
    /// staircase: stepping by distance put two dabs in a row wherever the line crossed a pixel
    /// corner (#2139). The line is sampled where it really runs, not between the pixels holding
    /// the segment's ends, so a straight line split into pieces (by Smoothing, or the pointer
    /// samples of a ⇧-drag) paints the pixels of the whole line, whichever end it starts from
    /// (#6336).
    pub fn pixel_grid(mut self, offset: f64) -> Self {
        self.grid = Some(offset);
        self
    }

    /// Emits the pixel steps from `a` to `p` (see [`PathWalker::pixel_grid`]). False, emitting
    /// nothing, when the span is not finite or implausibly long: distance spacing takes over.
    fn grid_steps(&mut self, a: &StrokePoint, p: &StrokePoint, offset: f64, out: &mut impl FnMut(StepInput)) -> bool {
        // The pieces of a 45° line differ in rounding noise: keep them all on one major axis.
        let steep = (p.y - a.y).abs() > (p.x - a.x).abs() * (1.0 + 1e-9);
        let (am, an, pm, pn) = if steep { (a.y, a.x, p.y, p.x) } else { (a.x, a.y, p.x, p.y) };
        let (m0, m1) = (grid_cell(am, offset), grid_cell(pm, offset));
        let (dm, dn) = (pm - am, pn - an);
        let n = (m1 - m0).abs();
        if !(n.is_finite() && dn.is_finite()) || n > MAX_GRID_STEPS || dm == 0.0 {
            self.cell = None;
            return false;
        }
        let dir = (m1 - m0).signum();
        let len = (p.x - a.x).hypot(p.y - a.y);
        self.cell_along = 0.0;
        for i in 1..=n as u64 {
            let c = m0 + dir * i as f64;
            // The last column's centre can sit up to half a pixel past `p`: the line goes on to
            // it, so the next piece of a straight line picks up where this one left off.
            let t = (c - am) / dm;
            let mut q = lerp_pt(a, p, t.clamp(0.0, 1.0));
            let cn = grid_cell(an + dn * t, offset);
            (q.x, q.y) = if steep { (cn, c) } else { (c, cn) };
            // Progress along the segment itself: the step's centre is snapped to the grid, which can
            // put it off the segment and make the path depend on how the pointer's input is cut up.
            // The last cell's centre can lie past the segment's end; its progress goes on to it, so
            // a split inside that cell leaves the recorded path unchanged.
            let along = t.max(0.0) * len;
            self.bridge(&q, along, out);
            self.emit_along(q, along, false, out);
            self.cell = Some(q);
            self.cell_along = along;
        }
        true
    }

    /// Fills the pixels between the last grid step and `q` when they don't touch. Each segment
    /// samples its own line, so where a freehand stroke turns, the last pixel of one segment and
    /// the first of the next can sit two pixels apart, and the 1 px Pencil line breaks (#8040).
    fn bridge(&mut self, q: &StrokePoint, q_along: f64, out: &mut impl FnMut(StepInput)) {
        let Some(last) = self.cell else { return };
        let (mut x, mut y) = (last.x, last.y);
        let n = (q.x - x).abs().max((q.y - y).abs()).round();
        // Only a turn's small gap: a step cut off by the walker's budget is not filled in.
        if n > MAX_BRIDGE {
            return;
        }
        let mut i = 0.0;
        while (q.x - x).abs() > 1.5 || (q.y - y).abs() > 1.5 {
            if (q.x - x).abs() > 0.5 {
                x += (q.x - x).signum();
            }
            if (q.y - y).abs() > 0.5 {
                y += (q.y - y).signum();
            }
            // Pressure, tilt and time run on across the filled-in cells too.
            i += 1.0;
            let along = self.cell_along + (q_along - self.cell_along) * (i / n).min(1.0);
            self.emit_along(StrokePoint { x, y, ..lerp_pt(&last, q, i / n) }, along, false, out);
        }
    }

    /// Space steps by stroke time instead of distance ([`SPEED_SPACING_MS`]): faster movement
    /// spreads them out. Segments without timestamps are spaced by distance.
    pub fn speed_spacing(mut self, interval_ms: f64) -> Self {
        self.speed = Some(interval_ms.max(0.1));
        self
    }

    /// The stroke's first point. With the airbrush on it lays two dabs, so a plain click builds
    /// up as Photoshop's does (#11886).
    fn emit_first(&mut self, point: StrokePoint, out: &mut impl FnMut(StepInput)) {
        self.emit(point, out);
        if self.interval.is_some() {
            self.emit(point, out);
        }
    }

    /// A step on the segment that starts at `last`.
    fn emit(&mut self, point: StrokePoint, out: &mut impl FnMut(StepInput)) {
        self.emit_step(point, false, out);
    }

    /// An airbrush step in time (see [`StepInput::timed`]).
    fn emit_timed(&mut self, point: StrokePoint, out: &mut impl FnMut(StepInput)) {
        self.emit_step(point, true, out);
    }

    fn emit_step(&mut self, point: StrokePoint, timed: bool, out: &mut impl FnMut(StepInput)) {
        let along = self.last.map_or(0.0, |a| (point.x - a.x).hypot(point.y - a.y));
        self.emit_along(point, along, timed, out);
    }

    /// A step `along` px from `last` on its segment, wherever `point` itself lies.
    fn emit_along(&mut self, point: StrokePoint, along: f64, timed: bool, out: &mut impl FnMut(StepInput)) {
        if self.step >= self.max_steps {
            if self.would_emit(point, self.step) {
                self.dropped = true;
            }
            return;
        }
        let path = self.walked + along;
        let s = StepInput { point, direction: self.dir, initial_direction: self.initial_dir.unwrap_or(self.dir), step: self.step, path, timed };
        self.step += 1;
        self.stepped = Some((point.x, point.y));
        out(s);
    }

    pub fn push(&mut self, p: StrokePoint, step_len: &impl Fn(&StrokePoint) -> f64, out: &mut impl FnMut(StepInput)) {
        self.push_indexed(p, &|point, _| step_len(point), out);
    }

    /// The index belongs to the dab before the gap, including the initial dab at step zero.
    fn push_indexed(&mut self, p: StrokePoint, step_len: &impl Fn(&StrokePoint, u64) -> f64, out: &mut impl FnMut(StepInput)) {
        let Some(a) = self.last else {
            self.last = Some(p);
            self.pending_first = Some(p);
            self.next_at = step_len(&p, 0);
            return;
        };
        let (dx, dy) = (p.x - a.x, p.y - a.y);
        let len = (dx * dx + dy * dy).sqrt();
        if len > 1e-9 {
            self.note_direction(dx, dy);
        }
        let aiming = self.aim_first && self.initial_dir.is_none();
        if !aiming && let Some(f) = self.pending_first.take() {
            if let Some(g) = self.grid {
                self.cell = Some(StrokePoint { x: grid_cell(f.x, g), y: grid_cell(f.y, g), ..f });
            }
            self.emit_first(f, out);
        }
        if self.held.is_some_and(|(at, ..)| (p.x - at.x).hypot(p.y - at.y) > OPEN_END_SLACK) {
            self.release_held(out);
        }
        if len > 1e-9 {
            // Speed spacing needs the segment's duration; without timestamps (a straight ⇧-click
            // line, or input that carries no times) the segment is spaced by distance instead.
            let dt = p.time - a.time;
            match self.speed.filter(|_| dt > 0.0 && dt.is_finite()) {
                None => {
                    if !self.grid.is_some_and(|g| self.grid_steps(&a, &p, g, out)) {
                        self.distance_steps(&a, &p, len, step_len, out);
                    }
                }
                Some(iv) => {
                    // The stroke moves on without pixel steps: a later pixel segment starts afresh.
                    self.cell = None;
                    self.speed_acc += dt;
                    let max_n = (len / MIN_SPEED_STEP).ceil().max(1.0) as usize;
                    let mut n = 0;
                    while self.speed_acc >= iv && n < max_n && self.step < self.max_steps {
                        self.speed_acc -= iv;
                        let f = ((dt - self.speed_acc) / dt).clamp(0.0, 1.0);
                        self.emit(lerp_pt(&a, &p, f), out);
                        n += 1;
                    }
                    // Only flag budget exhaustion; reaching `max_n` is `MIN_SPEED_STEP` spatial
                    // density clamping on slow strokes, not a truncated stroke.
                    if self.speed_acc >= iv && n < max_n {
                        let due = (self.speed_acc / iv).floor();
                        let remaining = (max_n - n) as f64;
                        let take = due.min(remaining);
                        let f_first = ((dt - (self.speed_acc - iv)) / dt).clamp(0.0, 1.0);
                        let after_last = if take < due { self.speed_acc - take * iv } else { self.speed_acc.rem_euclid(iv) };
                        let f_last = ((dt - after_last) / dt).clamp(0.0, 1.0);
                        if self.would_emit(lerp_pt(&a, &p, f_first), self.step) || self.would_emit(lerp_pt(&a, &p, f_last), self.step) {
                            self.dropped = true;
                        } else {
                            // All skipped slots on this segment emit nothing (e.g. zero pressure
                            // under `pressure_size` or terminal Size Fade); drain them so a stale
                            // zero-pressure slot does not mask later positive-pressure segments.
                            self.speed_acc = self.speed_acc.rem_euclid(iv);
                        }
                    }
                    if n == max_n {
                        self.speed_acc = self.speed_acc.rem_euclid(iv);
                    }
                }
            }
        }
        if let Some(iv) = self.interval {
            let dt = p.time - a.time;
            if dt > 0.0 && dt.is_finite() {
                if dt > iv * MAX_AIRBRUSH_DABS_PER_SEGMENT as f64 {
                    // A stalled or hostile timestamp must not replay an arbitrarily long backlog.
                    let prev_acc = self.time_acc;
                    let step_before = self.step;
                    self.time_acc = 0.0;
                    self.emit_timed(p, out);
                    let emitted_end = step_before < self.max_steps && self.would_emit(p, step_before);
                    let check_step = if emitted_end { self.step } else { step_before };
                    let f_first = ((iv - prev_acc) / dt).clamp(0.0, 1.0);
                    let rem = (prev_acc + dt).rem_euclid(iv);
                    let f_penult = ((dt - rem - iv) / dt).clamp(0.0, 1.0);
                    if self.would_emit(lerp_pt(&a, &p, f_first), check_step)
                        || self.would_emit(lerp_pt(&a, &p, f_penult), check_step)
                        || (!emitted_end && self.would_emit(p, check_step))
                    {
                        self.dropped = true;
                    }
                    self.advance(&a, &p);
                    self.last = Some(p);
                    return;
                }
                self.time_acc += dt;
                let mut n = 0;
                while self.time_acc >= iv && n < MAX_AIRBRUSH_DABS_PER_SEGMENT && self.step < self.max_steps {
                    self.time_acc -= iv;
                    let f = ((dt - self.time_acc) / dt).clamp(0.0, 1.0);
                    let q = lerp_pt(&a, &p, f);
                    // A dab inside the segment leaves the end as covered as spacing left it.
                    let stepped = self.stepped;
                    self.emit_timed(q, out);
                    if (q.x, q.y) != (p.x, p.y) {
                        self.stepped = stepped;
                    }
                    n += 1;
                }
                if self.time_acc >= iv {
                    let f_first = ((dt - (self.time_acc - iv)) / dt).clamp(0.0, 1.0);
                    let f_last = ((dt - self.time_acc.rem_euclid(iv)) / dt).clamp(0.0, 1.0);
                    if self.would_emit(lerp_pt(&a, &p, f_first), self.step) || self.would_emit(lerp_pt(&a, &p, f_last), self.step) {
                        self.dropped = true;
                    } else {
                        self.time_acc = self.time_acc.rem_euclid(iv);
                    }
                }
            }
        }
        self.advance(&a, &p);
        self.last = Some(p);
    }

    /// Space distance steps along `[a, p]` of length `len`, preserving carry across non-emitting
    /// capped slots so later positive-pressure segments still report dropped dabs.
    fn distance_steps(&mut self, a: &StrokePoint, p: &StrokePoint, len: f64, step_len: &impl Fn(&StrokePoint, u64) -> f64, out: &mut impl FnMut(StepInput)) {
        let mut emitted = 0usize;
        while self.next_at <= len + 1e-9 && emitted < MAX_DISTANCE_STEPS_PER_SEGMENT && self.step < self.max_steps {
            let q = lerp_pt(a, p, (self.next_at / len).min(1.0));
            // A pointer trembling around the held step can travel a whole spacing.
            self.release_held(out);
            if self.open_end && self.next_at > len - OPEN_END_SLACK {
                self.held = Some((q, self.dir, self.walked + self.next_at));
                self.next_at += step_len(&q, self.step).max(self.min_distance_step);
                break;
            }
            self.emit(q, out);
            self.next_at += step_len(&q, self.step.saturating_sub(1)).max(self.min_distance_step);
            emitted += 1;
        }
        // If `open_end` withholds a step landing right on this segment's end, hold
        // it even when the budget is already spent: if the stroke ends here an
        // unrestricted open-end stroke never emits it, whereas moving past releases
        // it through `emit` and flags `dropped`.
        if self.open_end && self.next_at <= len + 1e-9 && self.next_at > len - OPEN_END_SLACK {
            let q = lerp_pt(a, p, (self.next_at / len).min(1.0));
            self.release_held(out);
            self.held = Some((q, self.dir, self.walked + self.next_at));
            self.next_at += step_len(&q, self.step).max(self.min_distance_step);
        }
        // Cut short: the rest of the segment is skipped, spacing restarts at its end.
        // Only when a cap held back a step that was still due; a segment that ends right at the cap keeps its carry-over.
        let cut_short = self.next_at <= len + 1e-9;
        if !cut_short {
            self.next_at -= len;
            return;
        }
        let q = lerp_pt(a, p, (self.next_at / len).min(1.0));
        let pitch = step_len(&q, self.step).max(self.min_distance_step);
        let second_due = self.next_at + pitch <= len + 1e-9;
        if self.would_emit(q, self.step) || (second_due && self.would_emit(*p, self.step)) {
            self.dropped = true;
            self.next_at = step_len(p, self.step.saturating_sub(1)).max(self.min_distance_step);
            return;
        }
        let skipped = ((len + 1e-9 - self.next_at) / pitch).floor() + 1.0;
        self.next_at = if emitted < MAX_DISTANCE_STEPS_PER_SEGMENT && skipped.is_finite() && skipped <= (MAX_DISTANCE_STEPS_PER_SEGMENT - emitted) as f64 {
            (self.next_at + skipped * pitch - len).max(0.0)
        } else {
            step_len(p, self.step.saturating_sub(1)).max(self.min_distance_step)
        };
    }

    /// Lays the step [`PathWalker::open_end`] held back, where, in the direction and at the path length it was due.
    fn release_held(&mut self, out: &mut impl FnMut(StepInput)) {
        if let Some((at, dir, path)) = self.held.take() {
            let travel = std::mem::replace(&mut self.dir, dir);
            self.emit_along(at, path - self.walked, false, out);
            self.dir = travel;
        }
    }

    fn note_direction(&mut self, dx: f64, dy: f64) {
        self.dir = (-dy).atan2(dx) as f32;
        if self.initial_dir.is_none() {
            self.initial_dir = Some(self.dir);
        }
    }

    /// Adds the segment `a` to `p` to the walked path.
    fn advance(&mut self, a: &StrokePoint, p: &StrokePoint) {
        let len = (p.x - a.x).hypot(p.y - a.y);
        if len.is_finite() {
            self.walked += len;
        }
    }

    pub fn finish(&mut self, out: &mut impl FnMut(StepInput)) {
        if let Some(f) = self.pending_first.take() {
            self.emit_first(f, out);
        }
        if let (Some(last), Some(tolerance)) = (self.last, self.end_step_tolerance)
            && self.stepped.is_none_or(|(x, y)| (last.x - x).hypot(last.y - y) > tolerance)
        {
            self.emit(last, out);
        }
    }
}

// ---------------------------------------------------------------------------
// Dynamics
// ---------------------------------------------------------------------------

/// Scalar control value in 0..1.
pub fn control_value(c: Control, fade_steps: u32, s: &StepInput) -> f32 {
    let p = &s.point;
    match c {
        Control::Off | Control::InitialDirection | Control::Direction => 1.0,
        Control::Fade => 1.0 - (s.step as f32 / fade_steps.max(1) as f32).min(1.0),
        Control::PenPressure => p.pressure.clamp(0.0, 1.0),
        // Upright pen = 1, flat pen = 0 (a mouse reports no tilt, so paints at full value).
        // Size does not use this value: see `unfloored_base_diameter`.
        Control::PenTilt => 1.0 - (p.tilt_x.hypot(p.tilt_y) / 90.0).clamp(0.0, 1.0),
        Control::StylusWheel => p.wheel.clamp(0.0, 1.0),
        Control::Rotation => (p.rotation.rem_euclid(360.0)) / 360.0,
    }
}

/// A dynamic's control value passed through its own response curve ([`Dynamic::curve`]). Controls
/// with no 0..1 input (Off, the direction controls) read 1 and skip the curve.
pub fn dynamic_value(d: &Dynamic, s: &StepInput) -> f32 {
    let v = control_value(d.control, d.fade_steps, s);
    match d.control {
        Control::Off | Control::InitialDirection | Control::Direction => v,
        Control::Fade | Control::PenPressure | Control::PenTilt | Control::StylusWheel | Control::Rotation => d.curve.eval(v),
    }
}

/// Angle contributed by a control, in degrees (counter-clockwise).
pub fn control_angle(c: Control, fade_steps: u32, s: &StepInput) -> f32 {
    let p = &s.point;
    match c {
        Control::Off => 0.0,
        Control::Fade => 360.0 * (s.step as f32 / fade_steps.max(1) as f32).min(1.0),
        Control::PenPressure => 360.0 * p.pressure.clamp(0.0, 1.0),
        Control::PenTilt => {
            if p.tilt_x == 0.0 && p.tilt_y == 0.0 {
                0.0
            } else {
                // The tip's long axis lies across the lean, with tilt Y positive down-screen.
                (-p.tilt_y).atan2(p.tilt_x).to_degrees() + 90.0
            }
        }
        Control::StylusWheel => 360.0 * p.wheel.clamp(0.0, 1.0),
        Control::Rotation => p.rotation,
        Control::InitialDirection => s.initial_direction.to_degrees(),
        Control::Direction => s.direction.to_degrees(),
    }
}

/// A 0..1 multiplier from a dynamic: control lerps from `minimum` to 1, jitter reduces randomly,
/// never below `minimum`.
fn scalar(d: &Dynamic, s: &StepInput, r: f32) -> f32 {
    if !d.is_active() {
        return 1.0;
    }
    let min = d.minimum.clamp(0.0, 1.0);
    let cv = dynamic_value(d, s);
    let v = (min + (1.0 - min) * cv) * (1.0 - d.jitter.clamp(0.0, 1.0) * r);
    v.max(min)
}

/// Mixer Wetness and Mix keep the configured amount when no rotation sample exists. Keep this
/// fallback at those two controls: opacity, flow and other dynamics have independent rules.
fn mixer_scalar(d: &Dynamic, s: &StepInput, r: f32) -> f32 {
    if d.control == Control::Rotation && !s.point.rotation_present.unwrap_or(s.point.rotation != 0.0) {
        scalar(&Dynamic { control: Control::Off, ..*d }, s, r)
    } else {
        scalar(d, s, r)
    }
}

fn rgb_to_hsv(c: [f32; 3]) -> [f32; 3] {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    let d = mx - mn;
    let h = if d <= 0.0 {
        0.0
    } else if mx == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    } / 6.0;
    [h, if mx > 0.0 { d / mx } else { 0.0 }, mx]
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h6 = h.rem_euclid(1.0) * 6.0;
    let i = h6.floor();
    let f = h6 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i as i32 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

/// Colour Dynamics for one dab (or once per stroke, with `index = 0`).
pub fn dynamic_color(b: &BrushSettings, s: &StepInput, seed: u64, index: u64) -> [f32; 4] {
    let cd = &b.color_dynamics;
    let (fg, bg) = (b.color, b.background);
    let r = |st: u64| rand01(seed, index, st);
    let base = if cd.fg_bg.control != Control::Off { 1.0 - dynamic_value(&cd.fg_bg, s) } else { 0.0 };
    let t = (base + (1.0 - base) * cd.fg_bg.jitter.clamp(0.0, 1.0) * r(stream::FG_BG)).clamp(0.0, 1.0);
    let rgb = [fg[0] + (bg[0] - fg[0]) * t, fg[1] + (bg[1] - fg[1]) * t, fg[2] + (bg[2] - fg[2]) * t];
    let [mut h, mut sat, mut v] = rgb_to_hsv(rgb);
    h += rand_signed(seed, index, stream::HUE) * cd.hue_jitter.clamp(0.0, 1.0) * 0.5;
    sat = (sat + rand_signed(seed, index, stream::SAT) * cd.saturation_jitter.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    let pu = cd.purity.clamp(-1.0, 1.0);
    sat = if pu >= 0.0 { sat + (1.0 - sat) * pu } else { sat * (1.0 + pu) };
    v = (v + rand_signed(seed, index, stream::BRIGHT) * cd.brightness_jitter.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    let o = hsv_to_rgb(h, sat, v);
    b.on_target([o[0], o[1], o[2], fg[3] + (bg[3] - fg[3]) * t])
}

/// Base (pre-jitter) diameter at a step: size × size control (pressure etc.). Drives spacing.
pub fn base_diameter(b: &BrushSettings, s: &StepInput) -> f32 {
    let diameter = unfloored_base_diameter(b, s);
    pencil_pressure_minimum(b).map_or(diameter, |minimum| diameter.max(minimum))
}

/// The pre-jitter minimum for a qualifying pressure-controlled Pencil; other tips have no floor.
pub(crate) fn pencil_pressure_minimum(b: &BrushSettings) -> Option<f32> {
    let sd = &b.shape_dynamics;
    let pressure_controlled = b.pressure_size || (sd.enabled && sd.size.control == Control::PenPressure);
    let eligible = !b.pencil_pressure_floor_disabled
        && pressure_controlled
        && b.aliased
        && !b.square
        && b.hardness >= 1.0
        && matches!(&*b.tip, crate::brush::TipShape::Round);
    // Cap small tips at their nominal diameter, retaining the existing spacing and footprint policy.
    eligible.then(|| (b.size * 0.5).ceil().min(3.0).min(b.size))
}

/// Whether pressure enlarged this dab before jitter. Only pressure-controlled size can get
/// the floor, so the other StepInput fields cannot affect this comparison.
pub(crate) fn pencil_pressure_floor_applies(b: &BrushSettings, pressure: f32) -> bool {
    let s = StepInput { point: StrokePoint { pressure, ..Default::default() }, direction: 0.0, initial_direction: 0.0, step: 0, path: 0.0, timed: false };
    base_diameter(b, &s) > unfloored_base_diameter(b, &s)
}
/// Size control before the Pencil footprint floor. Background Eraser uses this for its
/// sub-half-pixel no-op gate, which must not inherit a painted Pencil footprint.
pub(crate) fn unfloored_base_diameter(b: &BrushSettings, s: &StepInput) -> f32 {
    let sd = &b.shape_dynamics;
    let mut f = 1.0;
    // The options bar's Pressure for Size overrides the preset's Size Control and Minimum
    // Diameter, as in the reference (#17766).
    if b.pressure_size {
        f = s.point.pressure.clamp(0.0, 1.0);
    } else if sd.enabled && !matches!(sd.size.control, Control::Off | Control::PenTilt) {
        // Pen Tilt does not shrink the size; Tilt Scale stretches the tip's height (`tilt_height`).
        let min = sd.size.minimum.clamp(0.0, 1.0);
        f = min + (1.0 - min) * dynamic_value(&sd.size, s);
    }
    b.size * f
}

/// How much a leaning pen stretches the tip's height with the size control on Pen Tilt: measured
/// as 1 + Tilt Scale × tilt / 90°, whatever the direction of the lean; the width stays (#27096).
/// Nothing where Brush Projection lengthens the tip instead (#28480).
/// Pressure for Size replaces the size control and its Tilt Scale (#28482); flat and sampled tips
/// were not measured with it and still stretch.
fn tilt_height(b: &BrushSettings, p: &StrokePoint) -> f32 {
    let sd = &b.shape_dynamics;
    let replaced = b.pressure_size && b.roundness >= 1.0 && matches!(&*b.tip, crate::brush::TipShape::Round);
    if !sd.enabled || sd.size.control != Control::PenTilt || replaced || projection_lengthens(b) {
        return 1.0;
    }
    let k = 1.0 + sd.tilt_scale.clamp(0.0, 2.0) * p.tilt_x.hypot(p.tilt_y).clamp(0.0, 90.0) / 90.0;
    if k.is_finite() { k } else { 1.0 }
}

/// How much Brush Projection lengthens a round tip per unit of the pen's slope (the tangent of its tilt).
const PROJECTION_PER_SLOPE: f32 = 0.25;
/// The steepest measured tilt in degrees; a pen leaning further lengthens the tip no more.
const PROJECTION_MAX_TILT: f32 = 75.0;

/// Whether Brush Projection lengthens the tip of `b` along the pen's lean, as measured with a round computed tip
/// (#28480). Flat, sampled and varied-roundness tips were not measured: they are still foreshortened.
fn projection_lengthens(b: &BrushSettings) -> bool {
    let sd = &b.shape_dynamics;
    sd.enabled
        && sd.brush_projection
        && matches!(&*b.tip, crate::brush::TipShape::Round)
        && b.roundness >= 1.0
        && sd.roundness.control == Control::Off
        && sd.roundness.jitter <= 0.0
}

/// Brush Projection of a tip `diameter` pixels across for the pen at `p`: the direction of the lean (radians,
/// counter-clockwise, y up) and the tip's factor along it, as [`Dab::proj_angle`] and [`Dab::proj_scale`] hold them.
/// `(0, 1)` without it and for an upright pen.
///
/// A round tip grows by a quarter of the pen's slope, a smooth curve through the measured 41 px tip: 51 px long at 45
/// degrees, 79 at 75 (#28480).
pub fn pen_projection(b: &BrushSettings, p: &StrokePoint, diameter: f32) -> (f32, f32) {
    let sd = &b.shape_dynamics;
    if !(sd.enabled && sd.brush_projection) {
        return (0.0, 1.0);
    }
    if projection_lengthens(b) {
        // Short of flat, where the slope has no end; only the length stops at the steepest measured tilt.
        let slope = |degrees: f32| degrees.clamp(-89.0, 89.0).to_radians().tan();
        let (x, y) = (slope(p.tilt_x), slope(p.tilt_y));
        let lean = x.hypot(y);
        // Also false for a tilt that is not a number.
        if lean > 0.0 {
            // The long side stops at the largest brush size.
            let scale = 1.0 + PROJECTION_PER_SLOPE * lean.min(slope(PROJECTION_MAX_TILT));
            return ((-y).atan2(x), scale.min((MAX_BRUSH_SIZE / diameter).max(1.0)));
        }
        return (0.0, 1.0);
    }
    let tilt = p.tilt_x.hypot(p.tilt_y).clamp(0.0, 90.0);
    if tilt > 0.0 { ((-p.tilt_y).atan2(p.tilt_x), tilt.to_radians().cos().max(0.05)) } else { (0.0, 1.0) }
}

/// Distance after this dab: checked spacing uses its current pre-jitter short axis.
/// Unchecked spacing falls back to the full diameter when a segment has no usable timestamps.
fn step_len_for(brush: &BrushSettings, p: &StrokePoint, step: u64) -> f64 {
    if brush.block_below_a_pixel() {
        // Half a pixel would step over pixels the small square covers.
        return f64::from(brush.size * brush.spacing).max(MIN_BLOCK_STEP);
    }
    // The reference lays the square dabs of a 1 px tip a pixel apart, however small Spacing is
    // (#31954): closer ones would darken the second row of a line between two pixel rows.
    let square = crate::render::one_pixel_tip(brush) && tilt_height(brush, p) == 1.0;
    nominal_step_len(brush, p, step).max(if square { 1.0 } else { 0.5 })
}

/// Whether Size Fade has reached zero diameter at `emitted_step`, matching
/// [`DabBuilder::build_step`]'s stroke termination check.
fn is_zero_size_fade(b: &BrushSettings, point: StrokePoint, emitted_step: u64) -> bool {
    let sd = &b.shape_dynamics;
    if !(sd.enabled && sd.size.control == Control::Fade && sd.size.minimum <= 0.0) {
        return false;
    }
    // Both initial Airbrush dabs share Fade step zero, as in `DabBuilder::build_step`.
    let step = if b.build_up { emitted_step.saturating_sub(1) } else { emitted_step };
    let s = StepInput { point, direction: 0.0, initial_direction: 0.0, step, path: 0.0, timed: false };
    base_diameter(b, &s) <= 0.0
}

fn nominal_step_len(brush: &BrushSettings, p: &StrokePoint, step: u64) -> f64 {
    // The two initial Airbrush dabs share Fade step zero, as in DabBuilder::build_step.
    let step = if brush.build_up { step.saturating_sub(1) } else { step };
    let s = StepInput { point: *p, direction: 0.0, initial_direction: 0.0, step, path: 0.0, timed: false };
    let d = base_diameter(brush, &s).max(1.0);
    let short_axis =
        if !brush.spacing_enabled || (brush.aliased && brush.square) { d } else { d * (brush.roundness.clamp(0.01, 1.0) * tilt_height(brush, p)).min(1.0) };
    f64::from(short_axis * brush.spacing.max(0.01))
}

/// Builds the primary dabs of a step (Shape Dynamics, Scattering, Transfer, Color, Texture depth).
#[derive(Clone, Debug)]
pub struct DabBuilder {
    pub brush: BrushSettings,
    pub seed: u64,
    /// Per-stroke colour (Color Dynamics with per-tip off), computed at the first step.
    stroke_color: Option<[f32; 4]>,
    next_index: u64,
    /// Only History Brush opts into the measured small pressure-dab restore ceiling.
    history_brush: bool,
    // Brush Clear erases too, but keeps the ordinary Brush response.
    eraser: bool,
}

impl DabBuilder {
    pub fn new(brush: &BrushSettings) -> Self {
        Self { brush: brush.clone(), seed: brush.seed, stroke_color: None, next_index: 0, history_brush: false, eraser: brush.erase }
    }

    pub fn step_len(&self, p: &StrokePoint) -> f64 {
        step_len_for(&self.brush, p, 0)
    }

    pub fn build(&mut self, s: &StepInput, out: &mut Vec<Dab>) {
        self.build_step(*s, out);
    }

    fn build_step(&mut self, mut s: StepInput, out: &mut Vec<Dab>) {
        let b = &self.brush;
        // Both initial Airbrush dabs share the first Fade step. Count jitter uses the emitted step.
        let emitted_step = s.step;
        if b.build_up {
            s.step = emitted_step.saturating_sub(1);
        }
        let s = &s;
        let seed = self.seed;
        let sd = &b.shape_dynamics;
        let sc = &b.scattering;
        let count = if sc.enabled {
            let n = sc.count.clamp(1, 16) as f32;
            let k = scalar(&sc.count_jitter, s, rand01(seed, emitted_step, stream::COUNT));
            ((n * k).round() as u32).clamp(1, 16)
        } else {
            1
        };
        let base_d = base_diameter(b, s);
        // A zero Size Fade ends the stroke; pressure, jitter and other fades keep their floors.
        if sd.enabled && sd.size.control == Control::Fade && sd.size.minimum <= 0.0 && base_d <= 0.0 {
            return;
        }
        for _ in 0..count {
            let i = self.next_index;
            self.next_index += 1;
            let r = |st: u64| rand01(seed, i, st);
            // Shape.
            let mut diameter = base_d;
            let mut angle = b.angle;
            let mut roundness = b.roundness.clamp(0.01, 1.0);
            let (mut fx, mut fy) = (b.flip_x, b.flip_y);
            if sd.enabled {
                if sd.size.jitter > 0.0 {
                    let min = sd.size.minimum.clamp(0.0, 1.0);
                    let f = (1.0 - sd.size.jitter.clamp(0.0, 1.0) * r(stream::SIZE)).max(min);
                    diameter *= f;
                }
                angle +=
                    control_angle(sd.angle.control, sd.angle.fade_steps, s) + rand_signed(seed, i, stream::ANGLE) * sd.angle.jitter.clamp(0.0, 1.0) * 180.0;
                // Jitter alone keeps a quarter of the base tip; unmeasured controllers keep their existing range.
                roundness = (roundness * scalar(&sd.roundness, s, r(stream::ROUNDNESS) * if sd.roundness.control == Control::Off { 0.75 } else { 1.0 }))
                    .clamp(0.01, 1.0);
                if sd.flip_x_jitter && r(stream::FLIP_X) < 0.5 {
                    fx = !fx;
                    // Reflect the oriented tip, not just its local bitmap. Projection is unmeasured.
                    if !sd.brush_projection {
                        angle = -angle;
                    }
                }
                if sd.flip_y_jitter && r(stream::FLIP_Y) < 0.5 {
                    fy = !fy;
                    if !sd.brush_projection {
                        angle = -angle;
                    }
                }
            }
            // After the flips: they mirror the tip on the screen.
            if b.view_angle != 0.0 && BrushSettings::follows_screen(&b.tip, b.roundness, sd) {
                angle += b.view_angle;
            }
            // Tilt Scale and Brush Projection (Shape Dynamics).
            // The stretched height stops at the largest brush size.
            let height = tilt_height(b, &s.point).min((MAX_BRUSH_SIZE / (diameter * roundness)).max(1.0));
            let (proj_angle, proj_scale) = pen_projection(b, &s.point, diameter);
            if sd.enabled && sd.brush_projection {
                angle += s.point.rotation;
            }
            // Jittered sizes, flattened and projected tips were not measured: they keep the plain dab. The
            // settings decide, so a stroke does not switch shape where a jittered dab lands on full size.
            let tilt_scaled = sd.size.control == Control::PenTilt && sd.tilt_scale > 0.0;
            let round_varied = sd.roundness.jitter > 0.0 || sd.roundness.control != Control::Off || sd.brush_projection || tilt_scaled;
            let varied = sd.enabled && (sd.size.jitter > 0.0 || round_varied);
            let plain_circle = !varied && roundness >= 1.0;
            let fine = if self.eraser && plain_circle { eraser_fine_dab(b, s, base_d) } else { None };
            let least = if b.block_below_a_pixel() { 0.0 } else { 0.5 };
            let radius = fine.map_or((diameter / 2.0).max(least), |(shape, _)| shape.core + shape.shoulder);
            // Scatter.
            let mut c = Point::new(s.point.x, s.point.y);
            if sc.enabled && sc.scatter.jitter > 0.0 {
                let cv = dynamic_value(&sc.scatter, s);
                let amt = f64::from(sc.scatter.jitter * cv * radius);
                let (ox, oy) = (rand_signed(seed, i, stream::SCATTER_X) as f64 * amt, rand_signed(seed, i, stream::SCATTER_Y) as f64 * amt);
                if sc.both_axes {
                    c.x += ox;
                    c.y += oy;
                } else {
                    // Perpendicular to the direction of travel (y-down image space).
                    let (dx, dy) = (f64::from(s.direction.cos()), -f64::from(s.direction.sin()));
                    c.x += -dy * ox;
                    c.y += dx * ox;
                }
            }
            // Transfer.
            let tr = &b.transfer;
            let (mut opacity, mut flow) = (1.0, b.flow);
            if tr.enabled {
                // Pressure for Opacity overrides the preset's Opacity Control and its Minimum
                // (#17766), also with the control Off; the Opacity Jitter still applies.
                opacity = if b.pressure_opacity {
                    scalar(&Dynamic { control: Control::Off, minimum: 0.0, ..tr.opacity }, s, r(stream::OPACITY))
                } else {
                    scalar(&tr.opacity, s, r(stream::OPACITY))
                };
                flow *= scalar(&tr.flow, s, r(stream::FLOW));
            }
            let (wet, mix) = if tr.enabled { (mixer_scalar(&tr.wetness, s, r(stream::WET)), mixer_scalar(&tr.mix, s, r(stream::MIX))) } else { (1.0, 1.0) };
            if b.pressure_opacity {
                opacity *= s.point.pressure.clamp(0.0, 1.0);
            }
            if self.eraser {
                // Pressure sets this ceiling; random size jitter does not indicate lighter pressure.
                opacity *= fine.map_or_else(|| eraser_small_dab_ceiling(b, s, base_d), |(_, strength)| strength);
            }
            if self.history_brush {
                opacity *= history_brush_small_dab_ceiling(b, s, diameter);
            }
            // Colour.
            let color = if b.color_dynamics.enabled {
                if b.color_dynamics.per_tip { dynamic_color(b, s, seed, i) } else { *self.stroke_color.get_or_insert_with(|| dynamic_color(b, s, seed, 0)) }
            } else {
                b.color
            };
            // Texture depth (per tip).
            let tx = &b.texture;
            let depth = if tx.enabled && tx.each_tip {
                // Texture Fade grows from Minimum Depth to Depth, unlike the other Fade controls.
                // Reverse only its step so scalar keeps the same response curve, floor and jitter.
                let depth_step = if tx.depth_jitter.control == Control::Fade {
                    StepInput { step: u64::from(tx.depth_jitter.fade_steps.max(1)).saturating_sub(s.step), ..*s }
                } else {
                    *s
                };
                tx.depth.clamp(0.0, 1.0) * scalar(&tx.depth_jitter, &depth_step, r(stream::DEPTH))
            } else {
                tx.depth.clamp(0.0, 1.0)
            };
            out.push(Dab {
                center: c,
                radius,
                alpha: flow.clamp(0.0, 1.0),
                angle: angle.to_radians(),
                roundness,
                height,
                flip_x: fx,
                flip_y: fy,
                opacity: opacity.clamp(0.0, 1.0),
                color,
                depth,
                index: i,
                proj_angle,
                proj_scale,
                wet,
                mix,
                pressure: s.point.pressure.clamp(0.0, 1.0),
                path: s.path as f32,
                timed: s.timed,
                fine: fine.map(|(shape, _)| shape),
            });
        }
    }
}

/// Builds Dual Brush dabs (the second tip: size, spacing, scatter, count, flip).
#[derive(Clone, Debug)]
pub struct DualBuilder {
    pub brush: BrushSettings,
    next_index: u64,
}

impl DualBuilder {
    pub fn new(brush: &BrushSettings) -> Self {
        Self { brush: brush.clone(), next_index: 0 }
    }
    pub fn step_len(&self, _p: &StrokePoint) -> f64 {
        let d = &self.brush.dual_brush;
        f64::from(d.size.max(1.0) * d.spacing.max(0.01)).max(0.5)
    }
    pub fn build(&mut self, s: &StepInput, out: &mut Vec<Dab>) {
        let d = &self.brush.dual_brush;
        let seed = self.brush.seed ^ 0xD0A1;
        for _ in 0..d.count.clamp(1, 16) {
            let i = self.next_index;
            self.next_index += 1;
            let radius = (d.size / 2.0).max(0.5);
            let amt = f64::from(d.scatter * radius);
            let (ox, oy) = (rand_signed(seed, i, stream::DUAL_X) as f64 * amt, rand_signed(seed, i, stream::DUAL_Y) as f64 * amt);
            let mut c = Point::new(s.point.x, s.point.y);
            if d.both_axes {
                c.x += ox;
                c.y += oy;
            } else {
                let (dx, dy) = (f64::from(s.direction.cos()), -f64::from(s.direction.sin()));
                c.x += -dy * ox;
                c.y += dx * ox;
            }
            let flip = d.flip && rand01(seed, i, stream::DUAL_FLIP) < 0.5;
            out.push(Dab {
                center: c,
                radius,
                alpha: 1.0,
                angle: d.angle.to_radians(),
                roundness: d.roundness.clamp(0.01, 1.0),
                height: 1.0,
                flip_x: flip,
                flip_y: false,
                opacity: 1.0,
                color: [0.0, 0.0, 0.0, 1.0],
                depth: 1.0,
                index: i,
                proj_angle: 0.0,
                proj_scale: 1.0,
                wet: 1.0,
                mix: 1.0,
                pressure: 1.0,
                path: s.path as f32,
                timed: s.timed,
                fine: None,
            });
        }
    }
}

/// Tiny hard Eraser dabs that keep the plain round shape (see [`eraser_fine_dab`] for the measured one)
/// retain their unfloored area as an accumulation ceiling: the radius and spacing floors must not make
/// repeated light-pressure dabs erase a whole pixel. Unmeasured paths keep their ceiling, as do tips whose
/// set size is itself below sqrt(2): pressure did not shrink those below the floor.
fn eraser_small_dab_ceiling(b: &BrushSettings, s: &StepInput, pressure_diameter: f32) -> f32 {
    if eraser_light_pressure(b, s) && b.size >= std::f32::consts::SQRT_2 && pressure_diameter < std::f32::consts::SQRT_2 {
        pressure_diameter.max(0.0).powi(2) * 0.5
    } else {
        1.0
    }
}

/// Shape and strength of the hard Eraser dab that pressure shrank to `diameter`, below 3.3 px. The
/// reference spreads such a dab over about three rows, clears none of them fully below 3 px, and
/// lets neither overlapping dabs nor the Spacing build it up (#19086). The rows are (diameter,
/// strength, core, shoulder), fitted to taps and strokes measured at sub-pixel positions; the last
/// one meets a stroke of plain dabs, whose edge builds up to that width. A tip set below that size keeps its plain dab.
fn eraser_fine_dab(b: &BrushSettings, s: &StepInput, diameter: f32) -> Option<(FineDab, f32)> {
    const FINE: [[f32; 4]; 8] = [
        [0.0, 0.0, 0.0, 0.95],
        [0.13, 0.022, 0.0, 0.95],
        [0.4, 0.072, 0.0, 1.37],
        [0.67, 0.183, 0.0, 1.52],
        [0.93, 0.375, 0.0, 1.7],
        [1.33, 0.67, 0.0, 1.72],
        [2.1, 0.91, 0.3, 1.7],
        [3.3, 1.0, 1.136, 1.185],
    ];
    let measured = eraser_light_pressure(b, s) && !(b.scattering.enabled || b.texture.enabled || b.dual_brush.enabled || b.noise || b.wet_edges);
    if !measured || b.size < FINE[FINE.len() - 1][0] {
        return None;
    }
    FINE.windows(2).find_map(|pair| {
        let &[from, to] = pair else { return None };
        let t = (diameter - from[0]) / (to[0] - from[0]);
        let at = |i: usize| from[i] + (to[i] - from[i]) * t;
        (0.0..1.0).contains(&t).then(|| (FineDab { core: at(2), shoulder: at(3) }, at(1)))
    })
}

/// The Eraser strokes whose light-pressure dabs were measured (#17701, #19086): a hard round tip
/// sized by pressure, at full Flow and Opacity, without smoothing, Transfer or Airbrush.
fn eraser_light_pressure(b: &BrushSettings, s: &StepInput) -> bool {
    let sd = &b.shape_dynamics;
    // Match base_diameter: the toolbar's Pressure for Size overrides a preset's control.
    let pressure_size = b.pressure_size || (sd.enabled && sd.size.control == Control::PenPressure);
    pressure_size
        && s.point.pressure < 1.0
        && b.hardness >= 1.0
        && b.flow >= 1.0
        && b.opacity >= 1.0
        && !b.aliased
        && !b.build_up
        && !b.transfer.enabled
        && !b.pressure_opacity
        && !(b.smoothing.enabled && b.smoothing.amount > 0.0)
        && matches!(&*b.tip, crate::brush::TipShape::Round)
}

/// A tiny hard History Brush dab cannot restore a whole pixel even after overlapping dabs.
/// Keep its unfloored area relative to a 2 px dab as the accumulation ceiling; at 2 px this
/// reaches one, retaining the already-matching wider strokes. Other tools never opt in.
fn history_brush_small_dab_ceiling(b: &BrushSettings, s: &StepInput, diameter: f32) -> f32 {
    let sd = &b.shape_dynamics;
    let pressure_size = if sd.enabled && sd.size.control != Control::Off { sd.size.control == Control::PenPressure } else { b.pressure_size };
    if pressure_size
        && s.point.pressure < 1.0
        && diameter < 2.0
        && b.hardness >= 1.0
        && b.flow >= 1.0
        && !b.aliased
        && !b.transfer.enabled
        && !b.pressure_opacity
        && matches!(&*b.tip, crate::brush::TipShape::Round)
    {
        (diameter.max(0.0) * 0.5).powi(2)
    } else {
        1.0
    }
}

/// Apply Brush Pose to an input point. A point without pen data (a mouse: no pressure, and no
/// tilt or rotation reading) takes the pose's pressure, tilt and rotation; a pen keeps its own,
/// including a 0° rotation it does not sense, unless the matching Override box is on (#17628).
pub fn apply_pose(b: &BrushSettings, mut p: StrokePoint) -> StrokePoint {
    let pose = &b.pose;
    if pose.enabled {
        let no_pen = !p.pressure_present;
        let no_tilt = no_pen && p.tilt_x == 0.0 && p.tilt_y == 0.0;
        if pose.override_tilt_x || no_tilt {
            p.tilt_x = pose.tilt_x;
        }
        if pose.override_tilt_y || no_tilt {
            p.tilt_y = pose.tilt_y;
        }
        if pose.override_rotation || (no_pen && p.rotation == 0.0) {
            p.rotation = pose.rotation;
            p.rotation_present = Some(true);
        }
        if pose.override_pressure || no_pen {
            p.pressure = pose.pressure;
            p.pressure_present = true;
        }
    }
    p
}

/// The pose's pressure, tilt and rotation for a point without pen data, before it is interpolated
/// with pen points; the Override boxes are left to [`apply_pose`].
pub fn resolve_no_pen(b: &BrushSettings, p: StrokePoint) -> StrokePoint {
    let posed = apply_pose(b, p);
    StrokePoint {
        pressure: posed.pressure,
        pressure_present: posed.pressure_present,
        tilt_x: posed.tilt_x,
        tilt_y: posed.tilt_y,
        rotation: posed.rotation,
        // The pose's rotation stands in for the pen's: Mix and Wetness read it (#17755).
        rotation_present: posed.rotation_present,
        ..p
    }
}

/// Incremental dab generation for a whole brush (primary and optional dual dabs).
#[derive(Clone, Debug)]
pub struct DabGenerator {
    smoother: Smoother,
    /// Rounds the corners of the smoothed path while Smoothing is ticked (see [`CornerCurve`]).
    curve: Option<CornerCurve>,
    /// The smoother's points on their way to the curve, kept to reuse the allocation.
    curve_buf: Vec<StrokePoint>,
    /// Where the last input point was, so a held pointer (the same point again) is known.
    last_input: Option<(f64, f64)>,
    walker: PathWalker,
    dual_walker: Option<PathWalker>,
    builder: DabBuilder,
    dual: Option<DualBuilder>,
    scratch: Vec<StrokePoint>,
    /// The brush the step length is read from, apart from the builder so the walker can read it
    /// while its callback has the builder.
    step_brush: std::sync::Arc<BrushSettings>,
    stationary_airbrush: Option<StationaryAirbrush>,
    background_spacing: Option<BackgroundEraserSpacing>,
}

/// The airbrush's elapsed time while the input rests. Smoothing keeps its untimed input path.
#[derive(Clone, Debug, Default)]
struct StationaryAirbrush {
    previous: Option<StrokePoint>,
    elapsed: f64,
    held_ms: f64,
}

/// The stroke position and tip of the last stamped Background Eraser step.
#[derive(Clone, Debug)]
struct BackgroundEraserStamp {
    at: Point,
    radius: f64,
    short_radius: f64,
    sin: f64,
    cos: f64,
}

impl BackgroundEraserStamp {
    fn local(&self, at: Point) -> (f64, f64) {
        let (dx, dy) = (at.x - self.at.x, self.at.y - at.y);
        (dx * self.cos + dy * self.sin, dy * self.cos - dx * self.sin)
    }

    fn reaches_half_tip(&self, at: Point) -> bool {
        let (dx, dy) = (at.x - self.at.x, self.at.y - at.y);
        let distance_squared = dx * dx + dy * dy;
        let (along, across) = self.local(at);
        // Divide the right side by distance_squared to get the ellipse's squared half-extent in this direction.
        // A relative tolerance keeps decimal spacing on the nominal grid at the exact half-tip boundary.
        let extent_times_distance = (self.radius * along).powi(2) + (self.short_radius * across).powi(2);
        distance_squared > 0.0 && distance_squared.powi(2) * Self::EDGE_TOLERANCE >= extent_times_distance
    }

    /// Whether any point on the straight segment `[from, to]` reaches past the half-tip boundary.
    /// Along `[from, to]`, `EDGE_TOLERANCE * u(t)^2 - (r^2 a(t)^2 + s^2 b(t)^2)` is a quartic in
    /// `t` with positive leading term, so any interior maximum on `(0, 1)` is a real root of its
    /// cubic derivative.
    fn segment_reaches_half_tip(&self, from: Point, to: Point) -> bool {
        if self.reaches_half_tip(from) || self.reaches_half_tip(to) {
            return true;
        }
        let (a0, b0) = self.local(from);
        let (a1, b1) = self.local(to);
        let (da, db) = (a1 - a0, b1 - b0);
        let u2 = da * da + db * db;
        if !u2.is_finite() || u2 <= 0.0 {
            return false;
        }
        let u0 = a0 * a0 + b0 * b0;
        let u1 = 2.0 * (a0 * da + b0 * db);
        let e = Self::EDGE_TOLERANCE;
        let r2 = self.radius * self.radius;
        let s2 = self.short_radius * self.short_radius;
        let c3 = 2.0 * e * u2 * u2;
        if !c3.is_finite() || c3 <= 0.0 {
            return false;
        }
        let c2 = 3.0 * e * u1 * u2;
        let c1 = e * (2.0 * u0 * u2 + u1 * u1) - (r2 * da * da + s2 * db * db);
        let c0 = e * u0 * u1 - (r2 * a0 * da + s2 * b0 * db);
        let (a, b, c) = (c2 / c3, c1 / c3, c0 / c3);
        let p = b - a * a / 3.0;
        let q = (2.0 * a * a * a) / 27.0 - (a * b) / 3.0 + c;
        let disc = (q * 0.5).powi(2) + (p / 3.0).powi(3);
        if !p.is_finite() || !q.is_finite() || !disc.is_finite() {
            return false;
        }
        let at_root = |y: f64| {
            let t = y - a / 3.0;
            t > 0.0 && t < 1.0 && self.reaches_half_tip(Point::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t))
        };
        if disc > 0.0 || p >= 0.0 {
            let s = disc.max(0.0).sqrt();
            at_root((-q * 0.5 + s).cbrt() + (-q * 0.5 - s).cbrt())
        } else {
            let r = (-p / 3.0).sqrt();
            let denom = r * r * r;
            if denom == 0.0 {
                return at_root(0.0);
            }
            let phi = ((-q * 0.5) / denom).clamp(-1.0, 1.0).acos() / 3.0;
            let step = 2.0 * std::f64::consts::FRAC_PI_3;
            at_root(2.0 * r * phi.cos()) || at_root(2.0 * r * (phi - step).cos()) || at_root(2.0 * r * (phi + step).cos())
        }
    }

    const EDGE_TOLERANCE: f64 = 1.0 + 4e-6;

    /// Distance to the boundary of an ellipse wholly inside the rejected region. The true half-extent
    /// uses the tip's support function. Cauchy–Schwarz bounds that from below by the ellipse's radial extent.
    fn rejected_run(&self, point: StrokePoint, dx: f64, dy: f64) -> f64 {
        let normalize = |x: f64, y: f64| [(x * self.cos + y * self.sin) / self.radius, (y * self.cos - x * self.sin) / self.short_radius];
        let [x, y] = normalize(point.x - self.at.x, self.at.y - point.y);
        let [vx, vy] = normalize(dx, -dy);
        let c = x * x + y * y - Self::EDGE_TOLERANCE.recip();
        if c >= 0.0 {
            return 0.0;
        }
        let a = vx * vx + vy * vy;
        let b = x * vx + y * vy;
        ((b * b - a * c).sqrt() - b) / a
    }
}

#[derive(Clone, Debug, Default)]
struct BackgroundEraserSpacing {
    last: Option<BackgroundEraserStamp>,
    /// Grid indices still drive nominal pitch and per-step dynamics when intermediate slots do not paint.
    nominal_step: u64,
}

impl BackgroundEraserSpacing {
    /// Stamps `point`, `path` px along the stroke, unless it is too close to the last stamp.
    fn stamp(&mut self, walker: &mut PathWalker, builder: &mut DabBuilder, point: StrokePoint, path: f64, dabs: &mut Vec<Dab>) -> bool {
        let at = Point::new(point.x, point.y);
        if self.last.as_ref().is_some_and(|last| !last.reaches_half_tip(at)) {
            return false;
        }
        let first = dabs.len();
        builder.build_step(
            StepInput {
                point,
                direction: walker.dir,
                initial_direction: walker.initial_dir.unwrap_or(walker.dir),
                step: self.nominal_step,
                path,
                timed: false,
            },
            dabs,
        );
        if let Some(tip) = dabs.get(first) {
            let (sin, cos) = f64::from(tip.angle).sin_cos();
            self.last = Some(BackgroundEraserStamp { at, radius: f64::from(tip.radius), short_radius: f64::from(tip.half_height()), sin, cos });
            walker.step += 1;
        }
        true
    }

    fn pitch(brush: &BrushSettings, point: &StrokePoint, step: u64) -> f64 {
        nominal_step_len(brush, point, step).max(MIN_BACKGROUND_GRID_STEP)
    }

    fn constant_pitch(brush: &BrushSettings, from: &StrokePoint, to: &StrokePoint, step: u64) -> bool {
        let shape = &brush.shape_dynamics;
        // The lean stretches the tip, and with it the pitch, at every size and Pressure for Size. Not
        // at Tilt Scale 0, nor on a round tip, whose short axis is its width.
        let stretches = shape.enabled && shape.size.control == Control::PenTilt && shape.tilt_scale > 0.0 && brush.roundness < 1.0;
        if stretches && (from.tilt_x != to.tilt_x || from.tilt_y != to.tilt_y) {
            return false;
        }
        if brush.size <= 1.0 {
            return true;
        }
        if brush.pressure_size {
            return from.pressure == to.pressure;
        }
        !shape.enabled
            || match shape.size.control {
                Control::Off | Control::Direction | Control::InitialDirection | Control::PenTilt => true,
                Control::Fade => step >= u64::from(shape.size.fade_steps.max(1)),
                Control::PenPressure => from.pressure == to.pressure,
                Control::StylusWheel => from.wheel == to.wheel,
                Control::Rotation => from.rotation == to.rotation,
            }
    }

    fn walk(&mut self, walker: &mut PathWalker, builder: &mut DabBuilder, brush: &BrushSettings, point: StrokePoint, dabs: &mut Vec<Dab>) {
        let Some(from) = walker.last.replace(point) else {
            walker.pending_first = Some(point);
            walker.next_at = nominal_step_len(brush, &point, 0);
            return;
        };
        let (dx, dy) = (point.x - from.x, point.y - from.y);
        let len = (dx * dx + dy * dy).sqrt();
        if len.is_finite() && len > 1e-9 {
            walker.note_direction(dx, dy);
        }
        self.finish(walker, builder, dabs);
        let walked = walker.walked;
        walker.advance(&from, &point);
        if !len.is_finite() || len <= 1e-9 || (walker.dropped && walker.step >= walker.max_steps) {
            return;
        }
        // A grid slot within rounding of the segment end still lands on it: an f32 Spacing such as
        // 10 % drifts the summed nominal pitch past an end it divides exactly.
        let end = len + (len * GRID_END_SLACK).max(1e-9);
        let constant = Self::constant_pitch(brush, &from, &point, self.nominal_step);
        let before = walker.step;
        for _ in 0..MAX_BACKGROUND_CANDIDATES_PER_SEGMENT {
            if walker.next_at > end {
                walker.next_at -= len;
                return;
            }
            let candidate = lerp_pt(&from, &point, (walker.next_at / len).min(1.0));
            let pitch = Self::pitch(brush, &candidate, self.nominal_step);
            let reaches = self.last.as_ref().is_none_or(|last| last.reaches_half_tip(Point::new(candidate.x, candidate.y)));
            let accepted = if reaches {
                if !walker.would_emit(candidate, self.nominal_step) {
                    // Terminal zero Size Fade emits no dab and advances one nominal slot.
                    true
                } else if walker.step >= walker.max_steps || walker.step - before >= MAX_DISTANCE_STEPS_PER_SEGMENT as u64 {
                    walker.dropped = true;
                    walker.next_at = Self::pitch(brush, &point, self.nominal_step.saturating_sub(1));
                    return;
                } else {
                    self.stamp(walker, builder, candidate, walked + walker.next_at.min(len), dabs)
                }
            } else {
                false
            };
            let advance = if !accepted && constant {
                // Beyond this segment the pointer direction and pitch can both change.
                let after_end = (((end - walker.next_at) / pitch).floor() as u64).saturating_add(1);
                self.last.as_ref().map_or(1, |last| {
                    let rejected = (last.rejected_run(candidate, dx / len, dy / len) / pitch).floor().max(1.0) as u64;
                    rejected.min(after_end)
                })
            } else {
                1
            };
            // Jump by an integral number of nominal slots; the landing slot is still tested.
            self.nominal_step = self.nominal_step.saturating_add(advance);
            walker.next_at += pitch * advance as f64;
        }
        // A guarded segment drops its remaining work and restarts from its endpoint, like the ordinary walker.
        if walker.next_at <= end {
            let next_candidate = lerp_pt(&from, &point, (walker.next_at / len).min(1.0));
            if walker.would_emit(next_candidate, self.nominal_step)
                && self
                    .last
                    .as_ref()
                    .is_none_or(|last| last.segment_reaches_half_tip(Point::new(next_candidate.x, next_candidate.y), Point::new(point.x, point.y)))
            {
                walker.dropped = true;
            }
            walker.next_at = Self::pitch(brush, &point, self.nominal_step.saturating_sub(1));
        } else {
            walker.next_at -= len;
        }
    }

    fn finish(&mut self, walker: &mut PathWalker, builder: &mut DabBuilder, dabs: &mut Vec<Dab>) {
        if let Some(first) = walker.pending_first.take() {
            if walker.step >= walker.max_steps {
                if walker.would_emit(first, 0) {
                    walker.dropped = true;
                }
                return;
            }
            self.stamp(walker, builder, first, walker.walked, dabs);
            self.nominal_step = 1;
        }
    }
}

impl DabGenerator {
    pub(crate) fn with_brush_clear(mut self, clear: bool) -> Self {
        self.builder.eraser = self.builder.brush.erase && !clear;
        self
    }

    pub(crate) fn with_endpoint_dab(mut self) -> Self {
        // Treat a dab already within a small fraction of a document pixel as the endpoint.
        // A screen round trip can otherwise make a second dab build up almost on top of it.
        self.walker.end_step_tolerance = Some(1.0 / 256.0);
        self
    }

    /// Color Replacement lays no dab on the stroke's very end: one that spacing puts there waits
    /// until the pointer moves past it, so the end is covered by fewer dabs than the middle, as
    /// the reference application measures (#12524). A click still lays its one dab. A small aliased
    /// tip, which the tool doesn't offer, still draws its line pixel by pixel to the end.
    #[must_use]
    pub fn for_color_replacement(mut self) -> Self {
        self.walker.open_end = true;
        self.walker.end_step_tolerance = None;
        self
    }

    pub(crate) fn for_history_brush(mut self) -> Self {
        self.builder.history_brush = true;
        self
    }

    /// Checked Background Eraser spacing skips nominal grid positions closer than half the last tip.
    #[must_use]
    pub fn for_background_eraser(mut self) -> Self {
        if self.step_brush.spacing_enabled && !self.step_brush.build_up && self.walker.grid.is_none() {
            self.background_spacing = Some(BackgroundEraserSpacing::default());
        }
        self
    }

    /// Override the total primary step budget ([`MAX_STEPS_PER_STROKE`]) for this stroke.
    #[must_use]
    pub fn with_max_steps(mut self, max_steps: u64) -> Self {
        self.walker = self.walker.with_max_steps(max_steps);
        self
    }

    /// Whether any due primary dab was dropped because the stroke hit a step or airbrush budget
    /// (#26103); speed spacing's sub-pixel density clamp does not set this.
    pub fn dabs_dropped(&self) -> bool {
        self.walker.dabs_dropped()
    }

    /// Does the stroke change with time while the pointer is held still (airbrush Build-up, or
    /// smoothing still catching up)? The canvas then keeps feeding it the held point.
    pub fn wants_time(&self) -> bool {
        self.walker.interval.is_some() || self.smoother.lagging()
    }

    /// Does airbrush build-up change the stroke while the pointer is held still? Unlike
    /// [`DabGenerator::wants_time`] this is false while only smoothing catches up.
    pub fn build_up_wants_time(&self) -> bool {
        self.walker.interval.is_some()
    }

    /// See [`Smoother::string`].
    pub fn smoothing_string(&self) -> Option<([f64; 2], [f64; 2])> {
        self.smoother.string()
    }

    /// See [`Smoother::pulled_string`].
    pub fn pulled_string(&self) -> Option<([f64; 2], f64)> {
        self.smoother.pulled_string()
    }

    pub fn new(brush: &BrushSettings, zoom: f32) -> Self {
        let brush = brush.bounded_for_render();
        let interval = brush.build_up.then(|| 1000.0 / f64::from(brush.build_up_rate.clamp(0.1, 1000.0)));
        let dual_on = brush.dual_brush.enabled;
        let mut walker = if brush.spacing_enabled { PathWalker::new(interval) } else { PathWalker::new(interval).speed_spacing(SPEED_SPACING_MS) };
        // Build-up lays dabs in time from the press on, before there is a direction, as in the reference.
        let along_stroke = brush.shape_dynamics.enabled && matches!(brush.shape_dynamics.angle.control, Control::Direction | Control::InitialDirection);
        if along_stroke && brush.smoothing.enabled && interval.is_none() {
            walker = walker.aim_first();
        }
        // A small aliased tip whose dabs are at most a pixel apart steps pixel by pixel (#2139).
        // The Block's square follows the pointer's sub-pixel position, so it steps on the line
        // itself and ends on its last point (#17667).
        if brush.aliased && brush.square {
            walker = walker.end_step();
            if brush.block_below_a_pixel() {
                walker.min_distance_step = MIN_BLOCK_STEP;
            }
        } else if brush.aliased && brush.size * brush.spacing.max(0.01) <= 1.0 {
            walker = walker.pixel_grid(f64::from(crate::render::grid_center(0.0, 0.0, brush.size).0));
        }
        let smoother = Smoother::new(&brush.smoothing, zoom);
        let builder = DabBuilder::new(&brush);
        let dual = dual_on.then(|| DualBuilder::new(&brush));
        let step_brush = std::sync::Arc::new(brush);
        walker.size_fade_brush = Some(std::sync::Arc::clone(&step_brush));
        Self {
            // Not in Pulled String Mode, whose rounding wasn't measured: its strokes stay as they were.
            curve: (step_brush.smoothing.enabled && !(smoother.active() && step_brush.smoothing.pulled_string))
                .then(|| CornerCurve::new(interval.map(|iv| iv * MAX_AIRBRUSH_DABS_PER_SEGMENT as f64), smoother.active())),
            curve_buf: Vec::new(),
            last_input: None,
            smoother,
            walker,
            dual_walker: dual_on.then(|| PathWalker::new(None)),
            builder,
            dual,
            scratch: Vec::new(),
            step_brush,
            stationary_airbrush: None,
            background_spacing: None,
        }
    }

    /// Lay the first dab at the press, before the path has a direction, as a stroke without
    /// `PathWalker::aim_first` does. For a stroke whose live preview cannot show a held first dab:
    /// the retouching tools, which have no finishing preview (their effect carries state from dab to
    /// dab, so it cannot run on a copy at every sample).
    #[must_use]
    pub fn at_press(mut self) -> Self {
        self.walker.aim_first = false;
        self
    }

    pub(crate) fn use_stationary_airbrush(&mut self) {
        self.stationary_airbrush = Some(StationaryAirbrush::default());
    }

    fn smooth_point(&mut self, point: StrokePoint, pen: bool, out: &mut Vec<StrokePoint>) {
        let Some(clock) = &mut self.stationary_airbrush else {
            self.smooth(point, pen, out);
            return;
        };
        if !(point.x.is_finite() && point.y.is_finite()) {
            return;
        }
        let start = out.len();
        if let Some(previous) = clock.previous.replace(point)
            && (point.x, point.y) == (previous.x, previous.y)
        {
            let delta = point.time - previous.time;
            let elapsed = clock.elapsed + delta;
            if delta > 0.0 && elapsed.is_finite() {
                clock.elapsed = elapsed;
                // Count only complete catch-up steps during this hold. A new move starts a
                // fresh hold without changing the airbrush clock or timing the drag.
                let held = clock.held_ms + delta;
                let steps = (held / CATCH_UP_STEP_MS).floor();
                clock.held_ms = held % CATCH_UP_STEP_MS;
                let brush = self.smoother.hold_airbrush(point, steps);
                if let Some(curve) = &mut self.curve {
                    // Draw the waiting arc before the first timed dab at its end.
                    curve.finish(out);
                    for p in &mut out[start..] {
                        p.time = elapsed - delta;
                    }
                    let start = out.len();
                    curve.push(brush, out);
                    curve.finish(out);
                    for p in &mut out[start..] {
                        p.time = elapsed;
                    }
                } else {
                    out.push(StrokePoint { time: elapsed, ..brush });
                }
                return;
            }
        }
        clock.held_ms = 0.0;
        let elapsed = clock.elapsed;
        self.smooth(StrokePoint { time: 0.0, ..point }, pen, out);
        for p in &mut out[start..] {
            p.time = elapsed;
        }
    }

    fn walk(&mut self, pts: &[StrokePoint], dabs: &mut Vec<Dab>, dual: &mut Vec<Dab>) {
        for p in pts {
            let p = apply_pose(&self.builder.brush, *p);
            // Each step becomes its dabs as the walker emits it: a long segment never holds its
            // step list (the pixel-grid mode can emit 1e7 steps for one).
            let brush = &*self.step_brush;
            let builder = &mut self.builder;
            if let Some(spacing) = &mut self.background_spacing {
                spacing.walk(&mut self.walker, builder, brush, p, dabs);
            } else {
                self.walker.push_indexed(p, &|q, step| step_len_for(brush, q, step), &mut |s| builder.build_step(s, dabs));
            }
            if let (Some(w), Some(db)) = (self.dual_walker.as_mut(), self.dual.as_mut()) {
                let step = db.step_len(&p);
                w.push(p, &|_| step, &mut |s| db.build(&s, dual));
            }
        }
    }

    /// Feed one input point, from a pen (`pen`) or a mouse, through the smoother and then the
    /// [`CornerCurve`].
    fn smooth(&mut self, p: StrokePoint, pen: bool, sm: &mut Vec<StrokePoint>) {
        let Some(curve) = self.curve.as_mut() else {
            self.smoother.push_sample(p, pen, sm);
            return;
        };
        let mut cv = std::mem::take(&mut self.curve_buf);
        cv.clear();
        self.smoother.push_sample(p, pen, &mut cv);
        for &q in &cv {
            curve.push(q, sm);
        }
        self.curve_buf = cv;
        // A held pointer draws the arc that waits for the next point, as a repeated point does
        // when the curve sees the pointer's own samples, also when the smoother has no step to
        // add (a tool without a tail preview would otherwise show it only on release).
        let held = self.last_input.replace((p.x, p.y)) == Some((p.x, p.y));
        if held && p.x.is_finite() && p.y.is_finite() {
            curve.finish(sm);
        }
    }

    /// The end of the stroke for the smoother and then the [`CornerCurve`].
    fn finish_smoothing(&mut self, sm: &mut Vec<StrokePoint>) {
        let Some(curve) = self.curve.as_mut() else {
            self.smoother.finish(sm);
            return;
        };
        let mut cv = Vec::new();
        self.smoother.finish(&mut cv);
        for q in cv {
            curve.push(q, sm);
        }
        curve.finish(sm);
    }

    /// Feed input points; appends the new primary and dual dabs.
    pub fn push(&mut self, pts: &[StrokePoint], dabs: &mut Vec<Dab>, dual: &mut Vec<Dab>) {
        let mut sm = std::mem::take(&mut self.scratch);
        sm.clear();
        for p in pts {
            // Resolve each endpoint without pen data before smoothing interpolates it with pen
            // points: its pressure, tilt and rotation come from the pose, also with Pressure
            // Override on (the smoothed points count as pen points). Overrides still apply after
            // smoothing.
            let (mut p, pen) = (*p, p.pressure_present);
            if !pen {
                p = resolve_no_pen(&self.builder.brush, p);
            }
            let before = sm.len();
            let resting = self.last_input == Some((p.x, p.y));
            self.smooth_point(p, pen, &mut sm);
            // Smoothing that holds the brush still (a paused pointer without Stroke Catch-Up, a slack
            // string) gives the walker nothing, so Build-up would see no time pass. The brush stays where
            // it is, and the time still elapses there. The stationary airbrush clock (Erase to History)
            // lays its own held dabs in `smooth_point`.
            let time_is_due = match &self.curve {
                None => sm.len() == before,
                // A waiting arc carries the time once the next point draws it: a hold here would cut
                // it to a chord. A resting pointer's arc is drawn already, with the older sample's
                // time, so the hold still has to follow it.
                Some(curve) => !curve.pending && (sm.len() == before || (resting && sm.last().is_some_and(|q| q.time < p.time))),
            };
            if self.stationary_airbrush.is_none()
                && time_is_due
                && self.walker.interval.is_some()
                && p.time.is_finite()
                && p.x.is_finite()
                && p.y.is_finite()
                && let Some(held) = self.smoother.brush_position()
            {
                let held = StrokePoint { time: p.time, ..held };
                if let Some(curve) = self.curve.as_mut() {
                    // Through the curve, so it knows the brush rested here.
                    curve.push(held, &mut sm);
                    curve.finish(&mut sm);
                } else {
                    sm.push(held);
                }
            }
        }
        self.walk(&sm, dabs, dual);
        self.scratch = sm;
    }

    /// End of stroke.
    pub fn finish(&mut self, dabs: &mut Vec<Dab>, dual: &mut Vec<Dab>) {
        let mut sm = Vec::new();
        self.finish_smoothing(&mut sm);
        if let Some(clock) = &self.stationary_airbrush {
            for p in &mut sm {
                p.time = clock.elapsed;
            }
        }
        self.walk(&sm, dabs, dual);
        if let Some(spacing) = &mut self.background_spacing {
            spacing.finish(&mut self.walker, &mut self.builder, dabs);
        } else {
            self.walker.finish(&mut |s| self.builder.build_step(s, dabs));
        }
        if let (Some(w), Some(db)) = (self.dual_walker.as_mut(), self.dual.as_mut()) {
            w.finish(&mut |s| db.build(&s, dual));
        }
    }
}

#[cfg(test)]
mod walker_budget_tests {
    use super::*;

    #[test]
    fn endpoint_dab_fills_a_shortfall_without_doubling_a_nearby_step() {
        let brush = BrushSettings {
            size: 100.0,
            spacing: 0.1,
            spacing_enabled: true,
            smoothing: Smoothing { enabled: false, ..Default::default() },
            ..Default::default()
        };
        for span in [399.99997, 400.0, 400.00001, 405.25] {
            let x = 100.0 + span;
            let points = [StrokePoint::without_pressure(100.0, 550.0), StrokePoint::without_pressure(x, 550.0)];
            let mut generator = DabGenerator::new(&brush, 1.0).with_endpoint_dab();
            let (mut dabs, mut dual) = (Vec::new(), Vec::new());
            generator.push(&points, &mut dabs, &mut dual);
            generator.finish(&mut dabs, &mut dual);
            let near_end = dabs.iter().filter(|dab| (dab.center.x - x).abs() < 0.01).count();
            assert_eq!(near_end, 1, "the end gets exactly one dab at span {span}");
            assert!((dabs[1].center.x - 110.0).abs() < 1e-9, "interior spacing is unchanged");
        }
    }

    #[test]
    fn one_far_segment_emits_a_bounded_number_of_steps() {
        let steps = std::cell::Cell::new(0usize);
        let mut count = |_: StepInput| steps.set(steps.get() + 1);
        let mut walker = PathWalker::new(None);
        walker.push(StrokePoint::new(0.0, 0.0, 1.0), &|_: &StrokePoint| 1.0, &mut count);
        // At a quarter pixel, a billion-pixel segment is four billion steps.
        walker.push(StrokePoint::new(1.0e9, 0.0, 1.0), &|_: &StrokePoint| 0.25, &mut count);
        assert!(steps.get() <= MAX_DISTANCE_STEPS_PER_SEGMENT + 1, "{}", steps.get());
        // Spacing carries on from the end of the cut segment.
        let before = steps.get();
        walker.push(StrokePoint::new(1.0e9 + 10.0, 0.0, 1.0), &|_: &StrokePoint| 1.0, &mut count);
        assert!(steps.get() > before && steps.get() - before <= 11, "{} more steps", steps.get() - before);
    }

    #[test]
    fn a_stroke_of_many_far_segments_stops_at_the_total_cap() {
        let steps = std::cell::Cell::new(0u64);
        let mut count = |_: StepInput| steps.set(steps.get() + 1);
        let mut walker = PathWalker::new(None);
        let quarter = |_: &StrokePoint| 0.25;
        walker.push(StrokePoint::new(0.0, 0.0, 1.0), &quarter, &mut count);
        for i in 1..=8 {
            walker.push(StrokePoint::new(1.0e9 * f64::from(i), 0.0, 1.0), &quarter, &mut count);
        }
        assert!(steps.get() <= MAX_STEPS_PER_STROKE, "{}", steps.get());
        // Speed spacing over absurd timestamps stops too, without iterating billions of times.
        let mut speed = PathWalker::new(None).speed_spacing(1.0);
        speed.push(StrokePoint::new(0.0, 0.0, 1.0), &quarter, &mut count);
        let mut far = StrokePoint::new(1.0e9, 0.0, 1.0);
        far.time = 1.0e12;
        let before = steps.get();
        speed.push(far, &quarter, &mut count);
        assert!(steps.get() - before <= MAX_STEPS_PER_STROKE, "{}", steps.get() - before);
    }

    #[test]
    fn a_segment_ending_at_the_cap_keeps_its_carry_over() {
        let steps = std::cell::Cell::new(0usize);
        let mut count = |_: StepInput| steps.set(steps.get() + 1);
        let mut walker = PathWalker::new(None);
        let one = |_: &StrokePoint| 1.0;
        walker.push(StrokePoint::new(0.0, 0.0, 1.0), &one, &mut count);
        // Exactly the cap in steps, then 0.75 left before the next is due.
        let end = MAX_DISTANCE_STEPS_PER_SEGMENT as f64 + 0.25;
        walker.push(StrokePoint::new(end, 0.0, 1.0), &one, &mut count);
        let before = steps.get();
        walker.push(StrokePoint::new(end + 0.8, 0.0, 1.0), &one, &mut count);
        assert_eq!(steps.get(), before + 1);
        assert!(!walker.dabs_dropped(), "ending right at the cap dropped nothing");
    }

    #[test]
    fn airbrush_hold_exhausting_budget_before_move_reports_dropped_dabs() {
        let brush = BrushSettings {
            size: 10.0,
            spacing: 0.25,
            spacing_enabled: true,
            build_up: true,
            build_up_rate: 20.0,
            smoothing: Smoothing { enabled: false, ..Default::default() },
            ..Default::default()
        };
        let pt = |x: f64, t: f64| StrokePoint { time: t, ..StrokePoint::new(x, 10.0, 1.0) };
        // Hold for 500 ms (2 initial + 10 timed = 12 steps), then move 40 px: cap of 12 drops the move.
        let mut cut = DabGenerator::new(&brush, 1.0).with_max_steps(12);
        let (mut dabs, mut dual) = (Vec::new(), Vec::new());
        cut.push(&[pt(10.0, 0.0), pt(10.0, 500.0), pt(50.0, 520.0)], &mut dabs, &mut dual);
        cut.finish(&mut dabs, &mut dual);
        assert_eq!(dabs.len(), 12);
        assert!(cut.dabs_dropped(), "later move dabs were dropped after the hold used the budget");
        assert!(dabs.iter().all(|d| (d.center.x - 10.0).abs() < 1e-6), "no dabs reached the moved end");

        // Ending right at the cap with no further movement drops nothing.
        let mut exact = DabGenerator::new(&brush, 1.0).with_max_steps(12);
        dabs.clear();
        exact.push(&[pt(10.0, 0.0), pt(10.0, 500.0)], &mut dabs, &mut dual);
        exact.finish(&mut dabs, &mut dual);
        assert_eq!(dabs.len(), 12);
        assert!(!exact.dabs_dropped(), "ending right at the budget without dropping any due dab stays quiet");
    }

    #[test]
    fn background_eraser_budget_exhaustion_advances_spacing_carry() {
        let brush = BrushSettings {
            size: 2.0,
            spacing: 1.0,
            spacing_enabled: true,
            smoothing: Smoothing { enabled: false, ..Default::default() },
            ..Default::default()
        };
        let run = |xs: &[f64], max_steps: Option<u64>| {
            let mut generator = DabGenerator::new(&brush, 1.0).for_background_eraser();
            if let Some(limit) = max_steps {
                generator = generator.with_max_steps(limit);
            }
            let pts: Vec<_> = xs.iter().map(|&x| StrokePoint::new(x, 0.0, 1.0)).collect();
            let (mut dabs, mut dual) = (Vec::new(), Vec::new());
            generator.push(&pts, &mut dabs, &mut dual);
            generator.finish(&mut dabs, &mut dual);
            (dabs.len(), generator.dabs_dropped())
        };
        // Unrestricted stroke emits a second dab at x=2, so x=0,1,2 and x=0,2 both owe a dab past budget 1.
        let (unrestricted_count, unrestricted_dropped) = run(&[0.0, 1.0, 2.0], None);
        assert!(unrestricted_count > 1 && !unrestricted_dropped);
        assert_eq!(run(&[0.0, 2.0], Some(1)), (1, true));
        assert_eq!(run(&[0.0, 1.0, 2.0], Some(1)), (1, true), "sub-spacing segments must advance carry to report the dropped dab at x=2");
        assert_eq!(run(&[0.0, 1.0], Some(1)), (1, false), "stopping before the next spacing slot stays quiet");
    }

    #[test]
    fn background_eraser_zero_budget_blocks_initial_dab() {
        let brush = BrushSettings {
            size: 2.0,
            spacing: 1.0,
            spacing_enabled: true,
            smoothing: Smoothing { enabled: false, ..Default::default() },
            ..Default::default()
        };
        let one_pt = [StrokePoint::new(0.0, 0.0, 1.0)];

        let mut zero = DabGenerator::new(&brush, 1.0).for_background_eraser().with_max_steps(0);
        let (mut dabs, mut dual) = (Vec::new(), Vec::new());
        zero.push(&one_pt, &mut dabs, &mut dual);
        zero.finish(&mut dabs, &mut dual);
        assert!(dabs.is_empty(), "zero budget must not emit the initial dab");
        assert!(zero.dabs_dropped(), "zero budget must report the blocked initial dab as dropped");

        let mut one = DabGenerator::new(&brush, 1.0).for_background_eraser().with_max_steps(1);
        dabs.clear();
        one.push(&one_pt, &mut dabs, &mut dual);
        one.finish(&mut dabs, &mut dual);
        assert_eq!(dabs.len(), 1, "budget 1 still emits the initial dab");
        assert!(!one.dabs_dropped(), "budget 1 emitting the only due dab stays quiet");
    }

    #[test]
    fn slow_speed_spacing_density_clamp_is_not_reported_as_dropped() {
        let brush = BrushSettings { size: 10.0, spacing_enabled: false, smoothing: Smoothing { enabled: false, ..Default::default() }, ..Default::default() };
        let pt = |x: f64, t: f64| StrokePoint { time: t, ..StrokePoint::new(x, 0.0, 1.0) };
        // Slow stroke (< 62 px/s at 16 ms samples): max_n clamps spatial density without hitting the step budget.
        let mut slow = DabGenerator::new(&brush, 1.0);
        let (mut dabs, mut dual) = (Vec::new(), Vec::new());
        slow.push(&[pt(0.0, 0.0), pt(0.4, 16.0), pt(0.8, 32.0)], &mut dabs, &mut dual);
        slow.finish(&mut dabs, &mut dual);
        assert!(!dabs.is_empty());
        assert!(!slow.dabs_dropped(), "normal slow speed-spacing stroke must not report budget truncation");

        // Exhausting the step budget on speed spacing still reports dropped dabs.
        let mut capped = DabGenerator::new(&brush, 1.0).with_max_steps(1);
        dabs.clear();
        capped.push(&[pt(0.0, 0.0), pt(10.0, 40.0)], &mut dabs, &mut dual);
        capped.finish(&mut dabs, &mut dual);
        assert_eq!(dabs.len(), 1);
        assert!(capped.dabs_dropped(), "speed-spacing stroke stopped by step budget reports dropped dabs");
    }

    #[test]
    fn background_eraser_half_tip_rejected_candidates_are_not_reported_as_dropped() {
        let brush = BrushSettings {
            size: 2.0,
            spacing: 0.25,
            spacing_enabled: true,
            smoothing: Smoothing { enabled: false, ..Default::default() },
            ..Default::default()
        };
        let run = |xs: &[f64], max_steps: Option<u64>| {
            let mut generator = DabGenerator::new(&brush, 1.0).for_background_eraser();
            if let Some(limit) = max_steps {
                generator = generator.with_max_steps(limit);
            }
            let pts: Vec<_> = xs.iter().map(|&x| StrokePoint::new(x, 0.0, 1.0)).collect();
            let (mut dabs, mut dual) = (Vec::new(), Vec::new());
            generator.push(&pts, &mut dabs, &mut dual);
            generator.finish(&mut dabs, &mut dual);
            (dabs.len(), generator.dabs_dropped())
        };
        // At size=2, spacing=0.25 (pitch 0.5, half-tip radius 1.0), x=0.5 is rejected by half-tip.
        assert_eq!(run(&[0.0, 0.25, 0.5], None), (1, false));
        assert_eq!(run(&[0.0, 0.25, 0.5], Some(1)), (1, false), "half-tip rejected candidate at x=0.5 must not be flagged as dropped");

        // Reaching x=1.5 passes the due candidate at x=1.0, which clears half-tip and is dropped by budget 1.
        let (unrestricted_count, unrestricted_dropped) = run(&[0.0, 0.25, 0.5, 1.5], None);
        assert!(unrestricted_count > 1 && !unrestricted_dropped);
        assert_eq!(run(&[0.0, 0.25, 0.5, 1.5], Some(1)), (1, true), "reachable candidate at x=1.0 past budget 1 must be flagged as dropped");

        // Flattened tip (pinched hippopede): chords whose endpoints are both inside the rejected region
        // still detect crossing outside — both across the minor axis and wholly inside Quadrant I.
        let flat = BackgroundEraserStamp { at: Point::new(0.0, 0.0), radius: 10.0, short_radius: 1.0, sin: 0.0, cos: 1.0 };
        assert!(!flat.reaches_half_tip(Point::new(-5.0, 2.0)));
        assert!(!flat.reaches_half_tip(Point::new(5.0, 2.0)));
        assert!(flat.segment_reaches_half_tip(Point::new(-5.0, 2.0), Point::new(5.0, 2.0)));
        assert!(!flat.reaches_half_tip(Point::new(2.0, -4.0)));
        assert!(!flat.reaches_half_tip(Point::new(0.001, -0.999)));
        assert!(flat.segment_reaches_half_tip(Point::new(2.0, -4.0), Point::new(0.001, -0.999)));
        assert!(!flat.segment_reaches_half_tip(Point::new(-2.0, 0.2), Point::new(2.0, 0.2)));
    }

    #[test]
    fn terminal_size_fade_is_not_reported_as_dropped() {
        let pts = [StrokePoint::new(0.0, 0.0, 1.0), StrokePoint::new(2.0, 0.0, 1.0)];
        let make_brush = |fade_steps: u32| {
            let mut brush = BrushSettings {
                size: 2.0,
                spacing: 1.0,
                spacing_enabled: true,
                smoothing: Smoothing { enabled: false, ..Default::default() },
                ..Default::default()
            };
            brush.shape_dynamics.enabled = true;
            brush.shape_dynamics.size.control = Control::Fade;
            brush.shape_dynamics.size.fade_steps = fade_steps;
            brush.shape_dynamics.size.minimum = 0.0;
            brush
        };
        let run = |brush: &BrushSettings, background_eraser: bool, max_steps: Option<u64>| {
            let mut generator = DabGenerator::new(brush, 1.0);
            if background_eraser {
                generator = generator.for_background_eraser();
            }
            if let Some(limit) = max_steps {
                generator = generator.with_max_steps(limit);
            }
            let (mut dabs, mut dual) = (Vec::new(), Vec::new());
            generator.push(&pts, &mut dabs, &mut dual);
            generator.finish(&mut dabs, &mut dual);
            (dabs.len(), generator.dabs_dropped())
        };
        for background_eraser in [false, true] {
            let fade_one = make_brush(1);
            assert_eq!(run(&fade_one, background_eraser, None), (1, false));
            assert_eq!(
                run(&fade_one, background_eraser, Some(1)),
                (1, false),
                "terminal zero Size Fade at step 1 must stay quiet (background_eraser={background_eraser})"
            );

            let fade_two = make_brush(2);
            assert_eq!(run(&fade_two, background_eraser, None), (2, false));
            assert_eq!(
                run(&fade_two, background_eraser, Some(1)),
                (1, true),
                "non-terminal Size Fade blocked by step budget must report dropped (background_eraser={background_eraser})"
            );
        }
    }

    #[test]
    fn speed_spacing_pressure_size_with_zero_fade_reports_later_positive_pressure_drop() {
        let mut brush = BrushSettings {
            size: 10.0,
            spacing_enabled: false,
            pressure_size: true,
            smoothing: Smoothing { enabled: false, ..Default::default() },
            ..Default::default()
        };
        brush.shape_dynamics.enabled = true;
        brush.shape_dynamics.size.control = Control::Fade;
        brush.shape_dynamics.size.fade_steps = 1;
        brush.shape_dynamics.size.minimum = 0.0;

        let pt = |x: f64, pressure: f32, time: f64| StrokePoint { time, ..StrokePoint::new(x, 0.0, pressure) };
        let run = |pts: &[StrokePoint], max_steps: Option<u64>| {
            let mut generator = DabGenerator::new(&brush, 1.0);
            if let Some(limit) = max_steps {
                generator = generator.with_max_steps(limit);
            }
            let (mut dabs, mut dual) = (Vec::new(), Vec::new());
            generator.push(pts, &mut dabs, &mut dual);
            generator.finish(&mut dabs, &mut dual);
            (dabs.len(), generator.dabs_dropped())
        };

        let recovers = [pt(0.0, 1.0, 0.0), pt(1.0, 0.0, 8.0), pt(2.0, 1.0, 16.0)];
        let (uncapped_count, uncapped_dropped) = run(&recovers, None);
        assert!(uncapped_count > 1 && !uncapped_dropped);
        assert_eq!(run(&recovers, Some(1)), (1, true), "positive-pressure speed-spacing dab after a zero-pressure slot must report dropped");

        let stays_zero = [pt(0.0, 1.0, 0.0), pt(1.0, 0.0, 8.0), pt(2.0, 0.0, 16.0)];
        assert_eq!(run(&stays_zero, Some(1)), (1, false), "speed-spacing slots that all have zero pressure must stay quiet");
    }

    #[test]
    fn distance_spacing_pressure_size_with_zero_fade_reports_later_positive_pressure_drop() {
        let mut brush = BrushSettings {
            size: 10.0,
            spacing: 0.25,
            spacing_enabled: true,
            pressure_size: true,
            smoothing: Smoothing { enabled: false, ..Default::default() },
            ..Default::default()
        };
        brush.shape_dynamics.enabled = true;
        brush.shape_dynamics.size.control = Control::Fade;
        brush.shape_dynamics.size.fade_steps = 1;
        brush.shape_dynamics.size.minimum = 0.0;

        let pt = |x: f64, pressure: f32| StrokePoint::new(x, 0.0, pressure);
        let run = |pts: &[StrokePoint], max_steps: Option<u64>| {
            let mut generator = DabGenerator::new(&brush, 1.0);
            if let Some(limit) = max_steps {
                generator = generator.with_max_steps(limit);
            }
            let (mut dabs, mut dual) = (Vec::new(), Vec::new());
            generator.push(pts, &mut dabs, &mut dual);
            generator.finish(&mut dabs, &mut dual);
            (dabs.len(), generator.dabs_dropped())
        };

        let recovers = [pt(0.0, 1.0), pt(1.0, 0.0), pt(2.9, 0.0), pt(3.1, 1.0)];
        assert_eq!(run(&recovers, None), (2, false));
        assert_eq!(run(&recovers, Some(1)), (1, true), "positive-pressure distance-spacing dab after a zero-pressure cut-short segment must report dropped");
    }

    #[test]
    fn airbrush_backlog_and_timed_loop_pressure_size_with_zero_fade() {
        let make_brush = |build_up_rate: f32, pressure_size: bool| {
            let mut brush = BrushSettings {
                size: 10.0,
                spacing: 0.25,
                spacing_enabled: true,
                build_up: true,
                build_up_rate,
                pressure_size,
                smoothing: Smoothing { enabled: false, ..Default::default() },
                ..Default::default()
            };
            brush.shape_dynamics.enabled = true;
            brush.shape_dynamics.size.control = Control::Fade;
            brush.shape_dynamics.size.fade_steps = 1;
            brush.shape_dynamics.size.minimum = 0.0;
            brush
        };
        let pt = |pressure: f32, time: f64| StrokePoint { time, ..StrokePoint::new(10.0, 10.0, pressure) };
        let run = |brush: &BrushSettings, pts: &[StrokePoint], max_steps: Option<u64>| {
            let mut generator = DabGenerator::new(brush, 1.0);
            if let Some(limit) = max_steps {
                generator = generator.with_max_steps(limit);
            }
            let (mut dabs, mut dual) = (Vec::new(), Vec::new());
            generator.push(pts, &mut dabs, &mut dual);
            generator.finish(&mut dabs, &mut dual);
            (dabs.len(), generator.dabs_dropped())
        };

        // Backlog branch (dt > 512 * iv, iv = 1 ms): omitted positive-pressure intermediates must flag dropped
        // even though the endpoint has pressure == 0.
        let backlog_brush = make_brush(1000.0, true);
        let (count, dropped) = run(&backlog_brush, &[pt(1.0, 0.0), pt(0.0, 513.0)], None);
        assert_eq!(count, 2);
        assert!(dropped, "backlog cap omitting positive-pressure intermediate dabs must report dropped");

        let (zero_count, zero_dropped) = run(&backlog_brush, &[pt(0.0, 0.0), pt(0.0, 513.0)], None);
        assert_eq!(zero_count, 0);
        assert!(!zero_dropped, "all-zero-pressure airbrush backlog must stay quiet");

        let terminal_fade_brush = make_brush(1000.0, false);
        assert_eq!(
            run(&terminal_fade_brush, &[pt(1.0, 0.0), pt(1.0, 513.0)], None),
            (2, false),
            "terminal Size Fade without pressure_size must stay quiet on an airbrush backlog"
        );

        // Timed loop branch (iv = 10 ms) after budget 2 (consumed by emit_first): zero-pressure slot then positive-pressure slot.
        let timed_brush = make_brush(100.0, true);
        let recovers = [pt(1.0, 0.0), pt(0.0, 10.0), pt(1.0, 20.0)];
        let (uncapped_count, uncapped_dropped) = run(&timed_brush, &recovers, None);
        assert!(uncapped_count > 2 && !uncapped_dropped);
        assert_eq!(run(&timed_brush, &recovers, Some(2)), (2, true), "positive-pressure airbrush dab after a zero-pressure slot must report dropped");
        assert_eq!(
            run(&timed_brush, &[pt(1.0, 0.0), pt(0.0, 10.0), pt(0.0, 20.0)], Some(2)),
            (2, false),
            "zero-pressure airbrush slots past budget must stay quiet"
        );
    }

    #[test]
    fn open_end_withheld_endpoint_does_not_flag_dropped_until_path_moves_past() {
        let brush = BrushSettings { size: 40.0, spacing: 0.25, ..Default::default() }; // 10 px spacing
        let run = |pts: &[StrokePoint], max_steps: Option<u64>| {
            let mut generator = DabGenerator::new(&brush, 1.0).for_color_replacement();
            if let Some(limit) = max_steps {
                generator = generator.with_max_steps(limit);
            }
            let (mut dabs, mut dual) = (Vec::new(), Vec::new());
            generator.push(pts, &mut dabs, &mut dual);
            generator.finish(&mut dabs, &mut dual);
            (dabs.len(), generator.dabs_dropped())
        };

        // Ending exactly one spacing interval away: open_end withholds the endpoint dab,
        // so an unrestricted stroke emits only the initial dab and a 1-step cap dropped nothing.
        let exact_end = [StrokePoint::new(0.0, 0.0, 1.0), StrokePoint::new(10.0, 0.0, 1.0)];
        assert_eq!(run(&exact_end, None), (1, false));
        assert_eq!(run(&exact_end, Some(1)), (1, false), "withheld open_end endpoint must not flag dropped");

        // Moving past that endpoint releases the held dab, which the 1-step cap genuinely drops.
        let past_end = [StrokePoint::new(0.0, 0.0, 1.0), StrokePoint::new(10.0, 0.0, 1.0), StrokePoint::new(15.0, 0.0, 1.0)];
        assert_eq!(run(&past_end, None), (2, false));
        assert_eq!(run(&past_end, Some(1)), (1, true), "moving past the held endpoint must flag dropped");
    }
}

#[cfg(test)]
mod streaming_tests {
    use super::*;

    /// The step-by-step walk before the steps were streamed: every step of a point is collected
    /// first, then built. The streamed walk must produce the same dabs. Points go through the
    /// generator's smoothing whole first (Smoothing's rounded corners at 0 %, #2138, or the smoother).
    fn buffered(brush: &BrushSettings, pts: &[StrokePoint]) -> (Vec<Dab>, Vec<Dab>) {
        let brush = brush.bounded_for_render();
        let mut smoothing = DabGenerator::new(&brush, 1.0);
        let mut walker = DabGenerator::new(&brush, 1.0).walker;
        let mut dual_walker = brush.dual_brush.enabled.then(|| PathWalker::new(None));
        let (mut builder, mut dual_builder) = (DabBuilder::new(&brush), brush.dual_brush.enabled.then(|| DualBuilder::new(&brush)));
        let (mut dabs, mut dual) = (Vec::new(), Vec::new());
        let mut sm = Vec::new();
        for p in pts {
            smoothing.smooth(*p, p.pressure_present, &mut sm);
        }
        smoothing.finish_smoothing(&mut sm);
        for p in sm {
            let p = apply_pose(&builder.brush, p);
            let mut steps = Vec::new();
            walker.push_indexed(p, &|q, step| step_len_for(&brush, q, step), &mut |s| steps.push(s));
            for s in &steps {
                builder.build(s, &mut dabs);
            }
            if let (Some(w), Some(db)) = (dual_walker.as_mut(), dual_builder.as_mut()) {
                let mut steps = Vec::new();
                w.push(p, &|q| db.step_len(q), &mut |s| steps.push(s));
                for s in &steps {
                    db.build(s, &mut dual);
                }
            }
        }
        let mut steps = Vec::new();
        walker.finish(&mut |s| steps.push(s));
        for s in &steps {
            builder.build(s, &mut dabs);
        }
        if let (Some(w), Some(db)) = (dual_walker.as_mut(), dual_builder.as_mut()) {
            let mut steps = Vec::new();
            w.finish(&mut |s| steps.push(s));
            for s in &steps {
                db.build(s, &mut dual);
            }
        }
        (dabs, dual)
    }

    fn streamed(brush: &BrushSettings, pts: &[StrokePoint], chunk: usize) -> (Vec<Dab>, Vec<Dab>) {
        let mut g = DabGenerator::new(brush, 1.0);
        let (mut dabs, mut dual) = (Vec::new(), Vec::new());
        for c in pts.chunks(chunk) {
            g.push(c, &mut dabs, &mut dual);
        }
        g.finish(&mut dabs, &mut dual);
        (dabs, dual)
    }

    fn path() -> Vec<StrokePoint> {
        let mut pts = Vec::new();
        for i in 0..40 {
            let t = f64::from(i);
            let mut p = StrokePoint::new(10.0 + t * 9.3, 50.0 + (t * 0.7).sin() * 30.0, 0.3 + 0.7 * ((t * 0.31).sin().abs() as f32));
            p.time = t * 7.0;
            pts.push(p);
        }
        pts
    }

    #[test]
    fn streamed_dabs_equal_the_buffered_walk() {
        let mut variants: Vec<BrushSettings> = vec![BrushSettings::default()];
        variants.push(BrushSettings { size: 14.0, spacing: 0.05, ..BrushSettings::default() });
        variants.push(BrushSettings { size: 1.0, aliased: true, ..BrushSettings::default() });
        variants.push(BrushSettings { size: 9.0, spacing_enabled: false, ..BrushSettings::default() });
        variants.push(BrushSettings { size: 12.0, build_up: true, build_up_rate: 40.0, ..BrushSettings::default() });
        let mut rich = BrushSettings { size: 18.0, spacing: 0.2, ..BrushSettings::default() };
        rich.scattering.enabled = true;
        rich.scattering.scatter.jitter = 0.5;
        rich.scattering.count = 3;
        rich.dual_brush.enabled = true;
        rich.dual_brush.size = 8.0;
        rich.dual_brush.count = 2;
        rich.shape_dynamics.enabled = true;
        rich.shape_dynamics.size.jitter = 0.6;
        rich.smoothing.amount = 0.5;
        variants.push(rich);
        for (n, b) in variants.iter().enumerate() {
            let (want, want_dual) = buffered(b, &path());
            assert!(want.len() > 10, "variant {n}: {} dabs", want.len());
            for chunk in [1, 7, 1000] {
                let (got, got_dual) = streamed(b, &path(), chunk);
                assert_eq!(got, want, "variant {n}, chunk {chunk}");
                assert_eq!(got_dual, want_dual, "variant {n}, chunk {chunk} (dual)");
            }
        }
    }

    #[test]
    fn a_nan_opacity_flow_hardness_or_spacing_paints_as_the_default() {
        let pts = path();
        let base = BrushSettings { size: 10.0, ..BrushSettings::default() };
        let (want, _) = streamed(&base, &pts, 1000);
        for broken in [
            BrushSettings { opacity: f32::NAN, ..base.clone() },
            BrushSettings { flow: f32::NAN, ..base.clone() },
            BrushSettings { hardness: f32::NAN, ..base.clone() },
            BrushSettings { spacing: f32::NAN, ..base.clone() },
        ] {
            // The default brush has opacity, flow and hardness 1 and spacing 0.1, as `base` does.
            let (got, _) = streamed(&broken, &pts, 1000);
            assert_eq!(got, want);
            let b = broken.bounded_for_render();
            assert!(b.opacity.is_finite() && b.flow.is_finite() && b.hardness.is_finite() && b.spacing.is_finite());
        }
        // Finite values are not touched, even out of range.
        let odd = BrushSettings { opacity: 3.0, flow: f32::NEG_INFINITY, spacing: f32::INFINITY, ..base };
        let b = odd.bounded_for_render();
        assert_eq!((b.opacity, b.flow, b.spacing), (3.0, f32::NEG_INFINITY, f32::INFINITY));
    }

    #[test]
    fn a_nan_dual_hardness_or_spacing_paints_as_the_default() {
        let pts = path();
        let mut explicit = BrushSettings { size: 10.0, ..BrushSettings::default() };
        explicit.dual_brush.enabled = true;
        explicit.dual_brush.size = 6.0;
        explicit.dual_brush.hardness = 1.0;
        explicit.dual_brush.spacing = 0.25;
        let (_, want_dual) = streamed(&explicit, &pts, 1000);
        assert!(!want_dual.is_empty());
        let mut broken = explicit.clone();
        broken.dual_brush.spacing = f32::NAN;
        assert_eq!(streamed(&broken, &pts, 1000).1, want_dual);
        broken.dual_brush.hardness = f32::NAN;
        let b = broken.bounded_for_render();
        assert_eq!((b.dual_brush.hardness, b.dual_brush.spacing), (1.0, 0.25));
    }

    #[test]
    fn a_point_without_a_position_does_not_poison_a_smoothed_stroke() {
        let mut brush = BrushSettings { size: 8.0, ..BrushSettings::default() };
        brush.smoothing.amount = 0.6;
        let clean = path();
        let mut dirty = clean.clone();
        dirty.insert(10, StrokePoint::new(f64::NAN, 40.0, 1.0));
        dirty.insert(20, StrokePoint::new(30.0, f64::INFINITY, 1.0));
        assert_eq!(streamed(&brush, &dirty, 1000).0, streamed(&brush, &clean, 1000).0);
        brush.smoothing.amount = 0.0;
        assert_eq!(streamed(&brush, &dirty, 1000).0, streamed(&brush, &clean, 1000).0);
    }

    #[test]
    fn a_long_pixel_grid_segment_streams() {
        let brush = BrushSettings { size: 1.0, aliased: true, spacing: 1.0, ..BrushSettings::default() };
        let (dabs, _) = streamed(&brush, &[StrokePoint::new(0.0, 0.0, 1.0), StrokePoint::new(2.0e6, 3.0, 1.0)], 1000);
        assert_eq!(dabs.len(), 2_000_001);
    }
}

#[cfg(test)]
mod grid_bridge_tests {
    use super::*;

    fn walk(mut walker: PathWalker, pts: &[StrokePoint]) -> Vec<StrokePoint> {
        let mut steps = Vec::new();
        let mut out = |s: StepInput| steps.push(s.point);
        for p in pts {
            walker.push(*p, &|_: &StrokePoint| 1.0, &mut out);
        }
        walker.finish(&mut out);
        steps
    }

    fn at(x: f64, y: f64, time: f64) -> StrokePoint {
        StrokePoint { time, ..StrokePoint::new(x, y, 1.0) }
    }

    /// #9059 review: the bridge joins pixel steps only. Speed spacing leaves its gaps on purpose
    /// (Spacing off: faster movement spreads the dabs out), so a pixel segment after one starts
    /// afresh instead of filling the gap back in from the cell before it.
    #[test]
    fn a_pixel_segment_after_speed_spacing_leaves_its_gap() {
        // A fast 8 px move in 60 ms: speed steps about every 1.07 px, the last (at 7.97) half a pixel
        // short of the move's end. The segment after it has no timestamps, so it takes pixel steps.
        let pts = [at(0.5, 0.5, 0.0), at(8.5, 0.5, 60.0), at(12.5, 0.5, 60.0)];
        let steps = walk(PathWalker::new(None).speed_spacing(SPEED_SPACING_MS).pixel_grid(0.5), &pts);
        let xs: Vec<f64> = steps.iter().map(|p| p.x).collect();
        assert!(xs.iter().all(|x| !(8.0..9.4).contains(x)), "no cell filled in after the last speed step: {xs:?}");
        assert!(xs.windows(2).all(|w| w[1] > w[0]), "forward only: {xs:?}");
        assert!(steps.windows(2).all(|w| w[1].time >= w[0].time), "time runs on: {steps:?}");
    }

    /// #9059 review: a cell filled in at a bend takes the pressure and time between its two
    /// neighbours, not the later one's, so pressure dynamics change across it.
    #[test]
    fn a_bridged_cell_blends_its_neighbours_dynamics() {
        // Shallow, then steep: the steep segment's first step lands two cells from the last one.
        let bend = [(0.3, 0.6), (10.6, 3.0), (13.0, 14.0)];
        let pts: Vec<_> = bend.iter().enumerate().map(|(i, &(x, y))| StrokePoint { pressure: 0.5 * i as f32, ..at(x, y, 100.0 * i as f64) }).collect();
        let steps = walk(PathWalker::new(None).pixel_grid(0.5), &pts);
        let cell = |p: &StrokePoint| (grid_cell(p.x, 0.5), grid_cell(p.y, 0.5));
        for w in steps.windows(2) {
            let ((ax, ay), (bx, by)) = (cell(&w[0]), cell(&w[1]));
            assert!((bx - ax).abs() <= 1.0 && (by - ay).abs() <= 1.0, "8-connected: {:?} then {:?}", w[0], w[1]);
            assert!(w[1].time > w[0].time && w[1].pressure > w[0].pressure, "dynamics run on: {:?} then {:?}", w[0], w[1]);
        }
    }
}

#[cfg(test)]
#[path = "smoothing_lag_tests.rs"]
mod smoothing_lag_tests;

#[cfg(test)]
#[path = "eraser_light_pressure_tests.rs"]
mod eraser_light_pressure_tests;

#[cfg(test)]
#[path = "smoothing_long_stroke_lag_tests.rs"]
mod smoothing_long_stroke_lag_tests;

#[cfg(test)]
#[path = "pen_tilt_angle_tests.rs"]
mod pen_tilt_angle_tests;

#[cfg(test)]
mod rotation_presence_interpolation_tests {
    use super::*;

    #[test]
    fn incoming_rotation_presence_is_resolved_before_interpolation() {
        let previous = StrokePoint { rotation: 90.0, rotation_present: Some(true), ..Default::default() };
        for (rotation, rotation_present, expected) in [(0.0, None, false), (90.0, None, true), (90.0, Some(false), false), (0.0, Some(true), true)] {
            let input = StrokePoint { rotation, rotation_present, ..Default::default() };
            for point in [pull(&previous, &input, 0.5), lerp_pt(&previous, &input, 0.5)] {
                assert_eq!(point.rotation, (90.0 + rotation) * 0.5, "numeric rotation is unchanged for other controls");
                assert_eq!(point.rotation_present.unwrap_or(point.rotation != 0.0), expected, "presence belongs to the original input");
            }
        }
        let unknown_zero = StrokePoint { rotation: 0.0, rotation_present: None, ..Default::default() };
        for (f, expected) in [(0.0, false), (1.0, true)] {
            let point = lerp_pt(&unknown_zero, &previous, f);
            assert_eq!(point.rotation_present.unwrap_or(point.rotation != 0.0), expected, "interpolation endpoints keep their own presence");
        }
    }
}

#[cfg(test)]
mod corner_curve_tests {
    use super::*;

    #[test]
    fn arc_turns_the_barrel_the_shorter_way_across_zero() {
        let mut c = CornerCurve::new(None, false);
        let mut out = Vec::new();
        c.push(StrokePoint { rotation: 350.0, ..StrokePoint::new(0.0, 0.0, 1.0) }, &mut out);
        c.push(StrokePoint { rotation: 10.0, ..StrokePoint::new(100.0, 0.0, 1.0) }, &mut out);
        c.push(StrokePoint { rotation: 10.0, ..StrokePoint::new(100.0, 100.0, 1.0) }, &mut out);
        assert!(out.len() > 3, "the corner is an arc of several pieces: {}", out.len());
        for p in &out {
            assert!(p.rotation >= 350.0 || p.rotation <= 10.0, "rotation {} goes the long way round", p.rotation);
        }
    }
}
