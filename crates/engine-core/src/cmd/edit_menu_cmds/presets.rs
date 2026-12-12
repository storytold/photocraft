use super::{CustomShape, Deserialize, Document, EngineError, LayerContent, LayerId, Path, Result, Serialize, Session, Value, bad, json, str_or};
use crate::preset_store::PresetStoreExt;
use photocraft_doc::vector::PathOp;

// ------------------------------------------------------------------ Define Brush / Custom Shape

/// Whether `name` is one File > New gives: "Untitled" or "Untitled-<n>".
fn untitled(name: &str) -> bool {
    name == "Untitled" || name.strip_prefix("Untitled-").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The next "Sampled Brush N" number. It counts the defaults stored this session; presets that merely share the name
/// don't raise it (#18228). A number a preset already uses is skipped, since storing under that name would replace that
/// preset; the store matches names ignoring ASCII case, so this does too.
fn next_sampled(s: &Session) -> u32 {
    let mut number = s.tools.sampled_brushes.saturating_add(1);
    while s.tools.presets.iter().any(|b| b.name.eq_ignore_ascii_case(&format!("Sampled Brush {number}"))) {
        number = number.saturating_add(1);
    }
    number
}

/// The name Define Brush Preset gives a brush without one, which its dialog starts from: the active document's name as
/// it is stored (#14278), or "Sampled Brush N" for a document still named "Untitled" or "Untitled-<n>" (#18228). A
/// document name a preset already has becomes "<name> 2", "<name> 3"…, the first free one, since storing under a taken
/// name would replace that preset; the store matches names ignoring ASCII case, so this does too.
pub fn brush_default_name(s: &Session) -> String {
    default_name(s).0
}

/// `brush_default_name` and whether it is the "Sampled Brush N" default of an "Untitled" document, not a document's name.
fn default_name(s: &Session) -> (String, bool) {
    // The command trims the name it stores, so the document's name is trimmed here, before the taken check.
    let Some(name) = s.active().map(|st| st.doc.name.trim()).filter(|name| !name.is_empty() && !untitled(name)) else {
        return (format!("Sampled Brush {}", next_sampled(s)), true);
    };
    let taken = |candidate: &str| s.tools.presets.iter().any(|b| b.name.eq_ignore_ascii_case(candidate));
    if !taken(name) {
        return (name.to_string(), false);
    }
    ((2_u32..).map(|n| format!("{name} {n}")).find(|candidate| !taken(candidate)).unwrap_or_else(|| name.to_string()), false)
}

pub(super) fn define_brush_preset(s: &mut Session, p: &Value) -> Result<Value> {
    let typed = p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty());
    let number = next_sampled(s);
    let sampled = format!("Sampled Brush {number}");
    let (default, is_sampled) = default_name(s);
    let name = typed.map_or_else(|| default.clone(), str::to_string);
    let defined = s.execute("brush.defineFromSelection", json!({"name": name}))?;
    // A default "Sampled Brush N" stored raises the count, also when the dialog sends it back unchanged; a name typed
    // over it, or a document named like it, does not.
    if is_sampled && name.eq_ignore_ascii_case(&sampled) {
        s.tools.sampled_brushes = number;
    }
    Ok(defined)
}

/// The path Define Custom Shape uses: `"work"`, a saved path name, else the work path, the
/// active shape layer or the active layer's vector mask. Never the last saved path (#14285).
pub(crate) fn current_path(doc: &Document, active: Option<LayerId>, spec: Option<&str>) -> Option<Path> {
    let ok = |p: &Path| !p.subpaths.is_empty();
    match spec {
        Some("work") => return doc.work_path.clone().filter(ok),
        Some(name) => return doc.paths.iter().find(|n| n.name == name).map(|n| n.path.clone()).filter(ok),
        None => {}
    }
    if let Some(p) = doc.work_path.clone().filter(ok) {
        return Some(p);
    }
    // Never "the last saved path": with nothing targeted the reference application greys the item (#14285).
    layer_path(doc, active).cloned()
}

/// The active layer's shape path, else its vector mask's path, when not empty.
fn layer_path(doc: &Document, active: Option<LayerId>) -> Option<&Path> {
    let ok = |p: &&Path| !p.subpaths.is_empty();
    let l = active.and_then(|id| doc.layer(id))?;
    let shape = match &l.content {
        LayerContent::Shape(sh) => Some(&sh.path).filter(ok),
        _ => None,
    };
    shape.or_else(|| l.vector_mask.as_ref().map(|v| &v.path).filter(ok))
}

/// Whether `p`'s area is the union of its shape components: no subpath after the first
/// subtracts, intersects or excludes (the first one always acts as "combine").
fn only_adds(p: &Path) -> bool {
    p.subpaths.iter().skip(1).all(|s| matches!(s.op, PathOp::Combine | PathOp::Join))
}

/// `targeted` stored together with the active layer's path, at their document positions, so the
/// stored shape fills the area of each. Subpath operations fold in order, so a part that
/// subtracts, intersects or excludes goes first and the part that only adds follows it as a shape
/// of its own; every subpath is closed. `None` when no order keeps both areas: both parts cut, one
/// is inverted, or their fill rules differ.
fn with_layer_path(layer: &Path, targeted: Path) -> Option<Path> {
    if layer.inverted || targeted.inverted || layer.fill_rule != targeted.fill_rule {
        return None;
    }
    let (mut out, rest) = if only_adds(&targeted) {
        (layer.clone(), targeted)
    } else if only_adds(layer) {
        (targeted, layer.clone())
    } else {
        return None;
    };
    let first = out.subpaths.len();
    out.subpaths.extend(rest.subpaths);
    if let Some(s) = out.subpaths.get_mut(first) {
        s.op = PathOp::Combine;
    }
    for s in &mut out.subpaths {
        s.closed = true;
    }
    Some(out)
}

pub(super) fn can_define_shape(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    current_path(&d.doc, d.active_layer, None).map(|_| ()).ok_or_else(|| "select a path or shape layer first".into())
}

/// Resolve exactly the path Define Custom Shape will store, including an explicitly
/// targeted path combined with the active layer's shape or vector mask.
pub fn custom_shape_path(doc: &Document, active: Option<LayerId>, spec: Option<&str>) -> Result<Path> {
    let path = current_path(doc, active, spec).ok_or_else(|| bad("edit.defineCustomShape", "no such path"))?;
    // A targeted path is stored together with the active shape layer's path or vector mask.
    Ok(match spec.and(layer_path(doc, active)) {
        Some(layer) => with_layer_path(layer, path).ok_or_else(|| {
            bad(
                "edit.defineCustomShape",
                "the targeted path and the active layer's path can't be stored as one shape: both subtract, intersect or exclude, one is inverted, or their fill rules differ",
            )
        })?,
        None => path,
    })
}

/// What Define Custom Shape refuses to store, as in Photoshop (#14295).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeRefusal {
    /// A path with no area (a single anchor, a straight line): an alert says so ([`EMPTY_PATH`]).
    Empty,
    /// A path whose every subpath subtracts: nothing happens, with no alert.
    SubtractOnly,
}

/// The alert of a Define Custom Shape refused for a path with no area.
pub const EMPTY_PATH: &str = "Could not define the custom shape because the current path is empty.";

/// Why `path` can't be a custom shape, if it can't.
fn refusal(path: &Path) -> Option<ShapeRefusal> {
    if !path.subpaths.is_empty() && path.subpaths.iter().all(|sp| sp.op == PathOp::Subtract) {
        return Some(ShapeRefusal::SubtractOnly);
    }
    // Not measured, so they keep today's behaviour and are stored: a path made only of closed two-anchor subpaths (a
    // mixed path is judged as any other), and a path whose every subpath intersects (CodeRabbit on #16238).
    if !path.subpaths.is_empty()
        && (path.subpaths.iter().all(|sp| sp.closed && sp.knots.len() == 2) || path.subpaths.iter().all(|sp| sp.op == PathOp::Intersect))
    {
        return None;
    }
    // Every flattened point on one line (or one point): nothing is enclosed. Not the signed area, which cancels for a
    // self-crossing outline like a bow tie that does cover pixels (CodeRabbit on #16238).
    let lines = photocraft_vector::flatten_path(path, 0.05);
    let mut pts: Vec<(f64, f64)> = lines.iter().flat_map(|l| l.pts.iter().copied()).collect();
    // A curve flattened to one piece keeps only its end points, so the handles that shape each segment count too: a path
    // whose anchors are on a line but whose handles bulge encloses area (CodeRabbit on #16238).
    for sp in &path.subpaths {
        let n = sp.knots.len();
        let segments = if sp.closed { n } else { n.saturating_sub(1) };
        for i in 0..segments {
            let (from, to) = (&sp.knots[i], &sp.knots[(i + 1) % n]);
            pts.extend([(from.out_ctrl.x, from.out_ctrl.y), (to.in_ctrl.x, to.in_ctrl.y)]);
        }
    }
    let Some(&p0) = pts.first() else { return Some(ShapeRefusal::Empty) };
    if pts.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
        return Some(ShapeRefusal::Empty);
    }
    let far = pts.iter().copied().max_by(|a, b| ((a.0 - p0.0).hypot(a.1 - p0.1)).total_cmp(&((b.0 - p0.0).hypot(b.1 - p0.1)))).unwrap_or(p0);
    let len = (far.0 - p0.0).hypot(far.1 - p0.1);
    let off_line =
        if len <= 1e-9 { 0.0 } else { pts.iter().map(|p| ((p.0 - p0.0) * (far.1 - p0.1) - (p.1 - p0.1) * (far.0 - p0.0)).abs() / len).fold(0.0, f64::max) };
    // Collinear to floating-point noise only: a few dozen units in the last place of the largest coordinate, which
    // grows with the coordinates, not with the length of the line: a thin rectangle has area and is stored, however narrow and however long.
    let magnitude = pts.iter().fold(0.0_f64, |m, p| m.max(p.0.abs()).max(p.1.abs()));
    (off_line <= 64.0 * f64::EPSILON * (1.0 + magnitude)).then_some(ShapeRefusal::Empty)
}

/// What Define Custom Shape would refuse for the path it would store on the active document (the menu checks this
/// before opening its dialog), `spec` being the targeted path. `None` when it would store a shape, or has no path.
pub fn define_custom_shape_refusal(s: &Session, spec: Option<&str>) -> Option<ShapeRefusal> {
    let d = s.active()?;
    refusal(&custom_shape_path(&d.doc, d.active_layer, spec).ok()?)
}

pub(super) fn define_custom_shape(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let spec = p.get("path").and_then(Value::as_str);
    let path = custom_shape_path(&st.doc, st.active_layer, spec)?;
    if let Some(r) = refusal(&path) {
        return Err(match r {
            ShapeRefusal::Empty => EngineError::Other(EMPTY_PATH.into()),
            ShapeRefusal::SubtractOnly => bad("edit.defineCustomShape", "the path only subtracts: there is no shape to define"),
        });
    }
    let name = p
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Shape {}", s.edit_state.custom_shapes.len() + 1));
    let shapes = &mut s.edit_state.custom_shapes;
    match shapes.iter_mut().find(|c| c.name == name) {
        Some(c) => c.path = path,
        None => shapes.push(CustomShape { name: name.clone(), path }),
    }
    Ok(json!({"name": name, "count": shapes.len()}))
}

// ------------------------------------------------------------------ presets

/// Libraries the Preset Manager edits (patterns export as `.pat` with `pattern.export`).
const PRESET_KINDS: [&str; 3] = ["brushes", "customShapes", "patterns"];

fn preset_names(s: &Session, kind: &str) -> Option<Vec<String>> {
    Some(match kind {
        "brushes" => s.tools.presets.iter().map(|b| b.name.clone()).collect(),
        "customShapes" => s.edit_state.custom_shapes.iter().map(|c| c.name.clone()).collect(),
        "patterns" => s.patterns.items.iter().map(|p| p.name.clone()).collect(),
        _ => return None,
    })
}

fn preset_index(s: &Session, kind: &str, p: &Value) -> Result<usize> {
    let names = preset_names(s, kind).ok_or_else(|| bad("edit.presets.presetManager", format!("unknown preset kind `{kind}` ({})", PRESET_KINDS.join("|"))))?;
    if let Some(i) = p.get("index").and_then(Value::as_u64) {
        return if (i as usize) < names.len() { Ok(i as usize) } else { Err(bad("edit.presets.presetManager", format!("no preset {i}"))) };
    }
    let name = p.get("name").and_then(Value::as_str).ok_or_else(|| bad("edit.presets.presetManager", "give `index` or `name`"))?;
    names.iter().position(|n| n == name).ok_or_else(|| bad("edit.presets.presetManager", format!("no preset named `{name}`")))
}

pub(super) fn preset_manager(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.presets.presetManager";
    let action = str_or(p, "action", "list");
    if action == "list" {
        let kinds: Vec<&str> = match p.get("kind").and_then(Value::as_str) {
            Some(k) => vec![k],
            None => PRESET_KINDS.to_vec(),
        };
        let mut out = serde_json::Map::new();
        for k in kinds {
            out.insert(k.to_string(), json!(preset_names(s, k).ok_or_else(|| bad(cmd, format!("unknown preset kind `{k}`")))?));
        }
        return Ok(Value::Object(out));
    }
    let kind = p.get("kind").and_then(Value::as_str).ok_or_else(|| bad(cmd, "missing `kind`"))?.to_string();
    let i = preset_index(s, &kind, p)?;
    match action {
        "rename" => {
            let new =
                p.get("newName").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "missing `newName`"))?.to_string();
            match kind.as_str() {
                // Same rules as Brush Settings: no duplicate names (case-insensitive), the current
                // preset follows, a renamed built-in is the user's preset now (and persists as one).
                "brushes" => crate::brush_preset_cmds::preserve_selection(s, |s| crate::brush_preset_cmds::rename_at(s, i, &new, cmd))?,
                "patterns" => s.patterns.items[i].name = new,
                _ => s.edit_state.custom_shapes[i].name = new,
            }
        }
        "delete" => match kind.as_str() {
            "brushes" => crate::brush_preset_cmds::preserve_selection(s, |s| {
                std::sync::Arc::make_mut(&mut *s.tools.presets).remove(i);
                crate::preset_store::forget_deleted_preset(s);
            }),
            "patterns" => drop(s.patterns.items.remove(i)),
            _ => drop(s.edit_state.custom_shapes.remove(i)),
        },
        "move" => {
            let to = p.get("to").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "missing `to`"))? as usize;
            match kind.as_str() {
                "brushes" => crate::brush_preset_cmds::preserve_selection(s, |s| crate::move_item(std::sync::Arc::make_mut(&mut *s.tools.presets), i, to)),
                "patterns" => crate::move_item(&mut s.patterns.items, i, to),
                _ => crate::move_item(&mut s.edit_state.custom_shapes, i, to),
            };
        }
        other => return Err(bad(cmd, format!("unknown action `{other}` (list|rename|delete|move)"))),
    }
    if kind == "brushes" {
        s.brush_presets_changed();
    }
    Ok(json!({kind.clone(): preset_names(s, &kind)}))
}

/// Exported preset file (`.pcpresets`, JSON).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PresetFile {
    pub format: String,
    pub version: u32,
    pub brushes: Vec<photocraft_paint::BrushPreset>,
    pub custom_shapes: Vec<CustomShape>,
    pub tool_presets: Vec<crate::presets::tools::ToolPreset>,
}

pub const PRESET_FORMAT: &str = "photocraft-presets";

#[cfg(test)]
#[path = "define_custom_shape_combine_tests.rs"]
mod define_custom_shape_combine_tests;
