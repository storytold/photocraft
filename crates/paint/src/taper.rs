//! Stroke taper: thin, pointed stroke ends instead of a blob where the pen lands or lifts.
//!
//! A tablet reports its pressure a little late: the first samples of a stroke often already carry
//! most of the pressure, and the last ones before the lift still do. With Size or Opacity on Pen
//! Pressure the stroke then starts and ends in a round cap of nearly full width. The taper scales
//! the pressure down near each end, by arc length along the painted (smoothed) path:
//!
//! - **Start** is applied as the points arrive ([`StartTaper`], used by the dab generator), so the
//!   live stroke shows it at once and the commit gives the same pixels.
//! - **End** needs to know where the stroke ends, so it can only be applied to the whole stroke.
//!   [`for_commit`] does it when the stroke is committed: the stroke is rendered again with the
//!   tapered points, and its end narrows to a point at pen-up.
//!
//! Lengths are document pixels. A stroke shorter than both tapers shrinks them in proportion, so a
//! short dash still reaches full pressure in the middle. Brushes without pressure dynamics are
//! unaffected (the taper only changes the pressure the dynamics read).

use serde::{Deserialize, Serialize};

use crate::StrokePoint;
use crate::brush::BrushSettings;
use crate::dynamics::lerp_pt;

/// The longest taper, in document pixels.
pub const MAX_TAPER_PX: f32 = 2000.0;
/// Within a taper, segments are cut to at most this length (document pixels): the walker
/// interpolates pressure linearly between points, so two points 100 px apart would spread the
/// taper over the whole segment, or zero it, instead of over the taper's length.
const STEP_PX: f64 = 1.0;
/// At most this many cuts per segment.
const MAX_CUTS: usize = 4096;

/// The cuts that divide a segment `len` long into pieces of at most [`STEP_PX`].
fn cuts(len: f64) -> usize {
    if len > STEP_PX { ((len / STEP_PX).ceil() as usize).min(MAX_CUTS) } else { 1 }
}

/// Taper lengths in document pixels; 0 switches that end off (the default: no taper).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct Taper {
    /// Distance over which the stroke's start grows from nothing to the pen's pressure.
    pub start: f32,
    /// Distance over which the stroke's end shrinks from the pen's pressure to nothing.
    pub end: f32,
}

impl Taper {
    /// Lengths clamped to `0..=MAX_TAPER_PX`; NaN and negative lengths are 0 (off).
    pub fn sanitized(&self) -> Self {
        let clean = |v: f32| if v > 0.0 { v.min(MAX_TAPER_PX) } else { 0.0 };
        Self { start: clean(self.start), end: clean(self.end) }
    }

    pub fn is_off(&self) -> bool {
        let t = self.sanitized();
        t.start == 0.0 && t.end == 0.0
    }
}

/// The pressure factor `d` pixels from a stroke end, for a taper of length `len`: 0 at the end,
/// 1 from `len` on. `t·(2 − t)` starts with a constant slope, so the end is a point rather than a
/// rounded bulb, and meets full pressure with zero slope, so there is no visible joint.
pub fn ramp(d: f64, len: f32) -> f32 {
    if !(len > 0.0) {
        return 1.0;
    }
    let t = d / f64::from(len);
    if !(t > 0.0) {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    (t * (2.0 - t)) as f32
}

/// Incremental start taper: feed the stroke's points in order.
#[derive(Clone, Debug, Default)]
pub struct StartTaper {
    len: f32,
    travelled: f64,
    /// The last point fed, before scaling.
    last: Option<StrokePoint>,
}

impl StartTaper {
    pub fn new(len: f32) -> Self {
        Self { len: Taper { start: len, end: 0.0 }.sanitized().start, travelled: 0.0, last: None }
    }

    /// Is there anything to do? Off, points pass through unchanged.
    pub fn active(&self) -> bool {
        self.len > 0.0
    }

    /// Append `p` with its pressure scaled by its distance from the stroke's first point. A segment
    /// that starts within the taper is cut first (see [`STEP_PX`]).
    pub fn push(&mut self, p: StrokePoint, out: &mut Vec<StrokePoint>) {
        if !self.active() || !(p.x.is_finite() && p.y.is_finite()) {
            out.push(p);
            return;
        }
        if let Some(prev) = self.last {
            let seg = (p.x - prev.x).hypot(p.y - prev.y);
            if self.travelled < f64::from(self.len) {
                let n = cuts(seg);
                for i in 1..n {
                    let f = i as f64 / n as f64;
                    let mut q = lerp_pt(&prev, &p, f);
                    q.pressure *= ramp(self.travelled + seg * f, self.len);
                    out.push(q);
                }
            }
            self.travelled += seg;
        }
        self.last = Some(p);
        let mut q = p;
        q.pressure *= ramp(self.travelled, self.len);
        out.push(q);
    }
}

/// `pts` with every segment that reaches into a taper (the first `t.start` or last `t.end`
/// pixels) cut into pieces of at most [`STEP_PX`], and at the point where each taper ends. Other
/// segments, and non-finite points, stay.
pub fn densify(pts: &[StrokePoint], t: &Taper) -> Vec<StrokePoint> {
    let t = t.sanitized();
    let lens = arc_lengths(pts);
    let total = lens.last().copied().unwrap_or(0.0);
    let (head, tail) = (f64::from(t.start), total - f64::from(t.end));
    let mut out = Vec::with_capacity(pts.len());
    let mut prev: Option<(StrokePoint, f64)> = None;
    for (p, s) in pts.iter().zip(lens) {
        if !(p.x.is_finite() && p.y.is_finite()) {
            out.push(*p);
            continue;
        }
        if let Some((a, sa)) = prev
            && (sa < head || s > tail)
        {
            let n = cuts(s - sa);
            let mut at: Vec<f64> = (1..n).map(|i| i as f64 / n as f64).collect();
            // Where a taper reaches full pressure inside the segment, a point of its own: with both
            // tapers fitted to one short segment, its ends are 0 and only that point keeps the stroke.
            for edge in [head, tail] {
                if sa < edge && edge < s {
                    at.push((edge - sa) / (s - sa));
                }
            }
            at.sort_by(f64::total_cmp);
            at.dedup_by(|b, a| (*b - *a).abs() < 1e-9);
            out.extend(at.into_iter().map(|f| lerp_pt(&a, p, f)));
        }
        out.push(*p);
        prev = Some((*p, s));
    }
    out
}

/// Distance along `pts` from the first point to each point (non-finite points add nothing).
fn arc_lengths(pts: &[StrokePoint]) -> Vec<f64> {
    let mut out = Vec::with_capacity(pts.len());
    let (mut acc, mut last): (f64, Option<(f64, f64)>) = (0.0, None);
    for p in pts {
        if p.x.is_finite() && p.y.is_finite() {
            if let Some((x, y)) = last {
                acc += (p.x - x).hypot(p.y - y);
            }
            last = Some((p.x, p.y));
        }
        out.push(acc);
    }
    out
}

/// The taper lengths `t` shrunk to fit a stroke `total` pixels long: both in proportion when
/// they would overlap.
pub fn fit(t: &Taper, total: f64) -> Taper {
    let t = t.sanitized();
    let sum = f64::from(t.start) + f64::from(t.end);
    if sum <= total || sum == 0.0 {
        return t;
    }
    let k = (total.max(0.0) / sum) as f32;
    Taper { start: t.start * k, end: t.end * k }
}

/// Scale the pressure of a whole stroke by both tapers (lengths used as given).
pub fn apply(pts: &mut [StrokePoint], t: &Taper) {
    let t = t.sanitized();
    if t.start == 0.0 && t.end == 0.0 {
        return;
    }
    let lens = arc_lengths(pts);
    let total = lens.last().copied().unwrap_or(0.0);
    for (p, s) in pts.iter_mut().zip(lens) {
        p.pressure *= ramp(s, t.start) * ramp(total - s, t.end);
    }
}

/// Prepare a stroke for its commit. With an end taper the points are smoothed here (with the
/// brush's own smoothing, `zoom` as for the stroke, after Smooth Curves), both tapers fitted to
/// the smoothed path and applied, and the returned brush has smoothing, Smooth Curves and the
/// start taper switched off so the renderer doesn't apply them twice. The bool says whether anything changed: then the live stroke's pixels
/// (rendered without the end taper) can't stand in for the commit.
///
/// Without an end taper nothing changes: the renderer applies the start taper as it goes, exactly
/// as the live stroke did.
pub fn for_commit(mut brush: BrushSettings, pts: Vec<StrokePoint>, zoom: f32) -> (BrushSettings, Vec<StrokePoint>, bool) {
    let t = brush.taper.sanitized();
    if t.end == 0.0 || pts.len() < 2 {
        return (brush, pts, false);
    }
    // A point without pen data takes the pose's pressure, tilt and rotation first, as the dab
    // generator resolves it for the live stroke: replayed unresolved, the pose would replace the
    // tapered pressure.
    let pts: Vec<StrokePoint> = pts.into_iter().map(|p| if p.pressure_present { p } else { crate::dynamics::resolve_no_pen(&brush, p) }).collect();
    let input = if brush.smooth_curves { crate::stroke_curve::fit_points(&pts, crate::dynamics::airbrush_backlog_ms(&brush)) } else { pts };
    let smoothed = crate::dynamics::smooth_points(&brush.smoothing, zoom, &input);
    let total = arc_lengths(&smoothed).last().copied().unwrap_or(0.0);
    let fitted = fit(&t, total);
    let mut out = densify(&smoothed, &fitted);
    // A Brush Pose pressure override replaces the pen's pressure; the taper then shapes that.
    if let Some(pressure) = take_pose_pressure(&mut brush) {
        out.iter_mut().for_each(|p| p.pressure = pressure);
    }
    apply(&mut out, &fitted);
    // The walker's first dab is at the stroke's start, where a start taper leaves no pressure, and
    // a stroke shorter than one spacing step gets no other: it would paint nothing. It commits as
    // one dab at its fullest point instead (a tap paints a dot).
    if t.start > 0.0
        && let Some(peak) = out.iter().copied().max_by(|a, b| a.pressure.total_cmp(&b.pressure))
        && arc_lengths(&out).last().copied().unwrap_or(0.0) < crate::dynamics::step_len_for(&brush, &peak, 0)
    {
        out = vec![peak];
    }
    brush.smoothing.enabled = false;
    brush.smooth_curves = false;
    brush.taper = Taper::default();
    (brush, out, true)
}

/// A Brush Pose pressure override would replace the tapered pressure when the dabs are built, so
/// with a taper the override's pressure is applied before the taper instead: this switches the
/// override off in `brush` and returns its pressure. `None` without an override.
pub fn take_pose_pressure(brush: &mut BrushSettings) -> Option<f32> {
    let pose = &mut brush.pose;
    if !(pose.enabled && pose.override_pressure) {
        return None;
    }
    pose.override_pressure = false;
    Some(pose.pressure)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: usize, step: f64, pressure: f32) -> Vec<StrokePoint> {
        (0..n).map(|i| StrokePoint::new(i as f64 * step, 0.0, pressure)).collect()
    }

    #[test]
    fn ramp_is_nothing_at_the_end_and_full_past_the_length() {
        assert_eq!(ramp(0.0, 10.0), 0.0);
        assert_eq!(ramp(10.0, 10.0), 1.0);
        assert_eq!(ramp(50.0, 10.0), 1.0);
        // Halfway in, the pressure is partway up, and past a straight ramp: the join to full pressure is smooth.
        let half = ramp(5.0, 10.0);
        assert!(half > 0.5 && half < 1.0, "{half}");
        // Off, or a broken length: full pressure everywhere.
        assert_eq!(ramp(0.0, 0.0), 1.0);
        assert_eq!(ramp(0.0, f32::NAN), 1.0);
        assert_eq!(ramp(f64::NAN, 10.0), 0.0);
    }

    #[test]
    fn ramp_rises_monotonically() {
        let mut prev = 0.0;
        for i in 0..=100 {
            let v = ramp(f64::from(i) * 0.1, 10.0);
            assert!(v >= prev, "{v} < {prev} at {i}");
            prev = v;
        }
    }

    #[test]
    fn start_taper_matches_the_whole_stroke_taper() {
        // Sparse points (5 px apart), so both sides have to cut the segments in the taper.
        let pts = line(12, 5.0, 0.8);
        let t = Taper { start: 15.0, end: 0.0 };
        let mut whole = densify(&pts, &t);
        apply(&mut whole, &t);
        let mut inc = StartTaper::new(15.0);
        let mut live = Vec::new();
        for p in &pts {
            inc.push(*p, &mut live);
        }
        assert_eq!(whole, live);
        assert_eq!(live.first().map(|q| q.pressure), Some(0.0));
        assert_eq!(live.last().map(|q| q.pressure), Some(0.8));
    }

    #[test]
    fn a_stroke_of_two_far_points_tapers_over_the_taper_length_not_the_segment() {
        // Two clicks 100 px apart (a straight line): the taper must not spread over the segment,
        // nor zero it, when the walker interpolates pressure between points.
        let brush = BrushSettings { taper: Taper { start: 20.0, end: 20.0 }, ..Default::default() };
        let (_, p, _) = for_commit(brush, vec![StrokePoint::new(0.0, 0.0, 1.0), StrokePoint::new(100.0, 0.0, 1.0)], 1.0);
        let full = p.iter().filter(|q| q.pressure >= 1.0).count();
        assert!(full > 0, "the middle keeps full pressure");
        // The point where the start taper ends is near 20 px, not near 50.
        let first_full = p.iter().find(|q| q.pressure >= 1.0).map(|q| q.x).unwrap_or(f64::MAX);
        assert!(first_full < 30.0, "full pressure from {first_full} px");
    }

    #[test]
    fn a_pose_pressure_override_is_tapered_too() {
        let mut brush = BrushSettings { taper: Taper { start: 10.0, end: 10.0 }, ..Default::default() };
        brush.pose.enabled = true;
        brush.pose.override_pressure = true;
        brush.pose.pressure = 0.6;
        let (b, p, _) = for_commit(brush, line(50, 1.0, 1.0), 1.0);
        assert!(!b.pose.override_pressure, "the dabs no longer replace the tapered pressure");
        assert_eq!(p.first().map(|q| q.pressure), Some(0.0));
        assert!(p.iter().all(|q| q.pressure <= 0.6), "the override's pressure is the most");
        assert!(p.iter().any(|q| q.pressure == 0.6));
    }

    #[test]
    fn end_taper_thins_the_last_points_to_nothing() {
        let mut pts = line(40, 1.0, 1.0);
        apply(&mut pts, &Taper { start: 0.0, end: 10.0 });
        assert_eq!(pts[39].pressure, 0.0);
        assert!(pts[35].pressure < pts[30].pressure);
        assert_eq!(pts[20].pressure, 1.0);
        assert_eq!(pts[0].pressure, 1.0);
    }

    #[test]
    fn short_strokes_shrink_both_tapers_in_proportion() {
        let asked = Taper { start: 30.0, end: 10.0 };
        let t = fit(&asked, 20.0);
        assert!(t.start + t.end <= 20.0 + 1e-4, "the tapers fit the stroke: {t:?}");
        assert!((t.start / t.end - asked.start / asked.end).abs() < 1e-4, "in proportion: {t:?}");
        assert_eq!(fit(&Taper { start: 5.0, end: 5.0 }, 100.0), Taper { start: 5.0, end: 5.0 }, "a long stroke keeps them");
    }

    #[test]
    fn bad_lengths_are_off_and_huge_ones_are_bounded() {
        assert!(Taper { start: f32::NAN, end: -3.0 }.is_off());
        assert!(Taper { start: 1e9, end: 0.0 }.sanitized().start <= MAX_TAPER_PX);
    }

    #[test]
    fn commit_without_end_taper_changes_nothing() {
        let brush = BrushSettings { taper: Taper { start: 10.0, end: 0.0 }, ..Default::default() };
        let pts = line(10, 2.0, 1.0);
        let (b, p, changed) = for_commit(brush.clone(), pts.clone(), 1.0);
        assert!(!changed);
        assert_eq!((b, p), (brush, pts));
    }

    #[test]
    fn commit_with_end_taper_bakes_both_ends_into_the_points() {
        let brush = BrushSettings { taper: Taper { start: 10.0, end: 10.0 }, ..Default::default() };
        let (b, p, changed) = for_commit(brush, line(50, 1.0, 1.0), 1.0);
        assert!(changed);
        assert!(b.taper.is_off() && !b.smoothing.enabled);
        assert_eq!(p.first().map(|q| q.pressure), Some(0.0));
        assert_eq!(p.last().map(|q| q.pressure), Some(0.0));
        assert_eq!(p[25].pressure, 1.0);
    }

    #[test]
    fn a_one_pixel_stroke_both_tapers_cover_keeps_a_point_where_they_meet() {
        // Spacing small enough for dabs inside the pixel, so the stroke isn't committed as one dab.
        let brush = BrushSettings { taper: Taper { start: 10.0, end: 10.0 }, spacing: 0.01, ..Default::default() };
        let (_, p, changed) = for_commit(brush, line(2, 1.0, 1.0), 1.0);
        assert!(changed);
        assert_eq!(p.first().map(|q| q.pressure), Some(0.0));
        assert_eq!(p.last().map(|q| q.pressure), Some(0.0));
        let peak = p.iter().map(|q| q.pressure).fold(0.0, f32::max);
        assert!(peak > 0.5, "the stroke still paints between its pointed ends: {:?}", p.iter().map(|q| q.pressure).collect::<Vec<_>>());
    }

    #[test]
    fn a_stroke_shorter_than_a_spacing_step_still_paints_a_dab() {
        // The walker's first dab is at the start, where the start taper leaves no pressure, and its
        // next one 2 px on: past this 1 px stroke's end.
        let brush = BrushSettings {
            taper: Taper { start: 10.0, end: 10.0 },
            size: 20.0,
            spacing: 0.1,
            pressure_opacity: true,
            pressure_size: false,
            ..Default::default()
        };
        let (brush, points, changed) = for_commit(brush, line(2, 1.0, 1.0), 1.0);
        assert!(changed);
        let dabs = crate::dabs(&crate::Stroke { brush, points });
        let opacity = dabs.iter().map(|d| d.opacity).fold(0.0, f32::max);
        assert!(opacity > 0.5, "the committed tap paints: {opacity} over {} dabs", dabs.len());
    }

    #[test]
    fn a_mouse_stroke_with_a_brush_pose_keeps_its_end_taper() {
        let mut brush = BrushSettings { taper: Taper { start: 0.0, end: 10.0 }, ..Default::default() };
        brush.pose.enabled = true;
        brush.pose.pressure = 0.5;
        let pts: Vec<StrokePoint> = (0..50).map(|i| StrokePoint::without_pressure(f64::from(i), 0.0)).collect();
        let (_, p, changed) = for_commit(brush, pts, 1.0);
        assert!(changed);
        assert!(p.iter().all(|q| q.pressure_present), "resolved, so the replay's pose leaves the taper alone");
        assert_eq!(p.first().map(|q| q.pressure), Some(0.5));
        assert_eq!(p.last().map(|q| q.pressure), Some(0.0));
    }

    #[test]
    fn a_brush_saved_without_a_taper_loads_with_none() {
        let b: BrushSettings = serde_json::from_str("{}").unwrap_or_default();
        assert!(b.taper.is_off());
    }
}
