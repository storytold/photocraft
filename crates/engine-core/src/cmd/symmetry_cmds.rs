//! Per-document painting symmetry: straight presets or a sampled Bézier path.
//! Path samples reflect across their nearest segment, including curved paths.

use photocraft_doc::{LayerContent, vector::Path};
use photocraft_ops::History;
use photocraft_paint::{
    StrokePoint,
    symmetry::{MAX_COORDINATE, PresetSymmetry, SymmetryMode},
};
use serde_json::{Value, json};

use crate::{DocState, EngineError, Result, Session, commands::CommandSpec};

// Keep nearest-segment searches bounded for long interactive brush strokes.
const MAX_SEGMENTS: usize = 1024;
const SAMPLES_PER_CURVE: usize = 12;

#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct SymmetryAxis {
    pub source: String,
    pub segments: Vec<[[f64; 2]; 2]>,
}

/// Per-document painting tool state, never stored in the document's paths or pixels.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub enum PaintingSymmetry {
    Path(SymmetryAxis),
    Preset(PresetSymmetry),
}

impl PaintingSymmetry {
    pub fn preset(&self) -> Option<PresetSymmetry> {
        match self {
            Self::Preset(p) => Some(*p),
            Self::Path(_) => None,
        }
    }
    pub fn path_source(&self) -> Option<&str> {
        match self {
            Self::Path(p) => Some(&p.source),
            Self::Preset(_) => None,
        }
    }
    pub fn mirror_count(&self) -> usize {
        match self {
            Self::Path(_) => 1,
            Self::Preset(p) => p.mirror_count(),
        }
    }
    pub fn reflected_passes(&self, points: &[StrokePoint]) -> Vec<Vec<StrokePoint>> {
        match self {
            Self::Path(axis) => vec![axis.reflect_points(points)],
            Self::Preset(p) => p.reflected_passes(points),
        }
    }
    pub fn inspect(&self) -> Value {
        match self {
            Self::Path(axis) => json!({"mode":"path", "source":axis.source, "segments":axis.segments.len()}),
            Self::Preset(p) => json!({"mode":p.mode.id(), "center":p.center, "rotation":p.rotation}),
        }
    }
    /// The symmetry after a canvas edit (crop, Canvas Size, Image Size, rotation) moved the pixels
    /// through `a`, so the axis stays on the same image content. `None` when it lands beyond the
    /// coordinate limits.
    pub fn transform(&self, a: &photocraft_geom::Affine) -> Option<Self> {
        let map = |[x, y]: [f64; 2]| {
            let q = a.apply(photocraft_geom::Point::new(x, y));
            [q.x, q.y].into_iter().all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE).then_some([q.x, q.y])
        };
        match self {
            Self::Path(axis) => {
                let segments = axis.segments.iter().map(|&[p, q]| Some([map(p)?, map(q)?])).collect::<Option<_>>()?;
                Some(Self::Path(SymmetryAxis { source: axis.source.clone(), segments }))
            }
            Self::Preset(p) => {
                // The first axis' direction through the map's linear part gives the new angle; a
                // flip mirrors it.
                let directions = p.directions();
                let [dx, dy] = *directions.first()?;
                let [m0, m1, m2, m3, _, _] = a.m;
                let mapped = |[dx, dy]: [f64; 2]| (m1 * dx + m3 * dy).atan2(m0 * dx + m2 * dy);
                let mut axis = mapped([dx, dy]);
                // A non-uniform Image Size leaves a turned dual preset's two axes non-perpendicular,
                // which it can't represent: the new axes split the difference, each turned off its
                // mapped axis by the same angle. Maps that keep right angles give no difference.
                if let Some(&second) = directions.get(1) {
                    let off = (mapped(second) - axis - std::f64::consts::FRAC_PI_2).rem_euclid(std::f64::consts::PI);
                    let off = if off > std::f64::consts::FRAC_PI_2 { off - std::f64::consts::PI } else { off };
                    axis += off / 2.0;
                }
                let turn = axis - dy.atan2(dx);
                let rotation = (p.rotation + turn.to_degrees()).rem_euclid(360.0);
                if !rotation.is_finite() {
                    return None;
                }
                Some(Self::Preset(PresetSymmetry { center: map(p.center)?, rotation, ..*p }))
            }
        }
    }
}

fn set_preset(s: &mut Session, p: &Value) -> Result<Value> {
    let fail = || EngineError::Other("symmetry requires a valid mode, a finite [x,y] centre and a finite rotation".into());
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let mode = p.get("mode").and_then(Value::as_str).and_then(SymmetryMode::from_id).ok_or_else(fail)?;
    let center = match p.get("center") {
        None => [f64::from(st.doc.size.width) / 2.0, f64::from(st.doc.size.height) / 2.0],
        Some(v) => {
            let values = v.as_array().filter(|v| v.len() == 2).ok_or_else(fail)?;
            [values.first().and_then(Value::as_f64).ok_or_else(fail)?, values.get(1).and_then(Value::as_f64).ok_or_else(fail)?]
        }
    };
    let rotation_given = p.get("rotation").is_some();
    let rotation = match p.get("rotation") {
        None => 0.0,
        Some(v) => v.as_f64().ok_or_else(fail)?,
    };
    // Only an unturned preset starts on the canvas diagonal: that is the start the issue measured.
    // A caller that names a turn — Transform Symmetry sends its preview back through here — keeps
    // the turn it was given, so the canvas angle is never added a second time.
    let preset = match rotation_given {
        true => PresetSymmetry::new(mode, center, rotation).ok_or_else(fail)?,
        false => PresetSymmetry::for_canvas(mode, center, 0.0, [st.doc.size.width, st.doc.size.height]).ok_or_else(fail)?,
    };
    let symmetry = PaintingSymmetry::Preset(preset);
    let result = symmetry.inspect();
    s.active_mut().ok_or(EngineError::NoDocument)?.symmetry = Some(symmetry);
    Ok(result)
}

impl SymmetryAxis {
    pub fn from_path(source: String, path: &Path) -> Result<Self> {
        let mut segments = Vec::new();
        for subpath in &path.subpaths {
            for [a, b, c, d] in subpath.segments() {
                let samples = if a == b && c == d { 1 } else { SAMPLES_PER_CURVE };
                let mut previous = [a.x, a.y];
                for step in 1..=samples {
                    if segments.len() >= MAX_SEGMENTS {
                        return Err(EngineError::Other("symmetry path is too complex".into()));
                    }
                    let t = step as f64 / samples as f64;
                    let u = 1.0 - t;
                    let next = [
                        u * u * u * a.x + 3.0 * u * u * t * b.x + 3.0 * u * t * t * c.x + t * t * t * d.x,
                        u * u * u * a.y + 3.0 * u * u * t * b.y + 3.0 * u * t * t * c.y + t * t * t * d.y,
                    ];
                    if !previous.iter().chain(next.iter()).all(|v| v.is_finite() && v.abs() <= 1_000_000.0) {
                        return Err(EngineError::Other("symmetry path coordinates must be finite and within canvas limits".into()));
                    }
                    if previous != next {
                        segments.push([previous, next]);
                    }
                    previous = next;
                }
            }
        }
        if segments.is_empty() {
            return Err(EngineError::Other("symmetry path needs at least one nonzero segment".into()));
        }
        Ok(Self { source, segments })
    }

    pub fn reflect(&self, point: StrokePoint) -> StrokePoint {
        let mut best = None::<(f64, [f64; 2], [f64; 2])>;
        for &[a, b] in &self.segments {
            let vx = b[0] - a[0];
            let vy = b[1] - a[1];
            let len2 = vx * vx + vy * vy;
            if len2 <= f64::EPSILON {
                continue;
            }
            let t = (((point.x - a[0]) * vx + (point.y - a[1]) * vy) / len2).clamp(0.0, 1.0);
            let q = [a[0] + vx * t, a[1] + vy * t];
            let dist2 = (point.x - q[0]).powi(2) + (point.y - q[1]).powi(2);
            if best.is_none_or(|(distance, _, _)| dist2 < distance) {
                best = Some((dist2, q, [vx, vy]));
            }
        }
        let Some((_, q, tangent)) = best else { return point };
        let len2 = tangent[0] * tangent[0] + tangent[1] * tangent[1];
        let dx = point.x - q[0];
        let dy = point.y - q[1];
        let along = (dx * tangent[0] + dy * tangent[1]) / len2;
        let mut mirrored = point;
        mirrored.x = q[0] + 2.0 * along * tangent[0] - dx;
        mirrored.y = q[1] + 2.0 * along * tangent[1] - dy;
        mirrored
    }

    pub fn reflect_points(&self, points: &[StrokePoint]) -> Vec<StrokePoint> {
        points.iter().copied().map(|p| self.reflect(p)).collect()
    }

    /// A stroke lying exactly on the symmetry path needs only one render pass. Rendering its
    /// reflected copy would compound semi-transparent paint along the axis.
    pub fn has_distinct_mirror(points: &[StrokePoint], reflected: &[StrokePoint]) -> bool {
        points.iter().zip(reflected).any(|(a, b)| (a.x - b.x).abs() > 1.0e-6 || (a.y - b.y).abs() > 1.0e-6)
    }
}

fn active_path(s: &Session, name: &str) -> Result<Path> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if name == "work" {
        return st.doc.work_path.clone().ok_or_else(|| EngineError::Other("no work path".into()));
    }
    if name == "layer" {
        let id = st.active_layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
        let layer = st.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        return match &layer.content {
            LayerContent::Shape(shape) => Ok(shape.path.clone()),
            _ => layer.vector_mask.as_ref().map(|mask| mask.path.clone()).ok_or_else(|| EngineError::Other("active layer has no vector path".into())),
        };
    }
    st.doc.paths.iter().find(|path| path.name == name).map(|path| path.path.clone()).ok_or_else(|| EngineError::Other(format!("no path named `{name}`")))
}

fn enable(s: &mut Session, p: &Value) -> Result<Value> {
    let name = p.get("name").and_then(Value::as_str).unwrap_or("work");
    let axis = SymmetryAxis::from_path(name.to_owned(), &active_path(s, name)?)?;
    let count = axis.segments.len();
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    st.symmetry = Some(PaintingSymmetry::Path(axis));
    Ok(json!({"enabled": true, "source": name, "segments": count}))
}

fn disable(s: &mut Session) -> Result<Value> {
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    st.symmetry = None;
    Ok(json!({"enabled": false}))
}

/// Before Delete Path: the history state it starts from and the symmetry in force, when the path
/// being deleted is the one path symmetry mirrors across. Deleting it leaves symmetry off (#17384).
pub(crate) fn symmetry_before_path_delete(s: &Session, path: &str) -> Option<(u64, PaintingSymmetry)> {
    let st = s.active()?;
    let symmetry = st.symmetry.clone()?;
    if symmetry.path_source() != Some(path) {
        return None;
    }
    Some((st.history.row_id(st.history.past_len())?, symmetry))
}

/// After Delete Path removed the path `before` was taken from: symmetry is off, and undoing that
/// step puts the one it was back. The entries of steps history no longer holds are dropped.
pub(crate) fn path_deleted(s: &mut Session, before: Option<(u64, PaintingSymmetry)>) {
    let playing_action = s.action_history.is_some();
    let Some(st) = s.active_mut() else { return };
    let Some((from, symmetry)) = before else { return };
    st.symmetry = None;
    let Some(to) = st.history.row_id(st.history.past_len()) else { return };
    // A delete coalesced into the step it follows shares that step's row, so its capture named the
    // row its own undo lands on: the state below it is where the entry has to start.
    let from = if from == to {
        match st.history.past_len().checked_sub(1).and_then(|below| st.history.row_id(below)) {
            Some(below) => below,
            None => return,
        }
    } else {
        from
    };
    let history = &st.history;
    // A played action remaps the rows its own steps lose when it consolidates, so only a
    // destination this delete replaces goes meanwhile; anywhere else a missing row is gone.
    st.undo_symmetry
        .retain(|(kept_from, kept_to, _)| *kept_to != to && (playing_action || (history.row_of(*kept_from).is_some() && history.row_of(*kept_to).is_some())));
    st.undo_symmetry.push((from, to, symmetry));
}

/// Undo just left the state `left` for the current one: when that undid Delete Path, bring the
/// symmetry it turned off back.
pub(crate) fn restore_symmetry_after_undo(st: &mut DocState, left: Option<u64>) {
    let Some(left) = left else { return };
    let Some(id) = st.history.row_id(st.history.past_len()) else { return };
    // A path symmetry needs its path: an action that made the path itself may have deleted it
    // again, and the state its undo lands on never had one. An action can hold more than one
    // delete, all consolidated onto this pair, so keep looking past an entry whose path is not
    // there instead of stopping at it (#17580).
    let restored = st
        .undo_symmetry
        .iter()
        .find(|(from, to, symmetry)| *from == id && *to == left && !symmetry.path_source().is_some_and(|name| path_missing(st, name)))
        .map(|(_, _, symmetry)| symmetry.clone());
    if let Some(symmetry) = restored {
        st.symmetry = Some(symmetry);
    }
}

/// The document no longer holds the path symmetry `name` mirrors across: the work path answers to
/// "work", a layer's own path to "layer", and anything else is a saved path's name.
fn path_missing(st: &DocState, name: &str) -> bool {
    match name {
        "work" => st.doc.work_path.is_none(),
        "layer" => false,
        _ => !st.doc.paths.iter().any(|p| p.name == name),
    }
}

/// Action playback records its steps and then replaces them with one "Action:" row, so an entry
/// whose `to` was one of those steps now ends at the group's row, and one whose `from` was starts
/// from the state the group's undo lands on (#17580). `prior` is the history the action started
/// from: its rows come back with the group's, so an entry naming them needs no remap even when
/// the budget evicted them while the action played. `recorded` is false for a document the action
/// left unchanged: there its dropped entries describe steps that were undone inside the action,
/// and remapping them would turn off the symmetry the inner undo brought back.
pub(crate) fn history_consolidated(st: &mut DocState, recorded: bool, boundary: Option<u64>, prior: &History, started: Option<&PaintingSymmetry>) {
    let current = st.history.row_id(st.history.past_len());
    let mut remapped: Vec<(u64, u64)> = Vec::new();
    st.undo_symmetry.retain_mut(|(from, to, _)| {
        let mut moved = false;
        if prior.row_of(*to).is_none() {
            match current {
                Some(id) if recorded => {
                    *to = id;
                    moved = true;
                }
                _ => return false,
            }
        }
        if prior.row_of(*from).is_some() {
            if moved {
                remapped.push((*from, *to));
            }
            return true;
        }
        match boundary {
            Some(id) if recorded => {
                *from = id;
                remapped.push((*from, *to));
                true
            }
            _ => false,
        }
    });
    // A group can hold the delete of a path it made itself and the delete of the path whose
    // symmetry was in force at its start: both are remapped onto the group's one row, and undo
    // lands on a state that holds both paths again. The symmetry to bring back is the one the
    // group started with, so a sibling entry remapped onto the same pair names a path the
    // boundary never mirrored (#17580).
    let Some(started) = started else { return };
    let boundary_pairs: Vec<(u64, u64)> = st
        .undo_symmetry
        .iter()
        .filter(|(from, to, symmetry)| symmetry == started && remapped.contains(&(*from, *to)))
        .map(|(from, to, _)| (*from, *to))
        .collect();
    if !boundary_pairs.is_empty() {
        st.undo_symmetry.retain(|(from, to, symmetry)| !boundary_pairs.contains(&(*from, *to)) || symmetry == started);
    }
}

/// The rows a new recorded step discards: the redo states in front of the current one.
pub(crate) fn discarded_rows(st: &DocState) -> Vec<u64> {
    st.history.row_ids().skip(st.history.past_len() + 1).collect()
}

/// A recorded edit discards the redo states in front of it: an entry naming one describes a step
/// that can no longer be undone to, and it must go before [`history_consolidated`] could remap it
/// onto a later group's row.
pub(crate) fn drop_entries_naming(st: &mut DocState, rows: &[u64]) {
    st.undo_symmetry.retain(|(from, to, _)| !rows.contains(from) && !rows.contains(to));
}

/// The history holds no rows of an entry any more: its step cannot be undone to again. A played
/// action keeps such entries until it consolidates, which remaps the rows of its own steps.
pub(crate) fn keep_live_entries(st: &mut DocState) {
    let history = &st.history;
    st.undo_symmetry.retain(|(from, to, _)| history.row_of(*from).is_some() && history.row_of(*to).is_some());
}

/// Redo of Delete Path deletes the path again, so the symmetry it turned off goes off again too.
/// A grouped action may have deleted the path and undone that delete, leaving it in place: only a
/// path that is really gone from the redone document turns symmetry off.
pub(crate) fn clear_symmetry_after_redo(st: &mut DocState) {
    let Some(current) = st.history.row_id(st.history.past_len()) else { return };
    if !st.undo_symmetry.iter().any(|(_, to, _)| *to == current) {
        return;
    }
    // Judge the symmetry that is in force, not the path each entry names: a group can also hold
    // the delete of a temporary path it made itself, whose absence says nothing about this one.
    if st.symmetry.as_ref().and_then(PaintingSymmetry::path_source).is_some_and(|name| path_missing(st, name)) {
        st.symmetry = None;
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "paint.setSymmetry",
            label: "Set Painting Symmetry",
            menu: &[],
            shortcut: None,
            params: r#"{"mode":"vertical|horizontal|dual|diagonal","center":[x,y]?,"rotation":degrees?} (With no rotation, Diagonal uses an axis through the chosen center, parallel to the canvas diagonal. For Diagonal, an explicit rotation is an offset from the fixed 45° axis, so 0 gives 45°.)"#,
            enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
            run: set_preset,
            journal: true,
        },
        CommandSpec {
            id: "paint.symmetryFromPath",
            label: "Make Symmetry Path",
            menu: &[],
            shortcut: None,
            params: r##"{"name":"work"|"layer"|savedPathName="work"} — mirror Brush, Pencil and Eraser strokes across the path"##,
            enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
            run: enable,
            journal: true,
        },
        CommandSpec {
            id: "paint.symmetryDisable",
            label: "Disable Painting Symmetry",
            menu: &[],
            shortcut: None,
            params: "{}",
            enabled: |s| s.active().filter(|st| st.symmetry.is_some()).map(|_| ()).ok_or_else(|| "no active painting symmetry".into()),
            run: |s, _| disable(s),
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_doc::vector::Subpath;
    use photocraft_paint::symmetry::diagonal_start_angle;

    #[test]
    fn curved_axis_reflects_near_local_segment() {
        let mut subpath = Subpath::polyline(&[(10.0, 0.0), (10.0, 20.0)]);
        subpath.knots[0].out_ctrl = photocraft_geom::Point::new(20.0, 0.0);
        subpath.knots[1].in_ctrl = photocraft_geom::Point::new(20.0, 20.0);
        let axis = SymmetryAxis::from_path("work".into(), &Path::new(vec![subpath])).unwrap();
        assert!(axis.segments.len() > 1);
        let reflected = axis.reflect(StrokePoint::new(20.0, 10.0, 1.0));
        assert!(reflected.x > 10.0 && reflected.x < 18.0, "curve at mid-height is near x=17.5: {reflected:?}");
    }

    #[test]
    fn invalid_and_empty_path_fail_gracefully() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        assert!(s.execute("paint.symmetryFromPath", json!({"name": "missing"})).is_err());
        assert!(s.execute("paint.symmetryFromPath", json!({"name": "work"})).is_err());
        assert!(s.execute("paint.symmetryDisable", json!({})).is_err());
        let long = Subpath::polyline(&(0..=MAX_SEGMENTS + 1).map(|x| (x as f64, 0.0)).collect::<Vec<_>>());
        assert!(SymmetryAxis::from_path("long".into(), &Path::new(vec![long])).is_err(), "path complexity remains bounded");
    }

    #[test]
    fn canvas_edits_move_the_symmetry_with_the_pixels() {
        let preset = |s: &Session| s.active().unwrap().symmetry.as_ref().unwrap().preset().unwrap();
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
        s.execute("paint.setSymmetry", json!({"mode": "vertical"})).unwrap();
        s.execute("image.crop", json!({"x": 40, "y": 0, "width": 60, "height": 100})).unwrap();
        assert_eq!(preset(&s).center, [10.0, 50.0], "the axis stays on the pixels it was on");
        s.execute("image.imageSize", json!({"width": 120, "height": 200})).unwrap();
        assert_eq!(preset(&s).center, [20.0, 100.0]);
        s.execute("paint.setSymmetry", json!({"mode": "diagonal", "center": [30, 40]})).unwrap();
        s.execute("image.imageRotation.flipCanvasHorizontal", json!({})).unwrap();
        let p = preset(&s);
        assert_eq!(p.center, [90.0, 40.0], "edge coordinates mirror about the canvas width, not the last pixel");
        // The 120×200 canvas' own diagonal (59.04°) mirrors to 120.96° on a horizontal flip; the
        // stored turn is that angle over the 45° line `directions` still starts from.
        let mirrored = (diagonal_start_angle([120, 200]).unwrap() - 45.0).rem_euclid(360.0) + (180.0 - 2.0 * diagonal_start_angle([120, 200]).unwrap());
        assert!((p.rotation - mirrored).abs() < 1e-9, "the canvas-diagonal axis mirrors to its flipped angle: {} vs {mirrored}", p.rotation);
        // A turned dual preset under a non-uniform Image Size: its axes (135° and 45°) map to
        // 153.4° and 26.6°, no longer perpendicular; the preset splits the difference.
        s.execute("paint.setSymmetry", json!({"mode": "dual", "center": [30, 40], "rotation": 45})).unwrap();
        s.execute("image.imageSize", json!({"width": 240, "height": 200})).unwrap();
        let p = preset(&s);
        assert_eq!(p.center, [60.0, 40.0]);
        assert!((p.rotation - 45.0).abs() < 1e-9, "both axes 18.4° off, not one 0° and one 36.9°: {}", p.rotation);
        s.execute("image.imageRotation.flipCanvasHorizontal", json!({})).unwrap();
        assert!((preset(&s).rotation - 315.0).abs() < 1e-9, "a flip keeps right angles (axes at 45° and 135° again): {}", preset(&s).rotation);

        // A path axis keeps lying on its (moved) source path.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
        s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": false, "knots": [[40, 0], [60, 100]]}]}})).unwrap();
        s.execute("paint.symmetryFromPath", json!({"name": "work"})).unwrap();
        s.execute("image.crop", json!({"x": 30, "y": 10, "width": 50, "height": 80})).unwrap();
        let st = s.active().unwrap();
        let moved = SymmetryAxis::from_path("work".into(), st.doc.work_path.as_ref().unwrap()).unwrap();
        assert_eq!(st.symmetry, Some(PaintingSymmetry::Path(moved)));
    }
}

#[cfg(test)]
mod preset_tests;
