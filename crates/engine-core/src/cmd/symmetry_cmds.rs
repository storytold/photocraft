//! Per-document painting symmetry: straight presets or a sampled Bézier path.
//! Path samples reflect across their nearest segment, including curved paths.

use photocraft_doc::{LayerContent, LayerId, vector::Path};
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
    /// For a `"layer"` source, the layer it was taken from: the symmetry stays on that layer when
    /// another one becomes active.
    pub layer: Option<LayerId>,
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
                Some(Self::Path(SymmetryAxis { segments, ..axis.clone() }))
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
    // The symmetry menu places a new symmetry as its own history state, as the reference does (#17381).
    if p.get("history").and_then(Value::as_bool) == Some(true) {
        let before = s.active().and_then(|st| st.symmetry.clone());
        symmetry_step(s, NEW_SYMMETRY_PATH, before, Some(symmetry))?;
    } else {
        set_here(s, Some(symmetry))?;
    }
    Ok(result)
}

/// The history state choosing a symmetry type from the symmetry menu adds.
pub const NEW_SYMMETRY_PATH: &str = "New Symmetry Path";
/// The history state committing a moved symmetry box adds.
pub const TRANSFORM_PATH: &str = "Transform Path";

/// The painting symmetry a history state has: the state's id and the symmetry in force there.
/// Kept for the states a step that changed the symmetry started from or made.
pub type StateSymmetry = (u64, Option<PaintingSymmetry>);

/// Records `label` as a history state that changes the symmetry from `before` to `after` and
/// leaves the document as it is.
fn symmetry_step(s: &mut Session, label: &str, before: Option<PaintingSymmetry>, after: Option<PaintingSymmetry>) -> Result<()> {
    let from = s.active().and_then(|st| st.history.row_id(st.history.past_len()));
    s.edit(label, |_, _| Ok(()))?;
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    st.symmetry = after.clone();
    remember_step(st, from, before, after);
    Ok(())
}

/// A step from the state `from` to the current one changed the symmetry from `before` to `after`:
/// each of the two states keeps its symmetry, which any move through the history to it brings back
/// ([`restore_state_symmetry`]). A coalesced step (`from` is the current state) keeps the
/// symmetry the state it merged into started from. The entries of states history no longer holds
/// are dropped.
pub(crate) fn remember_step(st: &mut DocState, from: Option<u64>, before: Option<PaintingSymmetry>, after: Option<PaintingSymmetry>) {
    let held: std::collections::HashSet<u64> = st.history.row_ids().collect();
    st.state_symmetry.retain(|(id, _)| held.contains(id));
    let to = st.history.row_id(st.history.past_len());
    for (id, symmetry) in [(from, before), (to, after)] {
        let Some(id) = id else { continue };
        match st.state_symmetry.iter_mut().find(|(kept, _)| *kept == id) {
            Some(entry) => entry.1 = symmetry,
            None => st.state_symmetry.push((id, symmetry)),
        }
    }
}

/// Sets the symmetry without a history step (a tool setting, not an edit): the current state
/// keeps it, so stepping back to that state doesn't bring an older one back and stepping forward
/// to it again brings this one back. A playing action captures the document's history and
/// symmetry first, as before an edit, so its single state starts from the symmetry before it.
fn set_here(s: &mut Session, symmetry: Option<PaintingSymmetry>) -> Result<()> {
    crate::actions_cmds::before_action_edit(s);
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    remember_step(st, None, None, symmetry.clone());
    st.symmetry = symmetry;
    Ok(())
}

/// Every history state keeps the symmetry in force when it was made, even one no symmetry step
/// made: in non-linear history Undo can land on a state the new one was not made from, so Redo
/// back to the new one must bring its own symmetry back. A step from the state `from`, which kept
/// `before`, just made the current state (or merged into it, or made none): call right after each
/// recorded step.
pub(crate) fn state_made(st: &mut DocState, from: Option<u64>, before: Option<PaintingSymmetry>) {
    let after = st.symmetry.clone();
    remember_step(st, from, before, after);
}

/// A document's history saved to be put back whole (a compound step, on success and on failure;
/// an action's single history state), with the symmetry its states keep: the steps run after the
/// save can evict or discard states, dropping their symmetry, and the states that come back must
/// bring theirs back with them. History is saved and put back whole only through this.
#[derive(Clone, Debug)]
pub(crate) struct SavedHistory {
    pub(crate) history: photocraft_ops::History,
    state_symmetry: Vec<StateSymmetry>,
}

impl SavedHistory {
    pub(crate) fn of(st: &DocState) -> Self {
        Self { history: st.history.clone(), state_symmetry: st.state_symmetry.clone() }
    }

    /// Puts the saved history back, and the symmetry its states keep.
    pub(crate) fn restore(self, st: &mut DocState) {
        st.history = self.history;
        st.state_symmetry = self.state_symmetry;
    }

    /// Puts `history`, rebuilt from the saved one (an action's steps folded into one state), back
    /// with the symmetry the saved states keep.
    pub(crate) fn restore_rebuilt(&self, st: &mut DocState, history: photocraft_ops::History) {
        st.history = history;
        st.state_symmetry = self.state_symmetry.clone();
    }
}

/// After an edit moved the symmetry from `before` to the one in force (an artboard that shifted
/// the document, [`DocState::edit_from`]): the state the edit started from keeps `before` and the
/// state it made keeps the moved one, so Undo puts the symmetry back and Redo moves it again.
pub(crate) fn edit_moved(st: &mut DocState, before: Option<PaintingSymmetry>) {
    if before != st.symmetry {
        let after = st.symmetry.clone();
        remember_step(st, st.edit_from, before, after);
    }
}

/// The history just moved one state (Undo, Redo, a step of a History panel jump, a rollback): a
/// state that keeps a symmetry brings it back. Any other state keeps the symmetry in force, as no
/// step between it and its neighbour changed it.
pub(crate) fn restore_state_symmetry(st: &mut DocState) {
    let Some(current) = st.history.row_id(st.history.past_len()) else { return };
    if let Some((_, symmetry)) = st.state_symmetry.iter().find(|(id, _)| *id == current) {
        st.symmetry = symmetry.clone();
    }
}

/// The affine map a symmetry box gives a straight symmetry: `matrix` as it is, or for a Distort or
/// Perspective box (`rect` and `quad`) the box's map as it acts right at the symmetry's centre, so
/// the centre goes where the box puts it and the axes turn as the box turns them there.
fn preset_map(p: &Value, center: [f64; 2]) -> Result<photocraft_geom::Affine> {
    const CMD: &str = "paint.transformSymmetry";
    let bad = |why: &str| EngineError::Other(format!("{CMD}: {why}"));
    let numbers = |key: &str, n: usize| -> Result<Option<Vec<f64>>> {
        let Some(v) = p.get(key) else { return Ok(None) };
        let flat: Vec<f64> = match v.as_array() {
            Some(items) if items.iter().all(Value::is_array) => {
                items.iter().flat_map(|i| i.as_array().into_iter().flatten()).filter_map(Value::as_f64).collect()
            }
            Some(items) => items.iter().filter_map(Value::as_f64).collect(),
            None => Vec::new(),
        };
        if flat.len() != n || !flat.iter().all(|x| x.is_finite() && x.abs() <= MAX_COORDINATE) {
            return Err(bad(&format!("`{key}` must hold {n} finite numbers with magnitude at most 1000000")));
        }
        Ok(Some(flat))
    };
    if ["warp", "style", "mesh"].iter().any(|key| p.get(*key).is_some()) {
        return Err(bad("a straight symmetry cannot be warped"));
    }
    if let Some(m) = numbers("matrix", 6)? {
        return Ok(photocraft_geom::Affine { m: [m[0], m[1], m[2], m[3], m[4], m[5]] });
    }
    let (Some(r), Some(q)) = (numbers("rect", 4)?, numbers("quad", 8)?) else {
        return Err(bad("pass `matrix`, or `rect` and `quad`"));
    };
    let quad = [[q[0], q[1]], [q[2], q[3]], [q[4], q[5]], [q[6], q[7]]];
    let h = photocraft_algo::transform::Homography::rect_to_quad([r[0], r[1], r[2], r[3]], quad)
        .filter(|h| h.0.iter().all(|v| v.is_finite()) && h.inverse().is_some())
        .ok_or_else(|| bad("degenerate quad"))?;
    let [cx, cy] = center;
    let (ox, oy) = h.apply(cx, cy);
    let (xx, xy) = h.apply(cx + 1.0, cy);
    let (yx, yy) = h.apply(cx, cy + 1.0);
    let m = [xx - ox, xy - oy, yx - ox, yy - oy];
    let m = [m[0], m[1], m[2], m[3], ox - m[0] * cx - m[2] * cy, oy - m[1] * cx - m[3] * cy];
    m.iter().all(|v| v.is_finite()).then_some(photocraft_geom::Affine { m }).ok_or_else(|| bad("degenerate quad"))
}

/// Transform Symmetry's commit: the painting symmetry moved by the box, one Transform Path state. A
/// straight symmetry maps its centre and axes; a path symmetry transforms its source path (the same
/// parameters as `path.transform`) and mirrors across the moved path.
fn transform(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let before = st.symmetry.clone().ok_or_else(|| EngineError::Other("no active painting symmetry".into()))?;
    match &before {
        PaintingSymmetry::Preset(preset) => {
            let map = preset_map(p, preset.center)?;
            let after = before.transform(&map).ok_or_else(|| EngineError::Other("the symmetry would leave the coordinate limits".into()))?;
            let result = after.inspect();
            symmetry_step(s, TRANSFORM_PATH, Some(before), Some(after))?;
            Ok(result)
        }
        PaintingSymmetry::Path(axis) => {
            let source = axis.source.clone();
            let from = s.active().and_then(|st| st.history.row_id(st.history.past_len()));
            let mut q = p.clone();
            let fields = q.as_object_mut().ok_or_else(|| EngineError::Other("paint.transformSymmetry: params must be an object".into()))?;
            for key in ["name", "layer", "vectorMask", "anchors"] {
                fields.remove(key);
            }
            fields.insert("name".into(), json!(source));
            // A layer's path moves on the layer the symmetry was taken from, whichever is active.
            let layer = match source.as_str() {
                "layer" => Some(source_layer(s, axis.layer)?),
                _ => None,
            };
            if let Some(id) = layer {
                let st = s.active().ok_or(EngineError::NoDocument)?;
                let shape = st.doc.layer(id).is_some_and(|l| matches!(l.content, LayerContent::Shape(_)));
                fields.insert("layer".into(), json!(id.0));
                fields.insert("vectorMask".into(), json!(!shape));
            }
            s.execute("path.transform", q)?;
            let sampled = source_path(s, &source, layer).and_then(|path| SymmetryAxis::from_path(source.clone(), &path));
            let axis = match sampled.map(|axis| SymmetryAxis { layer, ..axis }) {
                Ok(axis) => axis,
                Err(e) => {
                    s.rollback();
                    return Err(e);
                }
            };
            let after = PaintingSymmetry::Path(axis);
            let result = after.inspect();
            let st = s.active_mut().ok_or(EngineError::NoDocument)?;
            st.symmetry = Some(after.clone());
            remember_step(st, from, Some(before), Some(after));
            Ok(result)
        }
    }
}

/// The path a symmetry box frames and draws: a straight symmetry's axes across the canvas, or a path
/// symmetry's source path. A straight symmetry moved off the canvas gets axes as long as the
/// canvas' larger side, centred on its centre. `None` with no symmetry.
pub fn box_path(s: &Session) -> Option<Path> {
    let st = s.active()?;
    match st.symmetry.as_ref()? {
        PaintingSymmetry::Preset(p) => {
            let size = [f64::from(st.doc.size.width), f64::from(st.doc.size.height)];
            let mut segments = p.segments(size);
            if segments.is_empty() {
                let half = size[0].max(size[1]).max(1.0) / 2.0;
                let [cx, cy] = p.center;
                segments = p.directions().into_iter().map(|[dx, dy]| [[cx - dx * half, cy - dy * half], [cx + dx * half, cy + dy * half]]).collect();
            }
            let subpaths: Vec<_> = segments.into_iter().map(|[a, b]| photocraft_doc::vector::Subpath::polyline(&[(a[0], a[1]), (b[0], b[1])])).collect();
            (!subpaths.is_empty()).then(|| Path::new(subpaths))
        }
        PaintingSymmetry::Path(axis) => source_path(s, &axis.source, axis.layer).ok(),
    }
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
        Ok(Self { source, layer: None, segments })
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

/// The layer a `"layer"` symmetry was taken from (`bound`), or the active layer for one that
/// names none.
fn source_layer(s: &Session, bound: Option<LayerId>) -> Result<LayerId> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let id = bound.or(st.active_layer).ok_or_else(|| EngineError::Other("no active layer".into()))?;
    st.doc.layer(id).map(|_| id).ok_or(EngineError::NoLayer(id))
}

/// The path a symmetry named `name` is taken from; for `"layer"`, the path of `layer` (the active
/// layer when `None`).
fn source_path(s: &Session, name: &str, layer: Option<LayerId>) -> Result<Path> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if name == "work" {
        return st.doc.work_path.clone().ok_or_else(|| EngineError::Other("no work path".into()));
    }
    if name == "layer" {
        let id = source_layer(s, layer)?;
        let layer = st.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        return match &layer.content {
            LayerContent::Shape(shape) => Ok(shape.path.clone()),
            _ => layer.vector_mask.as_ref().map(|mask| mask.path.clone()).ok_or_else(|| EngineError::Other("the layer has no vector path".into())),
        };
    }
    st.doc.paths.iter().find(|path| path.name == name).map(|path| path.path.clone()).ok_or_else(|| EngineError::Other(format!("no path named `{name}`")))
}

fn enable(s: &mut Session, p: &Value) -> Result<Value> {
    let name = p.get("name").and_then(Value::as_str).unwrap_or("work");
    let layer = if name == "layer" { Some(source_layer(s, None)?) } else { None };
    let axis = SymmetryAxis { layer, ..SymmetryAxis::from_path(name.to_owned(), &source_path(s, name, layer)?)? };
    let count = axis.segments.len();
    set_here(s, Some(PaintingSymmetry::Path(axis)))?;
    Ok(json!({"enabled": true, "source": name, "segments": count}))
}

fn disable(s: &mut Session) -> Result<Value> {
    set_here(s, None)?;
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
/// step puts the one it was back.
pub(crate) fn path_deleted(s: &mut Session, before: Option<(u64, PaintingSymmetry)>) {
    let Some(st) = s.active_mut() else { return };
    let Some((from, symmetry)) = before else { return };
    st.symmetry = None;
    remember_step(st, Some(from), Some(symmetry), None);
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "paint.setSymmetry",
            label: "Set Painting Symmetry",
            menu: &[],
            shortcut: None,
            params: r#"{"mode":"vertical|horizontal|dual|diagonal","center":[x,y]?,"rotation":degrees?,"history":bool?} (history: true records a New Symmetry Path state, as the symmetry menu does. With no rotation, Diagonal uses an axis through the chosen center, parallel to the canvas diagonal. For Diagonal, an explicit rotation is an offset from the fixed 45° axis, so 0 gives 45°.)"#,
            enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
            run: set_preset,
            journal: true,
        },
        CommandSpec {
            id: "paint.transformSymmetry",
            label: "Transform Symmetry",
            menu: &[],
            shortcut: None,
            params: r##"{"matrix":[a,b,c,d,e,f]?,"rect":[x0,y0,x1,y1]?,"quad":[[x,y]×4]?,"style"|"mesh"|"warp":…?,"translateX":px?,"translateY":px?,"scaleX":factor?,"scaleY":factor?,"angle":degrees?} — moves the painting symmetry, one Transform Path state. A straight symmetry takes `matrix`, or `rect` and `quad` (Distort/Perspective); a path symmetry takes these as path.transform does, Warp included"##,
            enabled: |s| s.active().filter(|st| st.symmetry.is_some()).map(|_| ()).ok_or_else(|| "no active painting symmetry".into()),
            run: transform,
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

#[cfg(test)]
mod history_tests;
