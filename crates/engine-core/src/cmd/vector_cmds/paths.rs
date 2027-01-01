use crate::cmd::selection_cmds;

use super::params::{color, f64p, layer_id, op_from, parse_path, path_json};
use super::shape::{map_path, map_shape, transform_shape, with_shape};
use super::{
    Affine, BlendMode, ClippingPath, Document, EngineError, FillRule, LayerContent, LayerId, NamedPath, Path, PathOp, Point, Rect, Result, SelectionMode,
    Session, Subpath, Value, bad, json, parse_blend, sel, vector,
};
use crate::history_source;
use crate::pixel_fill::{Blend, Source, blend_into, keep_in_color_table, lab8_source, table_color};
use crate::transform_cmds::TRANSFORM_PATH;
use photocraft_color::ColorMode;
use photocraft_color::convert::CmykSpace;
use photocraft_doc::ColorTable;
use photocraft_raster::Surface;

// ---------------------------------------------------------------------------
// Document paths
// ---------------------------------------------------------------------------

pub fn is_work(name: Option<&str>) -> bool {
    name.is_none_or(|n| n.is_empty() || n.eq_ignore_ascii_case("work") || n == "Work Path")
}

/// Whether the params' `name` is the active layer's path. `"layer"` is, unless `"saved": true` says the name
/// belongs to a saved path that happens to be called "layer" (the Paths panel sends that for such a row, #21546).
pub fn names_layer(p: &Value) -> bool {
    p.get("name").and_then(Value::as_str) == Some("layer") && p.get("saved").and_then(Value::as_bool) != Some(true)
}

/// The path the params' `name` and `saved` target; see [`resolve_path`] and [`names_layer`].
pub(super) fn resolve_path_for(s: &Session, p: &Value) -> Result<Path> {
    let name = p.get("name").and_then(Value::as_str);
    if name == Some("layer") && !names_layer(p) {
        return resolve_saved_path(s, "layer");
    }
    resolve_path(s, name)
}

fn resolve_saved_path(s: &Session, n: &str) -> Result<Path> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    d.doc.paths.iter().find(|p| p.name == n).map(|p| p.path.clone()).ok_or_else(|| EngineError::Other(format!("no path named \"{n}\"")))
}

/// The path a command targets: `"work"`/absent → the work path (falling back to the active
/// layer's shape path or vector mask when there is none), `"layer"` → the active layer's,
/// otherwise a saved path by name.
pub(super) fn resolve_path(s: &Session, name: Option<&str>) -> Result<Path> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let layer_path = || -> Option<Path> {
        let l = d.doc.layer(d.active_layer?)?;
        match &l.content {
            LayerContent::Shape(sh) => Some(sh.path.clone()),
            _ => l.vector_mask.as_ref().map(|v| v.path.clone()),
        }
    };
    if name == Some("layer") {
        return layer_path().ok_or_else(|| EngineError::Other("active layer has no shape path or vector mask".into()));
    }
    if is_work(name) {
        return d.doc.work_path.clone().or_else(layer_path).ok_or_else(|| EngineError::Other("no work path".into()));
    }
    resolve_saved_path(s, name.unwrap_or_default())
}

/// `path` cut down to the subpaths `p["subpaths"]` lists (Path Selection's Fill Subpath…, Stroke Subpath… and Make Selection…, #13289),
/// in the path's order; the whole path without the key. An empty list, an index that is not a whole number or is past
/// the path's last subpath is an error naming `cmd`.
pub(super) fn chosen_subpaths(path: Path, p: &Value, cmd: &str) -> Result<Path> {
    let Some(list) = p.get("subpaths").filter(|v| !v.is_null()) else { return Ok(path) };
    let list = list.as_array().ok_or_else(|| bad(cmd, "`subpaths` must be a list of subpath indices"))?;
    if list.is_empty() {
        return Err(bad(cmd, "`subpaths` lists no subpath"));
    }
    let count = path.subpaths.len();
    let mut keep = vec![false; count];
    for v in list {
        let i = v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, "`subpaths` must be a list of subpath indices"))?;
        let slot = keep.get_mut(i).ok_or_else(|| bad(cmd, format!("subpath {i} is past the path's {count} subpaths")))?;
        *slot = true;
    }
    let subpaths = path.subpaths.into_iter().zip(keep).filter_map(|(sp, k)| k.then_some(sp)).collect();
    // The listed subpaths are filled or stroked as they are: the whole path's inversion would fill their complement.
    Ok(Path { subpaths, inverted: false, ..path })
}

/// Refuses a `subpaths` list [`path_to_selection`] would not take, run by any of its four commands, for a check before
/// a floating selection drops, so the refused command leaves the piece floating.
pub(crate) fn make_selection_subpaths_refusal(s: &Session, id: &str, p: &Value) -> Result<()> {
    let makes_selection = matches!(id, "path.toSelection" | "path.addToSelection" | "path.subtractFromSelection" | "path.intersectWithSelection");
    if makes_selection && p.get("subpaths").is_some_and(|v| !v.is_null()) {
        chosen_subpaths(resolve_path_for(s, p)?, p, "path.toSelection")?;
    }
    Ok(())
}

/// The path an edit targets, except a shape layer's (edit those with [`with_shape`], which
/// re-renders them): `layer`'s vector mask when given, else the work path or a saved path.
pub fn path_mut<'a>(doc: &'a mut Document, name: &str, layer: Option<LayerId>) -> Result<&'a mut Path> {
    if let Some(id) = layer {
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        return l.vector_mask.as_mut().map(|vm| &mut vm.path).ok_or_else(|| EngineError::Other("active layer has no shape path or vector mask".into()));
    }
    if is_work(Some(name)) {
        return doc.work_path.as_mut().ok_or_else(|| EngineError::Other("no work path".into()));
    }
    doc.paths.iter_mut().find(|q| q.name == name).map(|q| &mut q.path).ok_or_else(|| EngineError::Other(format!("no path named \"{name}\"")))
}

pub(super) fn paths_list(s: &Session) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let doc = &d.doc;
    let knots = |p: &Path| p.subpaths.iter().map(|s| s.knots.len()).sum::<usize>();
    let active = d.active_layer.and_then(|id| doc.layer(id));
    let layer = active.and_then(|l| match &l.content {
        LayerContent::Shape(sh) => Some(json!({ "kind": "shape", "layer": l.id.0, "name": format!("{} Shape Path", l.name), "knots": knots(&sh.path) })),
        _ => {
            l.vector_mask.as_ref().map(|v| json!({ "kind": "vectorMask", "layer": l.id.0, "name": format!("{} Vector Mask", l.name), "knots": knots(&v.path) }))
        }
    });
    Ok(json!({
        "paths": doc.paths.iter().map(|p| json!({ "name": p.name, "knots": knots(&p.path), "subpaths": p.path.subpaths.len() })).collect::<Vec<_>>(),
        "workPath": doc.work_path.as_ref().map(|p| json!({ "knots": knots(p), "subpaths": p.subpaths.len() })),
        "clippingPath": doc.clipping_path.as_ref().map(|c| json!({ "name": c.name, "flatness": c.flatness })),
        "layerPath": layer,
        // Type on a path: Photoshop's Type Path, which Direct Selection edits (#9114).
        "typePath": active.and_then(|l| match &l.content {
            LayerContent::Text(t) => crate::type_extra_cmds::type_path(t)
                .map(|p| json!({ "kind": "typePath", "layer": l.id.0, "name": format!("{} Type Path", l.name), "knots": knots(&p) })),
            _ => None,
        }),
    }))
}

/// The tools that override these shared commands' normal History labels with their own name:
/// Freeform Pen (#12829), Line (#13244), Triangle (#13354), Ellipse (#13223), Polygon (#13300), and Custom Shape
/// (#13461); and a shape dropped from the Shapes panel, which the reference records as Make Shape from Path (#31961).
const TOOL_HISTORY_NAMES: [&str; 7] =
    ["Freeform Pen", "Line Tool", "Triangle Tool", "Ellipse Tool", "Polygon Tool", "Custom Shape Tool", "Make Shape from Path"];

/// The names the Pen's per-click path edits record themselves under (#12890): the Work Path is written anchor by
/// anchor, and each click is the step the reference application names. They belong to the Pen's drawing, like the
/// tool names above; any other `path.set` keeps the normal Work Path or Save Path label. The last three (a handle
/// dragged alone, an anchor removed, one inserted) were not measured in the reference.
pub const PEN_STEP_NAMES: [&str; 9] = [
    "New Work Path",
    "New Anchor Point",
    "Close Path",
    "New Path Component",
    "Pick-up Path",
    "Drag Anchor Point",
    "Drag Direction Point",
    "Delete Anchor Point",
    "Add Anchor Point",
];

/// The step Path Selection's drag of a whole saved path or shape layer records (#13290), as the
/// reference application names it. Only `path.set` and `shape.edit` accept it.
pub const DRAG_PATHS: &str = "Drag Paths";

/// The step the Paths panel's Duplicate Path records (#31588), as the reference application names it. Only `path.set`
/// accepts it.
pub const DUPLICATE_PATH: &str = "Duplicate Path";

/// Validate before editing so malformed automation input cannot change the document.
pub(super) fn pen_history_name<'a>(p: &Value, cmd: &str, default: &'a str) -> Result<&'a str> {
    match p.get("historyName") {
        None | Some(Value::Null) => Ok(default),
        Some(v) => TOOL_HISTORY_NAMES.into_iter().chain(PEN_STEP_NAMES).find(|&n| v.as_str() == Some(n)).ok_or_else(|| {
            bad(
                cmd,
                "`historyName` must be \"Freeform Pen\", \"Line Tool\", \"Triangle Tool\", \"Ellipse Tool\", \"Polygon Tool\", \"Custom Shape Tool\", \"Make Shape from Path\" or a Pen step name: \
                     \"New Work Path\", \"New Anchor Point\", \"Close Path\", \"New Path Component\", \"Pick-up Path\", \"Drag Anchor Point\", \
                     \"Drag Direction Point\", \"Delete Anchor Point\", \"Add Anchor Point\"",
            )
        }),
    }
}

/// Replaces the Work Path or a saved path, or appends subpaths with the requested operation.
/// An optional tool history label overrides the normal Work Path or Save Path label.
pub(super) fn path_set(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.set";
    let path = parse_path(p.get("path").ok_or_else(|| bad(CMD, "missing `path`"))?).map_err(|e| bad(CMD, e))?;
    let name = p.get("name").and_then(Value::as_str).map(str::to_string);
    let append = p.get("op").and_then(Value::as_str).map(|o| op_from(o).ok_or_else(|| bad(CMD, format!("unknown op `{o}`")))).transpose()?;
    let label = match p.get("historyName").and_then(Value::as_str) {
        Some(DRAG_PATHS) => DRAG_PATHS,
        Some(DUPLICATE_PATH) => DUPLICATE_PATH,
        Some("New Path") => "New Path",
        _ => pen_history_name(p, CMD, if is_work(name.as_deref()) { "Work Path" } else { "Save Path" })?,
    };
    // Editing the path the painting symmetry is taken from moves the symmetry with it.
    let source = if is_work(name.as_deref()) { "work".to_owned() } else { name.clone().unwrap_or_default() };
    let follows = crate::symmetry_cmds::follows_path(s, &source);
    s.edit(label, |doc, _| {
        let merge = |old: Option<&Path>, new: Path| -> Result<Path> {
            let merged = match (old, append) {
                (Some(o), Some(op)) => {
                    let mut o = o.clone();
                    o.subpaths.extend(new.subpaths.into_iter().map(|mut sp| {
                        sp.op = op;
                        sp
                    }));
                    o
                }
                _ => new,
            };
            // Appending small Pen components must not bypass the complete path's bounds and
            // tessellation budget. Validate before changing the document or its history.
            vector::flatten::validate_path(&merged).map_err(|e| bad(CMD, e))?;
            Ok(merged)
        };
        if is_work(name.as_deref()) {
            doc.work_path = Some(merge(doc.work_path.as_ref(), path)?);
        } else {
            let n = name.clone().unwrap_or_default();
            match doc.paths.iter_mut().find(|q| q.name == n) {
                Some(q) => {
                    q.path = merge(Some(&q.path), path)?;
                    end_lost_symmetry(q);
                }
                None => doc.paths.push(NamedPath { name: n, path: merge(None, path)?, psd_raw: None, symmetry: None }),
            }
        }
        Ok(())
    })?;
    if follows {
        crate::symmetry_cmds::follow_path_edit(s, &source);
    }
    let path = resolve_path_for(s, p)?;
    Ok(json!({ "name": name.unwrap_or_else(|| "work".into()), "path": path_json(&path) }))
}

pub(super) fn path_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let name = p.get("name").and_then(Value::as_str).map(str::to_string);
    // `"name": "layer"` with a `layer`: that layer's vector mask (#13291). A shape layer's own
    // path is never deleted here. Without a `layer`, "layer" is a saved path's name as ever.
    if names_layer(p)
        && let Some(layer) = p.get("layer")
    {
        if !layer.is_u64() {
            return Err(bad("path.delete", "`layer` must be a layer id"));
        }
        let id = layer_id(s, p)?;
        // Symmetry's `layer` source resolves the active shape path first, otherwise its vector
        // mask. Only deleting the active non-shape mask removes that current source.
        let symmetry = s
            .active()
            .filter(|st| st.active_layer == Some(id))
            .and_then(|st| st.doc.layer(id))
            .filter(|layer| !matches!(&layer.content, LayerContent::Shape(_)))
            .and_then(|_| crate::symmetry_cmds::symmetry_before_layer_path_delete(s));
        s.edit("Delete Path", |doc, _| {
            let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            l.vector_mask.take().map(|_| ()).ok_or_else(|| EngineError::Other("layer has no vector mask".into()))
        })?;
        crate::symmetry_cmds::path_deleted(s, symmetry);
        return Ok(Value::Null);
    }
    const DELETE_SELECTION: &str = "Delete Selection";
    let label = match p.get("historyName") {
        None | Some(Value::Null) => "Delete Path",
        Some(v) if v.as_str() == Some(DELETE_SELECTION) => DELETE_SELECTION,
        Some(_) => return Err(bad("path.delete", "`historyName` must be \"Delete Selection\"")),
    };
    // Deleting the path that painting symmetry mirrors across leaves symmetry off (#17384). The
    // work path answers to "work", "" and "Work Path", while symmetry stores it as "work".
    let deleted = name.as_deref().unwrap_or("work");
    let source = if is_work(Some(deleted)) { "work" } else { deleted };
    let symmetry = crate::symmetry_cmds::symmetry_before_path_delete(s, source);
    s.edit(label, |doc, _| {
        if is_work(name.as_deref()) {
            return doc.work_path.take().map(|_| ()).ok_or_else(|| EngineError::Other("no work path".into()));
        }
        let n = name.clone().unwrap_or_default();
        let before = doc.paths.len();
        doc.paths.retain(|q| q.name != n);
        if doc.paths.len() == before {
            return Err(EngineError::Other(format!("no path named \"{n}\"")));
        }
        if doc.clipping_path.as_ref().is_some_and(|c| c.name == n) {
            doc.clipping_path = None;
        }
        Ok(())
    })?;
    crate::symmetry_cmds::path_deleted(s, symmetry);
    Ok(Value::Null)
}

pub(super) fn clipping_path_set(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.clippingPath.set";
    let name = p.get("name").and_then(Value::as_str).filter(|name| !name.is_empty()).ok_or_else(|| bad(CMD, "missing saved path `name`"))?.to_owned();
    let flatness = match p.get("flatness") {
        Some(value) => {
            value.as_f64().filter(|value| value.is_finite() && (0.0..=100.0).contains(value)).ok_or_else(|| bad(CMD, "`flatness` must be between 0 and 100"))?
                as f32
        }
        None => 0.0,
    };
    s.edit("Clipping Path", |doc, _| {
        if !doc.paths.iter().any(|path| path.name == name) {
            return Err(EngineError::Other(format!("no saved path named \"{name}\"")));
        }
        doc.clipping_path = Some(ClippingPath { name: name.clone(), flatness });
        Ok(())
    })?;
    Ok(json!({ "name": name, "flatness": flatness }))
}

pub(super) fn clipping_path_clear(s: &mut Session, _p: &Value) -> Result<Value> {
    s.edit("Clear Clipping Path", |doc, _| {
        doc.clipping_path.take().ok_or_else(|| EngineError::Other("no clipping path".into()))?;
        Ok(())
    })?;
    Ok(Value::Null)
}

/// The path `path.transform` edits: `layer`'s shape path or vector mask (its vector mask alone when
/// `vector_mask` is set), else the work path or a saved path.
fn transform_target(s: &Session, p: &Value, layer: Option<LayerId>, vector_mask: bool) -> Result<Path> {
    let Some(id) = layer else { return resolve_path_for(s, p) };
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let l = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if vector_mask {
        return l.vector_mask.as_ref().map(|v| v.path.clone()).ok_or_else(|| EngineError::Other("target layer has no vector mask".into()));
    }
    match &l.content {
        LayerContent::Shape(sh) => Ok(sh.path.clone()),
        _ => l.vector_mask.as_ref().map(|v| v.path.clone()).ok_or_else(|| EngineError::Other("target layer has no shape path or vector mask".into())),
    }
}

/// `n` numbers at `key` (`[x0, y0, x1, y1]` or `[[x, y] × 4]`, flattened): finite, magnitude at
/// most 1000000. `None` when `key` is absent.
fn coords(p: &Value, key: &str, n: usize) -> Result<Option<Vec<f64>>> {
    const CMD: &str = "path.transform";
    let Some(v) = p.get(key) else { return Ok(None) };
    let flat: Vec<&Value> = match v.as_array() {
        Some(a) if a.iter().all(Value::is_array) => a.iter().filter_map(Value::as_array).flatten().collect(),
        Some(a) => a.iter().collect(),
        None => Vec::new(),
    };
    let nums: Vec<f64> = flat.iter().filter_map(|v| v.as_f64()).filter(|x| x.is_finite() && x.abs() <= 1_000_000.0).collect();
    if flat.len() != n || nums.len() != n {
        return Err(bad(CMD, format!("`{key}` must hold {n} finite numbers with magnitude at most 1000000")));
    }
    Ok(Some(nums))
}

/// How `path.transform` moves the path.
enum PathMap {
    Affine(Affine),
    /// Distort / Perspective: the box's corners go to a quad.
    Projective(photocraft_algo::transform::Homography),
    Warp(Box<photocraft_geom::warp::Warp>),
}

/// One point of the path through `map`; a point the map sends out of bounds is an error.
fn point_through(map: &PathMap, p: Point) -> Result<Point> {
    let q = match map {
        PathMap::Affine(a) => a.apply(p),
        PathMap::Projective(h) => {
            let (x, y) = h.apply(p.x, p.y);
            Point::new(x, y)
        }
        PathMap::Warp(w) => {
            let (x, y) = w.map(p.x, p.y);
            Point::new(x, y)
        }
    };
    (q.x.is_finite() && q.y.is_finite()).then_some(q).ok_or_else(|| EngineError::Other("the distortion sends part of the path out of bounds".into()))
}

/// The anchors `path.transform` moves on their own (Free Transform Points, #13209), named as
/// `path.moveAnchors` names them: `[subpath, knot]` pairs. `None` transforms the whole path; an empty
/// or malformed list is an error, and a repeated pair moves that point once.
fn anchor_list(cmd: &str, p: &Value) -> Result<Option<Vec<[usize; 2]>>> {
    let Some(v) = p.get("anchors") else { return Ok(None) };
    if v.is_null() {
        return Ok(None);
    }
    let Some(list) = v.as_array().filter(|list| !list.is_empty()) else {
        return Err(bad(cmd, "`anchors` must list [subpath, knot] pairs"));
    };
    let mut out: Vec<[usize; 2]> = Vec::with_capacity(list.len());
    for a in list {
        let [s, k] = a
            .as_array()
            .filter(|a| a.len() == 2)
            .and_then(|a| Some([a[0].as_u64()?, a[1].as_u64()?]))
            .and_then(|v| Some([usize::try_from(v[0]).ok()?, usize::try_from(v[1]).ok()?]))
            .ok_or_else(|| bad(cmd, "each anchor is [subpath, knot] with whole numbers"))?;
        if !out.contains(&[s, k]) {
            out.push([s, k]);
        }
    }
    Ok(Some(out))
}

/// The bounds the transform acts on, as `[x0, y0, x1, y1]`: the anchors and their own handles a point
/// transform names — the same measure [`Path::control_bounds`] is for the whole path — or the whole
/// path's control bounds. An index that is not a knot of `path` is an error.
fn acted_on_bounds(cmd: &str, path: &Path, anchors: Option<&[[usize; 2]]>) -> Result<[f64; 4]> {
    let mut b: Option<[f64; 4]> = None;
    if let Some(anchors) = anchors {
        for &[s, k] in anchors {
            let Some(node) = path.subpaths.get(s).and_then(|sp| sp.knots.get(k)) else {
                return Err(bad(cmd, format!("no anchor [{s}, {k}] on this path")));
            };
            for p in [node.anchor, node.in_ctrl, node.out_ctrl] {
                b = Some(match b {
                    Some([x0, y0, x1, y1]) => [x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)],
                    None => [p.x, p.y, p.x, p.y],
                });
            }
        }
    } else {
        b = path.control_bounds().map(|(x0, y0, x1, y1)| [x0, y0, x1, y1]);
    }
    b.ok_or_else(|| bad(cmd, "path has no points to transform"))
}

/// Free Transform Points (#13209): only the listed knots follow the map, each with its own handles;
/// every other anchor and handle of the path stays exactly where it is.
fn map_selected_points(path: &Path, anchors: &[[usize; 2]], map: &PathMap) -> Result<Path> {
    let mut out = path.clone();
    for &[s, k] in anchors {
        // The indices were checked against the same path before anything was edited.
        let Some(node) = out.subpaths.get_mut(s).and_then(|sp| sp.knots.get_mut(k)) else {
            return Err(EngineError::Other(format!("no anchor [{s}, {k}] on this path")));
        };
        let (anchor, handle_in, handle_out) = (point_through(map, node.anchor)?, point_through(map, node.in_ctrl)?, point_through(map, node.out_ctrl)?);
        node.anchor = anchor;
        node.in_ctrl = handle_in;
        node.out_ctrl = handle_out;
    }
    Ok(out)
}

/// A symmetry path edited into one that gives no symmetry is no longer the active one, whether or not
/// its symmetry is in force: it has none to give.
fn end_lost_symmetry(named: &mut NamedPath) {
    if named.symmetry.as_ref().is_some_and(|sym| sym.active)
        && !crate::symmetry_cmds::gives_symmetry(named)
        && let Some(sym) = named.symmetry.as_mut()
    {
        sym.active = false;
    }
}

/// Whether every anchor and handle of `path` is finite and within f32's range.
fn coords_within_f32(path: &Path) -> bool {
    let limit = f64::from(f32::MAX);
    path.subpaths
        .iter()
        .flat_map(|sub| &sub.knots)
        .flat_map(|k| [k.anchor, k.in_ctrl, k.out_ctrl])
        .all(|p| p.x.is_finite() && p.y.is_finite() && p.x.abs() <= limit && p.y.abs() <= limit)
}

/// The History step name of a `path.transform`: Edit › Transform's rotations of a whole path are
/// named Rotate (#29734), and the shape tools' box round one component, named by its anchors, Transform Path (#34018).
fn transform_step_name(p: &Value) -> Result<&'static str> {
    let anchors = p.get("anchors").is_some_and(|v| !v.is_null());
    match p.get("stepName") {
        None | Some(Value::Null) if anchors => Ok("Transform Points"),
        None | Some(Value::Null) => Ok(TRANSFORM_PATH),
        Some(name) if name.as_str() == Some(TRANSFORM_PATH) => Ok(TRANSFORM_PATH),
        Some(name) if name.as_str() == Some(crate::transform_cmds::ROTATE) && !anchors => Ok(crate::transform_cmds::ROTATE),
        Some(_) => Err(bad("path.transform", "`stepName` must be \"Transform Path\", or \"Rotate\" without `anchors`")),
    }
}

/// The `check_params` hook: invalid params are refused before a floating selection drops.
pub(crate) fn check_params(_: &Session, id: &str, p: &Value) -> Result<()> {
    match id {
        "path.transform" => transform_step_name(p).map(|_| ()),
        "path.detectEdge" => parse_edge_params(p, id, false).map(|_| ()),
        "path.traceEdge" => parse_edge_params(p, id, true).map(|_| ()),
        _ => Ok(()),
    }
}

pub(super) fn path_transform(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.transform";
    let name = p.get("name").and_then(Value::as_str).unwrap_or("work").to_owned();
    let layer_id = if names_layer(p) { Some(layer_id(s, p)?) } else { None };
    let vector_mask = match p.get("vectorMask") {
        None => false,
        Some(Value::Bool(v)) => *v,
        Some(_) => return Err(bad(CMD, "`vectorMask` must be true or false")),
    };
    // A shape layer's path is its content; only an explicit vector-mask target edits the mask.
    if vector_mask && layer_id.is_none() {
        return Err(bad(CMD, "`vectorMask` needs `\"name\":\"layer\"`"));
    }
    if let Some(id) = layer_id {
        // Both explicit and implicit layer-mask paths must respect Lock All on the layer or
        // its groups. Pixel-only locks still allow mask edits; shape content checks them below.
        crate::commands::check_all_unlocked(&s.active().ok_or(EngineError::NoDocument)?.doc, id)?;
    }
    // The anchors of a point-level transform (Free Transform Points, #13209), checked against the
    // path before anything changes: a stale anchor list must refuse, not move another point.
    let anchors = anchor_list(CMD, p)?;
    if let Some(anchors) = &anchors {
        acted_on_bounds(CMD, &transform_target(s, p, layer_id, vector_mask)?, Some(anchors))?;
    }
    // The box Distort, Perspective and Warp frame: `rect`, else the bounds of what is transformed.
    let frame = |s: &Session| -> Result<[f64; 4]> {
        let r = match coords(p, "rect", 4)? {
            Some(r) => [r[0], r[1], r[2], r[3]],
            None => acted_on_bounds(CMD, &transform_target(s, p, layer_id, vector_mask)?, anchors.as_deref())?,
        };
        if r[2] - r[0] <= 0.0 || r[3] - r[1] <= 0.0 {
            return Err(bad(CMD, "`rect` must have a positive width and height (a straight path needs a `rect`)"));
        }
        Ok(r)
    };
    let map = if let Some(values) = p.get("matrix") {
        let values = values.as_array().filter(|values| values.len() == 6).ok_or_else(|| bad(CMD, "`matrix` must contain six numbers"))?;
        let mut m = [0.0; 6];
        for (slot, value) in m.iter_mut().zip(values) {
            *slot = value
                .as_f64()
                .filter(|number| number.is_finite() && number.abs() <= 1_000_000.0)
                .ok_or_else(|| bad(CMD, "matrix entries must be finite numbers with magnitude at most 1000000"))?;
        }
        PathMap::Affine(Affine { m })
    } else if let Some(q) = coords(p, "quad", 8)? {
        // Distort and Perspective (#3027): where the frame's corners go, clockwise from top-left.
        let quad = [[q[0], q[1]], [q[2], q[3]], [q[4], q[5]], [q[6], q[7]]];
        let h = photocraft_algo::transform::Homography::rect_to_quad(frame(s)?, quad)
            .filter(|h| h.0.iter().all(|v| v.is_finite()) && h.inverse().is_some())
            .ok_or_else(|| bad(CMD, "degenerate quad"))?;
        let [a, b, c, d, e, f, g, hh, i] = h.0;
        if g.abs() < 1e-12 && hh.abs() < 1e-12 && i.abs() > 1e-12 {
            // A parallelogram is affine: a live shape stays live.
            PathMap::Affine(Affine { m: [a / i, d / i, b / i, e / i, c / i, f / i] })
        } else {
            PathMap::Projective(h)
        }
    } else if ["warp", "style", "mesh"].iter().any(|key| p.get(*key).is_some()) {
        let w = crate::warp_cmds::warp_from_params(CMD, p, frame(s)?)?;
        if [w.bend, w.h_distort, w.v_distort].iter().chain(w.bounds.iter()).any(|v| !v.is_finite() || v.abs() > 1_000_000.0) {
            return Err(bad(CMD, "warp values must be finite numbers with magnitude at most 1000000"));
        }
        PathMap::Warp(Box::new(w))
    } else {
        let number = |key: &str, default: f64| -> Result<f64> {
            match p.get(key) {
                Some(value) => value
                    .as_f64()
                    .filter(|n| n.is_finite() && n.abs() <= 1_000_000.0)
                    .ok_or_else(|| bad(CMD, format!("`{key}` must be a finite number with magnitude at most 1000000"))),
                None => Ok(default),
            }
        };
        // A translation is a distance on the path's own plane, which work and saved paths let reach f32's
        // range: scaling a far-off path about its centre needs a shift beyond 1000000 (#34025). A layer's
        // shape or vector mask keeps the limit of 1000000, as its coordinates do. The mapped work or saved
        // path is checked before it is stored, below.
        let translation = |key: &str| -> Result<f64> {
            match p.get(key) {
                Some(value) if layer_id.is_none() => value
                    .as_f64()
                    .filter(|n| n.is_finite() && n.abs() <= f64::from(f32::MAX))
                    .ok_or_else(|| bad(CMD, format!("`{key}` must be a finite number representable as f32"))),
                Some(value) => value
                    .as_f64()
                    .filter(|n| n.is_finite() && n.abs() <= 1_000_000.0)
                    .ok_or_else(|| bad(CMD, format!("`{key}` must be a finite number with magnitude at most 1000000"))),
                None => Ok(0.0),
            }
        };
        if !["translateX", "translateY", "scaleX", "scaleY", "angle"].iter().any(|key| p.get(*key).is_some()) {
            return Err(bad(CMD, "pass `matrix`, `quad`, a warp (`style`, `mesh` or `warp`) or translate/scale/angle parameters"));
        }
        let (tx, ty) = (translation("translateX")?, translation("translateY")?);
        let (sx, sy) = (number("scaleX", 1.0)?, number("scaleY", 1.0)?);
        let angle = number("angle", 0.0)?;
        // An explicit `layer` parameter determines both the transformed path and its pivot (#3062);
        // `anchors` pivots on the bounds of the anchors it names.
        let path = transform_target(s, p, layer_id, vector_mask)?;
        let [x0, y0, x1, y1] = acted_on_bounds(CMD, &path, anchors.as_deref())?;
        let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        PathMap::Affine(
            Affine::translate(-cx, -cy)
                .then(&Affine { m: [sx, 0.0, 0.0, sy, 0.0, 0.0] })
                .then(&Affine::rotate(angle.to_radians()))
                .then(&Affine::translate(cx + tx, cy + ty)),
        )
    };
    let out = match &map {
        PathMap::Affine(a) => json!({ "name": name, "matrix": a.m }),
        PathMap::Projective(h) => json!({ "name": name, "homography": h.0 }),
        PathMap::Warp(_) => json!({ "name": name, "warp": true }),
    };
    let label = transform_step_name(p)?;
    if !vector_mask
        && let Some(id) = layer_id
        && s.active().and_then(|d| d.doc.layer(id)).is_some_and(|layer| matches!(layer.content, LayerContent::Shape(_)))
    {
        with_shape(s, id, label, |shape, _| {
            if let Some(anchors) = &anchors {
                // Only part of the outline moved: the live shape's parameters cannot describe that,
                // as with any other point-level path edit.
                shape.path = map_selected_points(&shape.path, anchors, &map)?;
                shape.live = None;
            } else {
                match &map {
                    PathMap::Affine(a) => transform_shape(shape, a),
                    PathMap::Projective(h) => map_shape(shape, Some(h), None)?,
                    PathMap::Warp(w) => map_shape(shape, None, Some(w))?,
                }
            }
            shape.psd_raw = None;
            Ok(())
        })?;
        return Ok(out);
    }
    // The painting symmetry taken from the path moves with it, as with `path.set`. A layer's path does
    // not: `paint.transformSymmetry` moves that one.
    let source = if is_work(Some(&name)) { "work" } else { name.as_str() };
    let follows = layer_id.is_none() && crate::symmetry_cmds::follows_path(s, source);
    s.edit(label, |doc, _| {
        let path = path_mut(doc, &name, layer_id)?;
        let mapped = match &anchors {
            Some(anchors) => map_selected_points(path, anchors, &map)?,
            None => match &map {
                PathMap::Affine(a) => path.transform(a),
                PathMap::Projective(h) => map_path(path, Some(h), None)?,
                PathMap::Warp(w) => map_path(path, None, Some(w))?,
            },
        };
        // A work or saved path keeps coordinates that are finite and within f32's range, as `path.set` requires,
        // so a far shift cannot leave one that a later edit refuses; the refusal leaves the path and History as
        // they were. Only the coordinates are checked: a transform adds no knots, so a path that already has more
        // than `path.set` takes (a traced selection, a type layer's outline) can still be moved.
        if layer_id.is_none() && !coords_within_f32(&mapped) {
            return Err(bad(CMD, "path coordinates must be finite and representable as f32"));
        }
        *path = mapped;
        if layer_id.is_none()
            && let Some(named) = doc.paths.iter_mut().find(|q| q.name == name)
        {
            end_lost_symmetry(named);
        }
        Ok(())
    })?;
    if follows {
        crate::symmetry_cmds::follow_path_edit(s, source);
    }
    Ok(out)
}

pub(super) fn path_rename(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.rename";
    let name = p.get("name").and_then(Value::as_str).map(str::to_string);
    let to = p.get("to").and_then(Value::as_str).filter(|t| !t.is_empty()).ok_or_else(|| bad(CMD, "missing `to`"))?.to_string();
    if is_work(Some(&to)) {
        return Err(bad(CMD, "`to` cannot name the work path"));
    }
    // The painting symmetry taken from the path keeps it under its new name; a saved work path
    // becomes the active symmetry path.
    let source = if is_work(name.as_deref()) { "work".to_owned() } else { name.clone().unwrap_or_default() };
    let follows = crate::symmetry_cmds::follows_path(s, &source);
    // A path symmetry names its source path, and "layer" names the active layer's path instead.
    if follows && to == "layer" && s.active().and_then(|st| st.symmetry.as_ref()).and_then(|sym| sym.path_source()).is_some() {
        return Err(bad(CMD, "the path the painting symmetry is taken from cannot be named \"layer\""));
    }
    s.edit(if is_work(name.as_deref()) { "Save Path" } else { "Rename Path" }, |doc, _| {
        if doc.paths.iter().any(|q| q.name == to) {
            return Err(EngineError::Other(format!("a path named \"{to}\" already exists")));
        }
        if is_work(name.as_deref()) {
            // Photoshop: saving the work path turns it into a named path.
            let path = doc.work_path.take().ok_or_else(|| EngineError::Other("no work path".into()))?;
            let symmetry = follows.then(|| {
                crate::symmetry_cmds::deactivate(doc);
                photocraft_doc::PathSymmetry { active: true, ..Default::default() }
            });
            doc.paths.push(NamedPath { name: to.clone(), path, psd_raw: None, symmetry });
            return Ok(());
        }
        let n = name.clone().unwrap_or_default();
        let q = doc.paths.iter_mut().find(|q| q.name == n).ok_or_else(|| EngineError::Other(format!("no path named \"{n}\"")))?;
        q.name = to.clone();
        if let Some(c) = doc.clipping_path.as_mut()
            && c.name == n
        {
            c.name = to.clone();
        }
        Ok(())
    })?;
    if follows {
        crate::symmetry_cmds::rename_source(s, &source, &to);
    }
    // The symmetry remembered for Last Used Symmetry follows the new name too.
    if let Some(st) = s.active_mut() {
        crate::symmetry_cmds::rename_last_used(st, &source, &to);
    }
    Ok(json!({ "name": to }))
}

/// The mask of `path` over `area` without anti-aliasing (#29291): 1 for every pixel whose centre lies inside the path,
/// however little of the pixel is covered. A centre exactly on the outline counts on the right and bottom edge, not
/// on the left and top edge. Subpath operations, fill rule and inversion work as in [`vector::Rasterizer`].
pub(super) fn hard_edge_mask(path: &Path, area: Rect) -> Vec<f32> {
    struct Edge {
        top: (f64, f64),
        bottom: (f64, f64),
        dir: i32,
        component: usize,
    }
    // A centre counts or it doesn't, so curves are flattened as finely as the flattener goes, not as for soft edges.
    const TOLERANCE: f64 = 1e-4;
    let lines = vector::flatten_path(path, TOLERANCE);
    let components = path.components();
    let mut edges = Vec::new();
    for (component, subpaths) in components.iter().enumerate() {
        for line in lines.get(subpaths.clone()).unwrap_or_default() {
            // Open subpaths are closed by a straight line, as in every fill.
            for (&a, &b) in line.pts.iter().zip(line.pts.iter().cycle().skip(1)) {
                if ![a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite()) {
                    continue;
                }
                if a.1 == b.1 {
                    continue;
                }
                let (top, bottom, dir) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
                edges.push(Edge { top, bottom, dir, component });
            }
        }
    }
    edges.sort_by(|a, b| a.top.1.total_cmp(&b.top.1));

    let ops: Vec<PathOp> = components.iter().map(|c| path.effective_op(c.start)).collect();
    // Without other operations a pixel is inside when any component holds it, so counting them is enough.
    let union_only = ops.iter().all(|op| matches!(op, PathOp::Combine | PathOp::Join));
    let holds = |winding: i32| match path.fill_rule {
        FillRule::NonZero => winding != 0,
        FillRule::EvenOdd => winding & 1 != 0,
    };
    let (width, x0) = (area.width() as usize, f64::from(area.x0));
    let mut mask = vec![0.0f32; width * area.height() as usize];
    let mut winding = vec![0i32; components.len()];
    let (mut active, mut crossings) = (Vec::<&Edge>::new(), Vec::<(f64, i32, usize)>::new());
    let mut next = 0;
    for (row, y) in mask.chunks_exact_mut(width.max(1)).zip(area.y0..) {
        // An edge crosses this row's centre line above its lower end and not at its upper end, so a centre on a top
        // edge is outside and one on a bottom edge is inside.
        let centre = f64::from(y) + 0.5;
        while let Some(e) = edges.get(next).filter(|e| e.top.1 < centre) {
            active.push(e);
            next += 1;
        }
        active.retain(|e| e.bottom.1 >= centre);
        // A row no edge crosses is all in or all out, and costs nothing per component.
        if active.is_empty() {
            if path.inverted {
                row.fill(1.0);
            }
            continue;
        }
        crossings.clear();
        crossings.extend(active.iter().map(|e| (crossing_x(e.top, e.bottom, centre), e.dir, e.component)));
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut holding = 0usize;
        let mut inside = path.inverted;
        let mut from = 0usize;
        for &(x, dir, component) in &crossings {
            // The first pixel whose centre lies right of the crossing: a centre on a left edge is outside and one on
            // a right edge is inside.
            let to = ((x - x0 - 0.5).floor() + 1.0).clamp(0.0, width as f64) as usize;
            if inside && let Some(span) = row.get_mut(from..to) {
                span.fill(1.0);
            }
            from = to;
            let was = holds(winding[component]);
            winding[component] += dir;
            let now = holds(winding[component]);
            if was == now {
                continue;
            }
            holding = if now { holding + 1 } else { holding - 1 };
            let combined = if union_only {
                holding > 0
            } else {
                ops.iter().zip(&winding).fold(false, |acc, (op, &w)| match op {
                    PathOp::Combine | PathOp::Join => acc | holds(w),
                    PathOp::Subtract => acc & !holds(w),
                    PathOp::Intersect => acc & holds(w),
                    PathOp::Exclude => acc ^ holds(w),
                })
            };
            inside = combined ^ path.inverted;
        }
        if inside && let Some(span) = row.get_mut(from..) {
            span.fill(1.0);
        }
        // Only the components this row crossed have a winding to clear.
        for &(_, _, component) in &crossings {
            winding[component] = 0;
        }
    }
    mask
}

/// `a - b` rounded, and what the rounding lost (exact for finite results: `a - b = difference + lost`).
fn two_difference(a: f64, b: f64) -> (f64, f64) {
    let difference = a - b;
    let virtual_b = a - difference;
    (difference, (a - (difference + virtual_b)) + (virtual_b - b))
}

/// Where the edge from `top` to `bottom` (`top.1 < bottom.1`, all finite) crosses the line `y = centre`, which lies
/// between them. The edge keeps its own slope however far its ends lie outside the canvas.
fn crossing_x(top: (f64, f64), bottom: (f64, f64), centre: f64) -> f64 {
    // Measured from the nearer end, and divided last: a crossing exactly on a pixel centre must stay there.
    let near = if centre - top.1 <= bottom.1 - centre { top } else { bottom };
    let rise = centre - near.1;
    let ((dx, dx_lost), (dy, dy_lost)) = (two_difference(bottom.0, top.0), two_difference(bottom.1, top.1));
    if dx.is_finite() && dy.is_finite() {
        if dx_lost == 0.0 && dy_lost == 0.0 {
            let scaled = dx * rise;
            if scaled.is_finite() {
                return near.0 + scaled / dy;
            }
        } else {
            // A difference that rounded (an end far outside next to one inside) would move a crossing off a pixel
            // centre. The slope with the rounding put back is exact where the true slope is, as for a diagonal.
            let relative = |lost: f64, whole: f64| if lost == 0.0 { 0.0 } else { lost / whole };
            let slope = dx / dy * (1.0 + (relative(dx_lost, dx) - relative(dy_lost, dy)));
            if slope.is_finite() && (rise * slope).is_finite() {
                return near.0 + rise * slope;
            }
        }
    }
    // Extreme coordinates: halve every difference so that none overflows, and take the ratio first. The nearer end is
    // at most half way, so the offset is at most half of `dx` and the crossing stays between the two ends.
    let ratio = (centre / 2.0 - near.1 / 2.0) / (bottom.1 / 2.0 - top.1 / 2.0);
    near.0 + (bottom.0 / 2.0 - top.0 / 2.0) * ratio * 2.0
}

/// Where Make Selection's last Feather Radius and Anti-aliased are kept: the preferences' `dialogs` map.
pub const MAKE_SELECTION: &str = "path.toSelection";

/// The Feather Radius and Anti-aliased Make Selection last ran with: 0 and on before the first time.
pub fn make_selection_values(s: &Session) -> (f64, bool) {
    let kept = s.prefs().dialogs.get(MAKE_SELECTION);
    let feather = kept.and_then(|v| v.get("feather")).and_then(Value::as_f64).filter(|n| n.is_finite()).map(|n| n.clamp(0.0, 250.0));
    let aa = kept.and_then(|v| v.get("antiAlias")).and_then(Value::as_bool);
    (feather.unwrap_or(0.0), aa.unwrap_or(true))
}

/// Keep the values a `path.toSelection` call gave; one left out stays as it was.
fn remember_make_selection(s: &mut Session, p: &Value) {
    let (feather, aa) = make_selection_values(s);
    let feather = p.get("feather").and_then(Value::as_f64).unwrap_or(feather);
    let aa = p.get("antiAlias").and_then(Value::as_bool).unwrap_or(aa);
    let kept = json!({ "feather": feather, "antiAlias": aa });
    if s.prefs().dialogs.get(MAKE_SELECTION) != Some(&kept) {
        s.prefs.edit(|prefs| prefs.dialogs.insert(MAKE_SELECTION.into(), kept));
    }
}

pub(super) fn path_to_selection(s: &mut Session, p: &Value) -> Result<Value> {
    let path = chosen_subpaths(resolve_path_for(s, p)?, p, "path.toSelection")?;
    // `"remember": false` (the shortcuts, the Paths panel's other loads) neither reads nor stores the kept values.
    let remember = match p.get("remember") {
        None => true,
        Some(Value::Bool(v)) => *v,
        _ => return Err(bad("path.toSelection", "`remember` must be a boolean")),
    };
    // Validate before rasterizing or touching selection history. An unchecked feather value
    // could silently become zero (string), or expand into an excessive blur.
    let feather = match p.get("feather") {
        None if remember => make_selection_values(s).0 as f32,
        None => 0.0,
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite() && *n <= 1000.0)
            .ok_or_else(|| bad("path.toSelection", "`feather` must be a finite number, at most 1000"))?
            .clamp(0.0, 250.0) as f32,
    };
    let aa = match p.get("antiAlias") {
        None => true,
        Some(Value::Bool(v)) => *v,
        _ => return Err(bad("path.toSelection", "`antiAlias` must be a boolean")),
    };
    let mode = match p.get("mode") {
        None => SelectionMode::Replace,
        Some(Value::String(v)) if matches!(v.as_str(), "replace" | "add" | "subtract" | "intersect") => SelectionMode::parse(v),
        _ => return Err(bad("path.toSelection", "`mode` must be replace, add, subtract or intersect")),
    };
    let (canvas, had_selection) = {
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        (doc.bounds(), doc.selection.is_some())
    };
    let raster = vector::fill_rasterizer(&path, vector::DEFAULT_TOLERANCE);
    // No mask is drawn, and no memory checked, when a path whose bounds miss the canvas is all there would be: it selects
    // nothing by itself (#29268).
    let alone = mode_beside(mode, had_selection) == SelectionMode::Replace;
    let nothing_to_draw = alone && raster.pixel_bounds().is_some_and(|bounds| bounds.intersect(&canvas).is_empty());
    let made = if nothing_to_draw { None } else { Some(PathMask::new(&path, &raster, canvas, aa, feather)?) };
    let selected = s.edit("Make Selection", |doc, _| {
        let mode = mode_beside(mode, doc.selection.is_some());
        let alone = mode == SelectionMode::Replace;
        // A path that covers no pixel of the canvas selects nothing by itself (#29268).
        doc.selection = match &made {
            Some(made) if !(alone && !made.on_canvas) => sel::try_combine_band(doc.selection.as_ref(), &made.coverage, made.area, mode)?,
            Some(_) => None,
            // No mask was drawn because the result was known to be nothing. A selection that has appeared since the command
            // read it would need the mask, so the command stops rather than guess.
            None if alone => None,
            None => return Err(EngineError::Other("the selection changed while the path was made into a selection".into())),
        };
        Ok(doc.selection.is_some())
    })?;
    if remember && (p.get("feather").is_some() || p.get("antiAlias").is_some()) {
        remember_make_selection(s, p);
    }
    Ok(json!({ "selected": selected }))
}

/// The mode Make Selection combines with. With nothing selected there is nothing to combine with, so every mode selects the
/// path (#29296).
fn mode_beside(mode: SelectionMode, has_selection: bool) -> SelectionMode {
    if has_selection { mode } else { SelectionMode::Replace }
}

/// A path drawn as a selection mask over `area`, which may reach past the canvas.
struct PathMask {
    coverage: Vec<f32>,
    area: Rect,
    /// Whether the path itself, without its feather, covers any of the canvas.
    on_canvas: bool,
}

impl PathMask {
    /// Draws `raster` over its own bounds and the feather's spread, up to the reach a lasso selection has past the canvas
    /// (a lasso with a feather stays within the canvas, so this window can be several canvases). An inverted path has no
    /// bounds and is drawn over the canvas. Refused, before anything is allocated, when [`ensure_mask_fits`] says so.
    fn new(path: &Path, raster: &vector::Rasterizer, canvas: Rect, anti_alias: bool, feather: f32) -> Result<Self> {
        let limit = selection_cmds::selection_limit(canvas);
        let area = raster.pixel_bounds().map_or(canvas, |bounds| selection_cmds::feather_window(bounds, limit, feather));
        ensure_mask_fits(area, canvas, feather)?;
        // Without anti-aliasing a pixel counts when its centre lies inside the path (#29291).
        let mut coverage = if anti_alias { raster.render(area) } else { hard_edge_mask(path, area) };
        let on_canvas = covers(&coverage, area, canvas);
        if feather > 0.0 {
            coverage = sel::feather(&coverage, area.width() as usize, area.height() as usize, feather);
        }
        Ok(Self { coverage, area, on_canvas })
    }
}

/// Refuses a mask over `area` that takes more than the dense working memory budget on top of one over the `canvas`, which
/// was never limited, and in the browser any mask that can't fit in memory.
pub(super) fn ensure_mask_fits(area: Rect, canvas: Rect, feather: f32) -> Result<()> {
    let per_pixel = mask_bytes_per_pixel(feather);
    let bytes = |r: Rect| per_pixel.saturating_mul(u64::from(r.width())).saturating_mul(u64::from(r.height()));
    let limit = crate::allocation::MAX_DENSE_BYTES.saturating_add(bytes(canvas));
    crate::allocation::check_dense_within(area, per_pixel, limit, "Make Selection")?;
    crate::memory_gate::ensure("make the selection", bytes(area))
}

/// Bytes a pixel of the mask takes at its peak: a feather also holds a pass and the result. Without one, the 8-bit
/// selection built from the mask comes on top.
fn mask_bytes_per_pixel(feather: f32) -> u64 {
    let sample = size_of::<f32>() as u64;
    if feather > 0.0 { 3 * sample } else { sample + 1 }
}

/// Whether the mask `coverage` over `area` selects any pixel of `canvas`.
fn covers(coverage: &[f32], area: Rect, canvas: Rect) -> bool {
    let shared = area.intersect(&canvas);
    if shared.is_empty() {
        return false;
    }
    let (left, right) = ((shared.x0 - area.x0) as usize, (shared.x1 - area.x0) as usize);
    let rows = coverage.chunks_exact(area.width() as usize).skip((shared.y0 - area.y0) as usize).take(shared.height() as usize);
    rows.flat_map(|row| &row[left..right]).any(|v| *v > 0.0)
}

/// `path.toSelection` with the combine mode fixed by the command (⌘⇧↩ adds, ⌘⌥↩ subtracts,
/// ⇧⌥⌘↩ intersects);
/// a `mode` in the params is overridden, the rest is forwarded and validated as usual.
pub(super) fn path_to_selection_with_mode(s: &mut Session, p: &Value, mode: &str) -> Result<Value> {
    let mut q = match p {
        Value::Object(_) => p.clone(),
        _ => json!({}),
    };
    q["mode"] = json!(mode);
    q["remember"] = json!(false);
    path_to_selection(s, &q)
}

pub(super) fn select_to_work_path(s: &mut Session, p: &Value) -> Result<Value> {
    let tol = f64p(p, "tolerance").unwrap_or(2.0).clamp(0.5, 10.0);
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let area = d.doc.bounds();
    let sel_surface = d.doc.selection.as_ref().ok_or_else(|| EngineError::Other("no selection".into()))?;
    let mask = sel::mask_from_surface(Some(sel_surface), area);
    let mut path = vector::trace::trace_outline(&mask, area, 0.0, tol);
    vector::trace::set_work_path_ops(&mut path, &mask, area);
    let knots: usize = path.subpaths.iter().map(|s| s.knots.len()).sum();
    let subpaths = path.subpaths.len();
    s.edit("Make Path", |doc, _| {
        doc.selection = None;
        doc.work_path = Some(path);
        Ok(())
    })?;
    Ok(json!({ "subpaths": subpaths, "knots": knots }))
}

pub(super) fn path_fill(s: &mut Session, p: &Value) -> Result<Value> {
    let path = chosen_subpaths(resolve_path_for(s, p)?, p, "path.fill")?;
    let mode = p.get("mode").and_then(Value::as_str).and_then(parse_blend).unwrap_or(BlendMode::Normal);
    let contents = fill_contents(s, p, mode)?;
    let feather = f64p(p, "feather").unwrap_or(0.0) as f32;
    let aa = p.get("antiAlias").and_then(Value::as_bool).unwrap_or(true);
    let id = layer_id(s, p)?;
    let keep_alpha = keeps_alpha(s, p, id, mode)?;
    let percent = f64p(p, "opacity").unwrap_or(100.0);
    // Dissolve takes a whole percent in Edit › Fill, so also here with Preserve Transparency, with History and in an
    // Indexed Color document, where a colour fills as Edit › Fill does.
    let indexed = s.active().is_some_and(|st| indexed_table(&st.doc).is_some());
    let as_edit_fill = keep_alpha || indexed || matches!(contents, FillContents::History(_));
    let percent = if as_edit_fill && mode == BlendMode::Dissolve { percent.round() } else { percent };
    let opacity = (percent / 100.0).clamp(0.0, 1.0) as f32;
    s.edit("Fill Path", |doc, _| {
        // The layer's own refusals come first, so they are what the user sees when the fill would be empty too.
        let locks = doc.effective_locks(id);
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        if locks.pixels || locks.all {
            return Err(EngineError::Other(format!("Could not complete your request because the layer \"{}\" is locked", l.name)));
        }
        if l.surface_mut().is_none() {
            return Err(EngineError::Other("Fill Path needs a pixel layer".into()));
        }
        let lock = locks.transparency;
        let canvas = doc.bounds();
        // An inverted path covers the canvas around its subpaths, so only an upright one can have nothing to fill.
        let lines = if path.inverted { Vec::new() } else { vector::flatten_path(&path, vector::DEFAULT_TOLERANCE) };
        // A path with no points at all is left to fill nothing, as before.
        let drawn = lines.iter().any(|l| !l.pts.is_empty());
        if drawn && lines.iter().all(|l| is_straight(&l.pts)) {
            return Err(EngineError::Other("Could not fill the path because it encloses no area".into()));
        }
        let r = vector::fill_rasterizer(&path, vector::DEFAULT_TOLERANCE);
        // Allow for the feather kernel and a pixel of antialiasing.
        let feather_pad = (feather.ceil() as i32).saturating_mul(3).saturating_add(1);
        let area = r.pixel_bounds().map_or(canvas, |b| b.inflate(feather_pad).intersect(&canvas));
        // Without feather nothing reaches back in from outside; `area` has a pixel of slack, so test the points.
        // A straight subpath covers nothing wherever it lies.
        let outside = feather <= 0.0 && drawn && lines.iter().all(|l| is_straight(&l.pts) || is_beside(&l.pts, canvas));
        if area.is_empty() || outside {
            return Err(EngineError::Other("Could not fill the path because it does not overlap the canvas".into()));
        }
        let mut cov = r.render(area);
        if !aa {
            cov.iter_mut().for_each(|v| *v = if *v >= 0.5 { 1.0 } else { 0.0 });
        }
        if feather > 0.0 {
            cov = photocraft_algo::paint::feather_coverage(&cov, area.width() as usize, area.height() as usize, feather);
        }
        // An active selection limits the fill, soft edges included, as every other fill does (#2387).
        if let Some(selection) = doc.selection.as_ref() {
            let mask = sel::mask_from_surface(Some(selection), area);
            cov.iter_mut().zip(&mask).for_each(|(c, m)| *c *= m);
        }
        let cmyk = CmykSpace::for_profile(doc.icc_profile.as_ref());
        let table = indexed_table(doc);
        // A Bitmap document holds black or white only, as Edit > Fill keeps it (#17475): opacity is an on/off threshold
        // at 50 %, Dissolve keeps its odds per pixel, and each pixel the fill paints is snapped to black or white
        // (#29262). Pixels the fill does not paint, including ones outside the path or the selection, are not touched.
        let bitmap = doc.mode == ColorMode::Bitmap;
        let opacity = if bitmap && mode != BlendMode::Dissolve { if opacity >= 0.5 { 1.0 } else { 0.0 } } else { opacity };
        let background = doc.is_background(id);
        let surf = doc.layer_mut(id).and_then(|l| l.surface_mut()).ok_or_else(|| EngineError::Other("Fill Path needs a pixel layer".into()))?;
        match &contents {
            FillContents::History(source) => {
                let blend = Blend { mode, opacity, keep_alpha: keep_alpha || lock, restore: true, threshold: false, mask_target: false, opacity_steps: false };
                let pixels = history_pixels(source, id, background)?;
                let coverage = sel::mask_to_surface(&cov, area);
                photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || blend_into(surf, area, &pixels, Some(&coverage), blend))?;
                surf.prune();
            }
            // Preserve Transparency, and any colour in an Indexed Color document, which must stay in the colour table.
            FillContents::Color(_, source) | FillContents::Inks(source) if keep_alpha || table.is_some() => {
                photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
                    fill_keeping_alpha(surf, area, &cov, source, (mode, opacity), (keep_alpha || lock, table.as_ref()))
                })?
            }
            FillContents::Inks(source) => {
                let blend = Blend { mode, opacity, keep_alpha: lock, restore: false, threshold: false, mask_target: false, opacity_steps: false };
                let coverage = sel::mask_to_surface(&cov, area);
                photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || blend_into(surf, area, source, Some(&coverage), blend))?;
                surf.prune();
            }
            FillContents::Color(src, _) => paint_coverage(surf, area, &cov, *src, CoverageBlend { opacity, mode, lock_alpha: lock, bitmap }),
        }
        Ok(())
    })?;
    Ok(Value::Null)
}

/// The rasterizer clamps coordinates to this before it builds edges (`vector::raster`).
const RASTER_COORD_LIMIT: f64 = 1e15;

/// The points as the rasterizer sees them, clamped to its coordinate limit.
fn clamped(pts: &[(f64, f64)]) -> Vec<(f64, f64)> {
    pts.iter().map(|p| (p.0.clamp(-RASTER_COORD_LIMIT, RASTER_COORD_LIMIT), p.1.clamp(-RASTER_COORD_LIMIT, RASTER_COORD_LIMIT))).collect()
}

/// `a + b` as an unevaluated sum of two floats that is exact.
fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let v = s - a;
    (s, (a - (s - v)) + (b - v))
}

/// `a * b` as an unevaluated sum of two floats that is exact.
fn two_product(a: f64, b: f64) -> (f64, f64) {
    let p = a * b;
    (p, a.mul_add(b, -p))
}

/// The exact sum of `terms`, as non-overlapping parts with the largest last.
fn exact_sum(terms: &[f64]) -> Vec<f64> {
    let mut parts: Vec<f64> = Vec::new();
    for &t in terms {
        let mut carry = t;
        let mut next = Vec::with_capacity(parts.len() + 1);
        for &part in &parts {
            let (s, e) = two_sum(carry, part);
            carry = s;
            if e != 0.0 {
                next.push(e);
            }
        }
        next.push(carry);
        parts = next;
    }
    parts
}

/// The cross product (b - o) x (c - o), computed without rounding, so a small offset between big
/// coordinates is not lost. It comes back as its parts, whose sum is the value.
fn exact_cross(o: (f64, f64), b: (f64, f64), c: (f64, f64)) -> Vec<f64> {
    // Each coordinate difference as an exact pair, since it can round when the coordinates are far apart.
    let diff = |p: f64, q: f64| {
        let (s, e) = two_sum(p, -q);
        [s, e]
    };
    let (bx, by, cx, cy) = (diff(b.0, o.0), diff(b.1, o.1), diff(c.0, o.0), diff(c.1, o.1));
    let mut terms = Vec::with_capacity(16);
    for (sign, u, v) in [(1.0, bx, cy), (-1.0, by, cx)] {
        for p in u {
            for q in v {
                let (hi, lo) = two_product(p, q);
                terms.extend([sign * hi, sign * lo]);
            }
        }
    }
    exact_sum(&terms)
}

/// Whether all the points lie on one line (or are one point), so they enclose nothing. A point
/// within a millionth of a pixel of the line through the two farthest apart counts as on it.
fn is_straight(pts: &[(f64, f64)]) -> bool {
    let pts = clamped(pts);
    let Some(&o) = pts.first() else { return true };
    let offset = |p: &(f64, f64)| (p.0 - o.0, p.1 - o.1);
    let Some(&far) = pts.iter().max_by(|a, b| {
        let (da, db) = (offset(a), offset(b));
        da.0.hypot(da.1).total_cmp(&db.0.hypot(db.1))
    }) else {
        return true;
    };
    let (dx, dy) = offset(&far);
    let len = dx.hypot(dy);
    // The cross product is the distance from the line times its length.
    len <= 0.0 || pts.iter().all(|&p| exact_cross(o, far, p).iter().sum::<f64>().abs() <= 1e-6 * len)
}

/// Whether the segment `a`-`b` passes through the inside of `area` (touching its border does not count).
fn segment_enters(a: (f64, f64), b: (f64, f64), area: Rect) -> bool {
    // The parameters t at which the segment is inside one axis' open range, as (low, high).
    let span = |p: f64, d: f64, lo: f64, hi: f64| -> Option<(f64, f64)> {
        if d == 0.0 {
            return (lo < p && p < hi).then_some((f64::NEG_INFINITY, f64::INFINITY));
        }
        let (t0, t1) = ((lo - p) / d, (hi - p) / d);
        Some((t0.min(t1), t0.max(t1)))
    };
    let (Some(sx), Some(sy)) = (span(a.0, b.0 - a.0, f64::from(area.x0), f64::from(area.x1)), span(a.1, b.1 - a.1, f64::from(area.y0), f64::from(area.y1)))
    else {
        return false;
    };
    let (low, high) = (sx.0.max(sy.0), sx.1.min(sy.1));
    // The open range (low, high) has to meet the segment's t in [0, 1].
    low < high && low < 1.0 && high > 0.0
}

/// Whether the closed outline through `pts` is clear of `area`: no edge (the closing one included)
/// enters it and it does not surround it, so the fill leaves it untouched. Touching the border of
/// `area` counts as clear; a point that is not a number does not.
fn is_beside(pts: &[(f64, f64)], area: Rect) -> bool {
    if pts.iter().any(|p| !(p.0.is_finite() && p.1.is_finite())) {
        return false;
    }
    let pts = clamped(pts);
    let edges = || pts.iter().zip(pts.iter().cycle().skip(1)).map(|(&a, &b)| (a, b));
    if edges().any(|(a, b)| segment_enters(a, b, area)) {
        return false;
    }
    // No edge crosses the inside of `area`, so the whole of it is in or out of the outline: test its centre.
    let (cx, cy) = ((f64::from(area.x0) + f64::from(area.x1)) / 2.0, (f64::from(area.y0) + f64::from(area.y1)) / 2.0);
    let winding: i32 = edges()
        .map(|(a, b)| {
            let side = (b.0 - a.0) * (cy - a.1) - (b.1 - a.1) * (cx - a.0);
            match (a.1 <= cy, b.1 <= cy) {
                (true, false) if side > 0.0 => 1,
                (false, true) if side < 0.0 => -1,
                _ => 0,
            }
        })
        .sum();
    winding == 0
}

/// The colour table an Indexed Color document's pixels must stay inside, if it has one.
fn indexed_table(doc: &Document) -> Option<ColorTable> {
    doc.color_table.clone().filter(|t| doc.mode == ColorMode::Indexed && !t.colors.is_empty())
}

/// Whether `path.fill` blends as Edit › Fill's Preserve Transparency on layer `id` (#29234). The Background and
/// a Bitmap document have no alpha to keep and Lock Transparent Pixels keeps it already, so they fill as without the
/// option. Otherwise the modes Edit › Fill refuses are refused here too.
fn keeps_alpha(s: &Session, p: &Value, id: LayerId, mode: BlendMode) -> Result<bool> {
    let asked = match p.get("preserveTransparency") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("path.fill", "`preserveTransparency` must be true or false"))?,
    };
    let applies = |doc: &Document| doc.mode != ColorMode::Bitmap && !doc.is_background(id) && !doc.effective_locks(id).transparency;
    let Some(st) = s.active().filter(|st| asked && applies(&st.doc)) else { return Ok(false) };
    crate::pixel_fill::check_mode_available("path.fill", &st.doc, mode)?;
    Ok(true)
}

/// The colour as Edit › Fill takes it: the document's own grey in Grayscale, the picked `inks` in CMYK.
fn edit_fill_source(s: &Session, color: [f32; 4], inks: Option<[f32; 4]>) -> Source<'static> {
    let rgba = crate::color_cmds::swatch_in_doc(s, color);
    match inks {
        Some(cmyk) if rgba[3] >= 1.0 => Source::Cmyk { rgba, cmyk },
        _ => Source::Color(rgba),
    }
}

/// Blends `source` over the path's `coverage` as Edit › Fill does: with `keep_alpha` (Preserve Transparency or locked
/// transparency) each pixel keeps its alpha. In an Indexed Color document (`table`) the colour is a table entry, and
/// a pixel is filled or left, never mixed.
fn fill_keeping_alpha(
    surf: &mut Surface,
    area: Rect,
    coverage: &[f32],
    source: &Source,
    (mode, opacity): (BlendMode, f32),
    (keep_alpha, table): (bool, Option<&ColorTable>),
) -> Result<()> {
    let threshold = table.is_some() && mode != BlendMode::Dissolve;
    let opacity = match threshold {
        true if opacity >= 0.5 => 1.0,
        true => 0.0,
        false => opacity,
    };
    let stored = match (table, source) {
        (Some(table), Source::Color(rgba) | Source::Cmyk { rgba, .. }) => Some(Source::Color(table_color(table, *rgba))),
        _ => lab8_source(surf, source, mode, opacity),
    };
    let source = stored.as_ref().unwrap_or(source);
    let in_table = table.map(|table| (table, surf.clone()));
    let blend = Blend { mode, opacity, keep_alpha, restore: false, threshold, mask_target: false, opacity_steps: false };
    blend_into(surf, area, source, Some(&sel::mask_to_surface(coverage, area)), blend)?;
    if let Some((table, before)) = in_table {
        keep_in_color_table(table, &before, surf, area, keep_alpha);
    }
    surf.prune();
    Ok(())
}

/// What `path.fill` puts into the path.
enum FillContents {
    /// A colour, and the same one as Edit › Fill takes it.
    Color([f32; 4], Source<'static>),
    /// The Foreground or Background Color with the CMYK inks it was picked with, in a CMYK document.
    Inks(Source<'static>),
    /// The layer as it is in this history state or snapshot.
    History(std::sync::Arc<Document>),
}

/// The `contents` param of `path.fill` (#29204), with the names Edit › Fill uses. Without it, `color`.
fn fill_contents(s: &Session, p: &Value, mode: BlendMode) -> Result<FillContents> {
    let refused = |why: String| bad("path.fill", why);
    let contents = match p.get("contents") {
        None | Some(Value::Null) => "color",
        Some(v) => v.as_str().ok_or_else(|| refused(format!("`contents` must be a string, not {v}")))?,
    };
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let swatch = |role, color| match edit_fill_source(s, color, s.tools.picked_role_cmyk(role)) {
        inks @ Source::Cmyk { .. } if st.doc.mode == ColorMode::Cmyk => FillContents::Inks(inks),
        source => FillContents::Color(color, source),
    };
    let gray = |v| Ok(FillContents::Color([v, v, v, 1.0], Source::Color([v, v, v, 1.0])));
    match contents.to_ascii_lowercase().as_str() {
        "foreground" => Ok(swatch(0, s.tools.foreground)),
        "background" => Ok(swatch(1, s.tools.background)),
        "color" => Ok(match p.get("color").and_then(color) {
            Some(c) => {
                let [r, g, b, ..] = c.to_rgb();
                let rgba = [r, g, b, c.alpha];
                FillContents::Color(rgba, edit_fill_source(s, rgba, s.tools.matching_cmyk([r, g, b])))
            }
            None => FillContents::Color(s.tools.foreground, edit_fill_source(s, s.tools.foreground, s.tools.picked_role_cmyk(0))),
        }),
        "history" => fill_history(st, p, mode).map(FillContents::History),
        "black" => gray(0.0),
        "gray" if st.doc.mode == ColorMode::Bitmap => Err(refused("50% Gray is not available in Bitmap documents".into())),
        "gray" => gray(128.0 / 255.0),
        "white" => gray(1.0),
        _ => Err(refused(format!("unknown contents `{contents}` (foreground|background|color|history|black|gray|white)"))),
    }
}

/// The document Fill Path's History takes its pixels from, refused where Edit › Fill refuses it.
fn fill_history(st: &crate::DocState, p: &Value, mode: BlendMode) -> Result<std::sync::Arc<Document>> {
    if matches!(st.doc.mode, ColorMode::Indexed | ColorMode::Bitmap) {
        return Err(bad("path.fill", "History is not available in Indexed Color and Bitmap documents"));
    }
    if st.doc.is_multichannel_inks_only() {
        return Err(EngineError::Other("Fill Path with History needs a layer, and this Multichannel document's image is in its channels".into()));
    }
    crate::pixel_fill::check_mode_available("path.fill", &st.doc, mode)?;
    let source = history_source::paint_source(st, p, "path.fill")?;
    if !history_source::same_mode_and_depth(st, &source) {
        return Err(EngineError::Other(
            "Fill Path with History needs a source of the document's colour mode and bit depth: set a matching source in the History panel".into(),
        ));
    }
    Ok(source)
}

/// Layer `id` in `source`. A layer that state lacks counts as transparent there, the Background as white, as in Edit › Fill.
fn history_pixels(source: &Document, id: LayerId, background: bool) -> Result<Source<'_>> {
    match source.layer(id) {
        Some(layer) => layer.surface().map(Source::Surface).ok_or_else(|| EngineError::Other("the layer had no pixels in that history state".into())),
        None => Ok(Source::Color(if background { [1.0; 4] } else { [0.0; 4] })),
    }
}

/// How [`paint_coverage`] blends: the opacity and blend mode, whether the alpha is locked, and whether the document is Bitmap.
#[derive(Clone, Copy)]
struct CoverageBlend {
    opacity: f32,
    mode: BlendMode,
    lock_alpha: bool,
    bitmap: bool,
}

/// Composites `src` × coverage onto a surface over `area` (any pixel format). With `bitmap` (a Bitmap document) Dissolve
/// is resolved per pixel, as Edit > Fill does: the pixel is painted whole or left, with `src` alpha × coverage × opacity
/// as the odds. Every pixel that is painted is then snapped to black or white; the others are left as they are.
fn paint_coverage(surf: &mut photocraft_raster::Surface, area: Rect, cov: &[f32], src: [f32; 4], blend: CoverageBlend) {
    let CoverageBlend { opacity, mode, lock_alpha, bitmap } = blend;
    let fmt = surf.format();
    let ch = fmt.channels();
    let width = area.width().max(1) as usize;
    let mut vals = surf.read_region(area);
    for (i, (px, c)) in vals.chunks_exact_mut(ch).zip(cov).enumerate() {
        if *c <= 0.0 {
            continue;
        }
        let (mut alpha, mut opacity, mut mode) = (src[3] * c, opacity, mode);
        if bitmap && mode == BlendMode::Dissolve {
            let (x, y) = (area.x0 + (i % width) as i32, area.y0 + (i / width) as i32);
            if !photocraft_color::dissolve_paints(x, y, alpha * opacity) {
                continue;
            }
            (alpha, opacity, mode) = (1.0, 1.0, BlendMode::Normal);
        }
        if bitmap && alpha * opacity <= 0.0 {
            continue;
        }
        let dst = photocraft_raster::to_rgba(&fmt, px);
        let mut out = photocraft_compose::psblend::composite(mode, dst, [src[0], src[1], src[2], alpha], opacity);
        if lock_alpha {
            out[3] = dst[3];
        }
        photocraft_raster::from_rgba_into(&fmt, out, px);
        if bitmap {
            px[0] = if px[0] >= 0.5 { 1.0 } else { 0.0 };
        }
    }
    surf.write_region(area, &vals);
    surf.prune();
}

/// Stroke Path's brush-based tools besides the Brush, Pencil and Eraser it renders itself: each
/// paints the path with its own `paint.*` command (Photoshop's Stroke Path dialog Tool list).
pub const STROKE_PATH_TOOLS: &[(&str, &str)] = &[
    ("backgroundEraser", "paint.backgroundEraser"),
    ("cloneStamp", "paint.cloneStamp"),
    ("patternStamp", "paint.patternStamp"),
    ("healingBrush", "paint.healingBrush"),
    ("spotHealingBrush", "paint.spotHealing"),
    ("historyBrush", "paint.historyBrush"),
    ("blur", "paint.blur"),
    ("sharpen", "paint.sharpen"),
    ("smudge", "paint.smudge"),
    ("dodge", "paint.dodge"),
    ("burn", "paint.burn"),
    ("sponge", "paint.sponge"),
    ("colorReplacement", "paint.colorReplacement"),
    ("mixerBrush", "paint.mixerBrush"),
];

/// At most this many points per subpath when Simulate Pressure resamples it.
const MAX_PRESSURE_POINTS: f64 = 200_000.0;

/// The stroke points along one flattened subpath. With `simulate` (Stroke Path's Simulate
/// Pressure) the subpath is resampled about every pixel and the pressure rises in a straight line from
/// 0 at its start to full at half its length and falls back to 0 at its end the same way, so a brush
/// whose size or opacity follows pen pressure tapers at both ends. Otherwise every point has full
/// pressure.
fn stroke_points(pts: &[(f64, f64)], closed: bool, simulate: bool) -> Vec<photocraft_paint::StrokePoint> {
    use photocraft_paint::StrokePoint;
    let mut line = pts.to_vec();
    if closed && let Some(&first) = pts.first() {
        line.push(first);
    }
    let full = |line: Vec<(f64, f64)>| line.into_iter().map(|(x, y)| StrokePoint::new(x, y, 1.0)).collect();
    if !simulate {
        return full(line);
    }
    let seg = |a: &(f64, f64), b: &(f64, f64)| (b.0 - a.0).hypot(b.1 - a.1);
    let total: f64 = line.iter().zip(line.iter().skip(1)).map(|(a, b)| seg(a, b)).sum();
    if !(total.is_finite() && total > 0.0) {
        return full(line);
    }
    let step = (total / MAX_PRESSURE_POINTS).max(1.0);
    let pressure = |d: f64| (2.0 * d.min(total - d) / total).clamp(0.0, 1.0) as f32;
    let mut out = Vec::new();
    let mut walked = 0.0;
    for (a, b) in line.iter().zip(line.iter().skip(1)) {
        let len = seg(a, b);
        let n = (len / step).ceil().clamp(1.0, MAX_PRESSURE_POINTS) as usize;
        for i in 0..n {
            let t = i as f64 / n as f64;
            out.push(StrokePoint::new(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, pressure(walked + len * t)));
        }
        walked += len;
    }
    if let Some(&(x, y)) = line.last() {
        out.push(StrokePoint::new(x, y, 0.0));
    }
    out
}

/// Stroke Path with a tool that has its own `paint.*` command: the command runs once per subpath,
/// with the caller's params (size, opacity, the tool's options) and the path's points, all in one
/// history step. Only `path.stroke` itself is journalled, so a recorded action replays it once.
fn stroke_with_command(s: &mut Session, p: &Value, cmd: &str, lines: &[vector::Polyline], simulate: bool) -> Result<Value> {
    let mut params = p.as_object().cloned().unwrap_or_default();
    for k in ["name", "subpaths", "tool", "simulatePressure", "coalesce"] {
        params.remove(k);
    }
    // The path is the exact geometry, as in `path_stroke`: with the tool's Smoothing on, the stroke trails behind the
    // path and stops before its end (#29314). This switches it off for these strokes only.
    params.insert("smoothing".into(), Value::Bool(false));
    let journal = s.journal.len();
    let before = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let r = crate::analysis_cmds::compound(s, "Stroke Path", |s| {
        // The stroke follows the path alone: Paint Symmetry must not mirror it.
        let symmetry = s.active_mut().and_then(|st| st.symmetry.take());
        for pl in lines {
            let pts = stroke_points(&pl.pts, pl.closed, simulate);
            if pts.is_empty() {
                continue;
            }
            let mut call = params.clone();
            call.insert("points".into(), Value::Array(pts.iter().map(|q| json!([q.x, q.y, q.pressure])).collect()));
            s.execute(cmd, Value::Object(call))?;
        }
        if let Some(st) = s.active_mut() {
            st.symmetry = symmetry;
        }
        Ok(())
    });
    s.journal.truncate(journal);
    r?;
    // One subpath keeps its command's damage; several are one span, which `Session::dispatch`
    // reports. The result says what changed either way.
    let dmg = s.active().and_then(|st| crate::layer_multi_cmds::step_damage(&before, &st.doc).or(Some(st.doc.bounds()))).unwrap_or(Rect::EMPTY);
    Ok(json!({ "damage": [dmg.x0, dmg.y0, dmg.width(), dmg.height()] }))
}

/// Why Stroke Path refuses `p`'s tool in the active document, if it does (#29339): some tools' own commands paint in
/// modes where Stroke Path refuses them, and mouse strokes share those commands. A mask, alpha channel or colour
/// channel target (explicit, or the one selected in the Channels panel) is left to the command.
fn stroke_tool_refusal(s: &Session, p: &Value) -> Option<String> {
    use photocraft_color::{ColorMode, SampleType};
    let tool = p.get("tool").and_then(Value::as_str).unwrap_or("brush");
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return None;
    }
    // A colour target the command would paint on, or one that is invalid, is the command's to judge. An object
    // target that names no channel (`{}`) paints layer pixels, so it is refused like a missing one.
    if crate::color_channels::target(s, p).map_or(true, |c| c.is_some()) {
        return None;
    }
    let name = match tool {
        "healingBrush" => "healing brush",
        "spotHealingBrush" => "spot healing brush",
        "dodge" => "dodge tool",
        "burn" => "burn tool",
        "sponge" => "sponge tool",
        _ => return None,
    };
    let why = s.active().and_then(|st| match (st.doc.mode, st.doc.depth, tool) {
        (ColorMode::Rgb, SampleType::F32, "spotHealingBrush" | "dodge" | "burn" | "sponge") => {
            Some("it does not work with 32 bit per channel images (convert image to 8 or 16 bit per channel to edit).")
        }
        (ColorMode::Bitmap, _, "healingBrush" | "spotHealingBrush") => Some("it does not work with Bitmap images (convert image to Grayscale mode to edit)."),
        _ => None,
    })?;
    Some(format!("Could not use the {name} because {why}"))
}

/// The `admit` hook for `path.stroke`: the refusal of [`stroke_tool_refusal`] comes before a floating selection
/// drops, so a refused stroke leaves the piece floating and adds no History step. It judges the target the command
/// runs with (the Channels panel's target filled in), and leaves an unknown path to `path_stroke`.
pub(crate) fn admit_stroke_tool(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id != "path.stroke" || resolve_path_for(s, p).is_err() {
        return Ok(());
    }
    let run = crate::channel_cmds::inject_target(s, id, crate::commands::inject_kind(id, p.clone()));
    match stroke_tool_refusal(s, &run) {
        Some(why) => Err(EngineError::Other(why)),
        None => Ok(()),
    }
}

/// Whether Stroke Path with `p` paints the layer mask (#29317): it is the target, on a pixel or an
/// adjustment layer. Other layers' masks were not measured and keep the path below.
fn strokes_layer_mask(s: &Session, p: &Value) -> Result<bool> {
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Mask {
        return Ok(false);
    }
    let id = layer_id(s, p)?;
    let content = s.active().and_then(|st| st.doc.layer(id)).map(|l| &l.content);
    Ok(matches!(content, Some(LayerContent::Raster(_) | LayerContent::Adjustment(_))))
}

/// Stroke Path's Brush, Pencil or Eraser on the layer mask: the tool's own command paints it, so
/// the mask takes the same grey as from a stroke drawn by hand.
fn stroke_mask(s: &mut Session, p: &Value, tool: &str, lines: &[vector::Polyline], simulate: bool) -> Result<Value> {
    let mut params = p.clone();
    // Smoothing (a hand-drawing aid) would cut the path's corners, and `fill` would paint inside the outline.
    params["smoothing"] = json!(false);
    params["fill"] = json!(false);
    params["erase"] = json!(tool == "eraser");
    if let Some(percent) = f64p(p, "opacity") {
        params["opacity"] = json!(percent / 100.0);
    }
    let cmd = if tool == "pencil" { "paint.pencil" } else { "paint.stroke" };
    stroke_with_command(s, &params, cmd, lines, simulate)
}

/// Whether `sub` is open and every segment is straight (both handles retracted): the only paths whose Pencil edge was
/// measured (#27179).
fn is_open_straight(sub: &Subpath) -> bool {
    !sub.closed && sub.segments().iter().all(|[a, c1, c2, b]| c1 == a && c2 == b)
}

pub(super) fn path_stroke(s: &mut Session, p: &Value) -> Result<Value> {
    let path = chosen_subpaths(resolve_path_for(s, p)?, p, "path.stroke")?;
    let tool = p.get("tool").and_then(Value::as_str).unwrap_or("brush");
    let simulate = match p.get("simulatePressure") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("path.stroke", "`simulatePressure` must be true or false"))?,
    };
    if let Some(&(_, cmd)) = STROKE_PATH_TOOLS.iter().find(|(t, _)| *t == tool) {
        if let Some(why) = stroke_tool_refusal(s, p) {
            return Err(EngineError::Other(why));
        }
        let lines = vector::flatten_path(&path, 0.1);
        return stroke_with_command(s, p, cmd, &lines, simulate);
    }
    let base = (*s.tools.brush).clone();
    let fg = s.tools.foreground;
    let mut brush = photocraft_paint::BrushSettings {
        size: f64p(p, "size").map_or(base.size, |v| v as f32),
        hardness: f64p(p, "hardness").map_or(base.hardness, |v| v as f32),
        opacity: f64p(p, "opacity").map_or(base.opacity, |v| (v / 100.0) as f32),
        color: p.get("color").and_then(color).map_or(fg, |c| {
            let v = c.to_rgb();
            [v[0], v[1], v[2], c.alpha]
        }),
        erase: tool == "eraser",
        ..base
    };
    // The path is the exact geometry: stroke smoothing (a hand-drawing aid) would cut its corners.
    brush.smoothing.enabled = false;
    brush.smoothing.amount = 0.0;
    let mut hard_tip = false;
    match tool {
        "pencil" => {
            brush.hardness = 1.0;
            // The Pencil tool's tip (no partly covered pixel, at full flow, #27179) is made per subpath below, only
            // for the open straight ones that were measured; simulated pressure, curved and closed subpaths keep
            // their earlier edge.
            hard_tip = !simulate;
        }
        "brush" | "eraser" => {}
        o => {
            let tools: Vec<&str> = ["brush", "pencil", "eraser"].into_iter().chain(STROKE_PATH_TOOLS.iter().map(|(t, _)| *t)).collect();
            return Err(bad("path.stroke", format!("unknown tool `{o}` ({})", tools.join("|"))));
        }
    }
    crate::brush_defs::validate_brush(&brush, "path.stroke")?;
    let lines = vector::flatten_path(&path, 0.1);
    if strokes_layer_mask(s, p)? {
        return stroke_mask(s, p, tool, &lines, simulate);
    }
    let id = layer_id(s, p)?;
    let bg = s.tools.background;
    let channels = crate::color_channels::target(s, p)?.is_some();
    let dmg = s.edit("Stroke Path", |doc, _| {
        let sel = doc.selection.clone();
        let locks = doc.effective_locks(id);
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        // Pixel and full locks (the layer's own or a parent group's) refuse the stroke, as Fill Path does (#2388).
        if locks.pixels || locks.all {
            return Err(EngineError::Other(format!("Could not complete your request because the layer \"{}\" is locked", l.name)));
        }
        let lock = locks.transparency;
        let surf = l.surface_mut().ok_or_else(|| EngineError::Other("Stroke Path needs a pixel layer".into()))?;
        let mut brush = brush.clone();
        if brush.erase && (lock || channels) {
            // Locked transparency (e.g. the Background): the Eraser paints the background colour (#76).
            brush.erase = false;
            brush.color = bg;
        }
        let mut dmg = Rect::EMPTY;
        // `lines` hold the flattened subpaths of `path`, one each and in its order.
        for (i, pl) in lines.iter().enumerate() {
            let pts = stroke_points(&pl.pts, pl.closed, simulate);
            if pts.is_empty() {
                continue;
            }
            let mut brush = brush.clone();
            if hard_tip && path.subpaths.get(i).is_some_and(is_open_straight) {
                brush.aliased = true;
                brush.flow = 1.0;
                brush.transfer.flow = photocraft_paint::brush::Dynamic::default();
            }
            let r = photocraft_paint::apply_stroke(surf, &photocraft_paint::Stroke { brush, points: pts }, sel.as_ref(), lock);
            dmg = if dmg.is_empty() { r } else { dmg.union(&r) };
        }
        Ok(dmg)
    })?;
    Ok(json!({ "damage": [dmg.x0, dmg.y0, dmg.width(), dmg.height()] }))
}

// ---------------------------------------------------------------------------
// Edge-path detection (`path.detectEdge`, `path.traceEdge`)
// ---------------------------------------------------------------------------

const DEFAULT_EDGE_DETAIL: f32 = 50.0;
const DEFAULT_EDGE_TOLERANCE: f64 = 8.0;
const DEFAULT_EDGE_CURVE_TOLERANCE: f64 = 0.75;
const HUGE_EDGE_MAX_SIDE: u32 = 2048;
const PROXY_EDGE_AREA_LIMIT: u64 = 16 * 1024 * 1024;

struct EdgeCmdParams {
    point: Point,
    edge: photocraft_algo::edge_path::EdgePathParams,
    curve_tolerance: f64,
    op: PathOp,
}

fn parse_edge_params(p: &Value, cmd: &str, allow_op: bool) -> Result<EdgeCmdParams> {
    let point = if let Some(v) = p.get("point") {
        super::params::pt(v).ok_or_else(|| bad(cmd, "`point` must be [x, y] or {\"x\": n, \"y\": n}"))?
    } else if p.get("x").is_some() || p.get("y").is_some() {
        let x = p.get("x").and_then(Value::as_f64).ok_or_else(|| bad(cmd, "`x` must be a finite number"))?;
        let y = p.get("y").and_then(Value::as_f64).ok_or_else(|| bad(cmd, "`y` must be a finite number"))?;
        Point::new(x, y)
    } else {
        return Err(bad(cmd, "missing `point`"));
    };
    if !point.x.is_finite() || !point.y.is_finite() {
        return Err(bad(cmd, "`point` coordinates must be finite"));
    }

    let detail = match p.get("detail") {
        None | Some(Value::Null) => DEFAULT_EDGE_DETAIL,
        Some(v) => {
            let d = v.as_f64().ok_or_else(|| bad(cmd, "`detail` must be a number in 1..=100"))?;
            if !d.is_finite() || !(1.0..=100.0).contains(&d) {
                return Err(bad(cmd, "`detail` must be in 1..=100"));
            }
            d as f32
        }
    };

    let tracing = match p.get("tracing") {
        None | Some(Value::Null) => photocraft_algo::edge_path::TracingSetting::Normal,
        Some(v) => {
            let s = v.as_str().ok_or_else(|| bad(cmd, "`tracing` must be \"detailed\", \"normal\" or \"simplified\""))?;
            photocraft_algo::edge_path::TracingSetting::parse(s)
                .ok_or_else(|| bad(cmd, format!("unknown `tracing` setting `{s}` (expected \"detailed\", \"normal\" or \"simplified\")")))?
        }
    };

    let tolerance = match p.get("tolerance") {
        None | Some(Value::Null) => DEFAULT_EDGE_TOLERANCE,
        Some(v) => {
            let t = v.as_f64().ok_or_else(|| bad(cmd, "`tolerance` must be a number in 0.5..=100"))?;
            if !t.is_finite() || !(0.5..=100.0).contains(&t) {
                return Err(bad(cmd, "`tolerance` must be in 0.5..=100"));
            }
            t
        }
    };

    let curve_tolerance = match p.get("curveTolerance") {
        None | Some(Value::Null) => DEFAULT_EDGE_CURVE_TOLERANCE,
        Some(v) => {
            let t = v.as_f64().ok_or_else(|| bad(cmd, "`curveTolerance` must be a number in 0.1..=10"))?;
            if !t.is_finite() || !(0.1..=10.0).contains(&t) {
                return Err(bad(cmd, "`curveTolerance` must be in 0.1..=10"));
            }
            t
        }
    };

    let op = if allow_op {
        match p.get("op") {
            None | Some(Value::Null) => PathOp::Combine,
            Some(v) => {
                let o = v.as_str().ok_or_else(|| bad(cmd, "`op` must be a path operation string"))?;
                op_from(o).ok_or_else(|| bad(cmd, format!("unknown op `{o}`")))?
            }
        }
    } else {
        PathOp::Combine
    };

    Ok(EdgeCmdParams { point, edge: photocraft_algo::edge_path::EdgePathParams { detail, tracing, tolerance }, curve_tolerance, op })
}

/// Source pixel span `[s0, s1)` averaged into reduced output pixel `t` by
/// `photocraft_compose::render_reduced` (`Cells::Fit`).
fn fit_bin(t: u64, src: u64, out: u64) -> (u64, u64) {
    let s0 = t.saturating_mul(src) / out;
    let s1 = (t.saturating_add(1).saturating_mul(src) / out).max(s0.saturating_add(1)).min(src);
    (s0, s1)
}

/// Maps a continuous reduced-buffer coordinate `v` back into source pixel-index coordinates
/// using `render_reduced`'s exact integer pixel bins.
fn fit_buf_to_src(v: f64, src: u32, out: u32) -> f64 {
    let (src64, out64) = (u64::from(src.max(1)), u64::from(out.max(1)));
    let cell_f = (v + 0.5).floor();
    let t = if cell_f <= 0.0 {
        0
    } else if cell_f >= (out64 - 1) as f64 {
        out64 - 1
    } else {
        cell_f as u64
    };
    let (s0, s1) = fit_bin(t, src64, out64);
    let u = (v + 0.5) - t as f64;
    (s0 as f64 - 0.5) + u * (s1 - s0) as f64
}

/// Inverse of [`fit_buf_to_src`]: maps a continuous source pixel-index coordinate `d` into
/// reduced-buffer coordinates using `render_reduced`'s exact integer pixel bins.
fn fit_src_to_buf(d: f64, src: u32, out: u32) -> f64 {
    let (src64, out64) = (u64::from(src.max(1)), u64::from(out.max(1)));
    let idx_f = (d + 0.5).floor();
    let ix = if idx_f <= 0.0 {
        0
    } else if idx_f >= (src64 - 1) as f64 {
        src64 - 1
    } else {
        idx_f as u64
    };
    let t = (ix.saturating_add(1).saturating_mul(out64).saturating_sub(1) / src64).min(out64 - 1);
    let (s0, s1) = fit_bin(t, src64, out64);
    let u = (d - (s0 as f64 - 0.5)) / (s1 - s0).max(1) as f64;
    t as f64 - 0.5 + u
}

#[derive(Clone, Copy)]
pub(super) enum ReducedCoordMap {
    FullRes,
    Averaged {
        src_w: u32,
        src_h: u32,
        buf_w: u32,
        buf_h: u32,
    },
    ProxyAveraged {
        proxy_factor: f64,
        proxy_w: u32,
        proxy_h: u32,
        buf_w: u32,
        buf_h: u32,
    },
    /// `render_sampled_by` of a window whose top-left document pixel is `(origin_x, origin_y)`:
    /// output pixel `t` is the document pixel `origin + t * factor`.
    Sampled {
        factor: f64,
        origin_x: f64,
        origin_y: f64,
    },
}

impl ReducedCoordMap {
    pub(super) fn doc_to_buf(self, p: Point) -> [f64; 2] {
        match self {
            Self::FullRes => [p.x, p.y],
            Self::Averaged { src_w, src_h, buf_w, buf_h } => [fit_src_to_buf(p.x, src_w, buf_w), fit_src_to_buf(p.y, src_h, buf_h)],
            Self::ProxyAveraged { proxy_factor, proxy_w, proxy_h, buf_w, buf_h } => {
                [fit_src_to_buf(p.x / proxy_factor, proxy_w, buf_w), fit_src_to_buf(p.y / proxy_factor, proxy_h, buf_h)]
            }
            Self::Sampled { factor, origin_x, origin_y } => [(p.x - origin_x) / factor, (p.y - origin_y) / factor],
        }
    }

    pub(super) fn buf_to_doc(self, p: [f64; 2]) -> [f64; 2] {
        match self {
            Self::FullRes => p,
            Self::Averaged { src_w, src_h, buf_w, buf_h } => [fit_buf_to_src(p[0], src_w, buf_w), fit_buf_to_src(p[1], src_h, buf_h)],
            Self::ProxyAveraged { proxy_factor, proxy_w, proxy_h, buf_w, buf_h } => {
                [fit_buf_to_src(p[0], proxy_w, buf_w) * proxy_factor, fit_buf_to_src(p[1], proxy_h, buf_h) * proxy_factor]
            }
            Self::Sampled { factor, origin_x, origin_y } => [p[0] * factor + origin_x, p[1] * factor + origin_y],
        }
    }

    fn coarse_tolerance(self, doc_tolerance: f64) -> f64 {
        match self {
            Self::FullRes => doc_tolerance,
            Self::Averaged { src_w, src_h, buf_w, buf_h } => {
                let min_scale = (f64::from(src_w) / f64::from(buf_w.max(1))).min(f64::from(src_h) / f64::from(buf_h.max(1)));
                (doc_tolerance / min_scale + 1.0).max(2.0)
            }
            Self::ProxyAveraged { proxy_factor, proxy_w, proxy_h, buf_w, buf_h } => {
                let min_scale = proxy_factor * (f64::from(proxy_w) / f64::from(buf_w.max(1))).min(f64::from(proxy_h) / f64::from(buf_h.max(1)));
                (doc_tolerance / min_scale + 1.0).max(2.0)
            }
            Self::Sampled { factor, .. } => (doc_tolerance / factor + 1.0).max(2.0),
        }
    }

    /// Maximum single-step quantization offset (in document pixels) introduced by this reduction.
    fn quantization_bound(self) -> f64 {
        match self {
            Self::FullRes => 0.0,
            Self::Averaged { src_w, src_h, buf_w, buf_h } => (f64::from(src_w) / f64::from(buf_w.max(1))).max(f64::from(src_h) / f64::from(buf_h.max(1))),
            Self::ProxyAveraged { proxy_factor, proxy_w, proxy_h, buf_w, buf_h } => {
                proxy_factor * (f64::from(proxy_w) / f64::from(buf_w.max(1))).max(f64::from(proxy_h) / f64::from(buf_h.max(1)))
            }
            Self::Sampled { factor, .. } => factor,
        }
    }
}

/// Verified full-resolution source edge inside a small window around the requested query point.
struct LocalSourceEdge {
    nearest_point: Point,
    local_rect: Rect,
    local_points: Vec<[f64; 2]>,
    closed: bool,
    /// True when the full-resolution trace is a complete closed loop strictly inside `local_rect`
    /// (unaffected by any clipped window border), so it can be fitted directly at full resolution.
    complete_in_window: bool,
    /// Full-resolution edge pixels in `local_rect` that do not lie on `local_points`.
    other_edge_points: Vec<[f64; 2]>,
}

impl LocalSourceEdge {
    /// Returns `true` when `trace` (in reduced-buffer coordinates) corresponds to this locally
    /// verified full-resolution edge rather than a different nearby edge.
    fn matches_reduced_trace(&self, trace: &photocraft_algo::edge_path::EdgeTrace, coord_map: ReducedCoordMap, buf_w: u32, buf_h: u32) -> bool {
        let doc_points: Vec<[f64; 2]> = trace.points.iter().map(|&pt| coord_map.buf_to_doc(pt)).collect();
        let max_quant_err = coord_map.quantization_bound() + 0.5;
        let max_quant_err_sq = max_quant_err * max_quant_err;

        // 1. The reduced trace must pass within the reduction's quantization bound of the refined
        // full-resolution edge point (without widening by the snap tolerance).
        let (nearest_on_reduced, dist_sq) = closest_point_on_polyline(self.nearest_point, &doc_points, trace.closed);
        if dist_sq > max_quant_err_sq {
            return false;
        }

        // 2. Most of the full-resolution local trace lying inside the reduced buffer's interior
        // (excluding the 1-pixel border where the detector cannot emit edges) must stay within
        // the quantization bound of the reduced trace. This rejects crossing or perpendicular edges.
        let [ix0, iy0] = coord_map.buf_to_doc([1.0, 1.0]);
        let [ix1, iy1] = coord_map.buf_to_doc([f64::from(buf_w.saturating_sub(2)), f64::from(buf_h.saturating_sub(2))]);
        let mut interior_total = 0usize;
        let mut interior_matched = 0usize;
        for &[x, y] in &self.local_points {
            if x >= ix0 && x <= ix1 && y >= iy0 && y <= iy1 {
                interior_total += 1;
                if point_to_polyline_dist_sq(Point::new(x, y), &doc_points, trace.closed) <= max_quant_err_sq {
                    interior_matched += 1;
                }
            }
        }
        if interior_total > 0 && interior_matched.saturating_mul(4) < interior_total.saturating_mul(3) {
            return false;
        }

        // 3. When other distinct full-resolution edges exist inside `local_rect`, reject a reduced
        // trace whose samples in `local_rect` align closer to another edge than to `local_points`.
        if !self.other_edge_points.is_empty() {
            let mut samples = Vec::new();
            samples.push(nearest_on_reduced);
            let (rx0, ry0) = (f64::from(self.local_rect.x0), f64::from(self.local_rect.y0));
            let (rx1, ry1) = (f64::from(self.local_rect.x1), f64::from(self.local_rect.y1));
            for &[x, y] in &doc_points {
                if x >= rx0 && x <= rx1 && y >= ry0 && y <= ry1 {
                    samples.push(Point::new(x, y));
                }
            }

            let mut closer_to_other = 0usize;
            for &q in &samples {
                let d_self = point_to_polyline_dist_sq(q, &self.local_points, self.closed).sqrt();
                let d_other = self
                    .other_edge_points
                    .iter()
                    .map(|&[ox, oy]| {
                        let dx = q.x - ox;
                        let dy = q.y - oy;
                        dx * dx + dy * dy
                    })
                    .fold(f64::INFINITY, f64::min)
                    .sqrt();
                if d_other + 0.5 < d_self {
                    closer_to_other += 1;
                }
            }
            if closer_to_other.saturating_mul(2) >= samples.len() {
                return false;
            }
        }

        true
    }
}

/// Verifies against a small full-resolution composite window around `query_idx` (in pixel-index
/// coordinates) that a real source edge lies within `params.edge.tolerance` document pixels,
/// returning the local edge geometry and surrounding full-resolution edges so reduced-grid
/// candidates can be verified.
fn refine_local_source_edge(doc: &Document, canvas: Rect, query_idx: Point, params: &EdgeCmdParams, quant_pad: i32) -> Option<LocalSourceEdge> {
    let pad = (params.edge.tolerance.ceil() as i32).saturating_add(quant_pad.clamp(0, 96)).saturating_add(16);
    let px = query_idx.x.round().clamp(f64::from(canvas.x0), f64::from(canvas.x1)) as i32;
    let py = query_idx.y.round().clamp(f64::from(canvas.y0), f64::from(canvas.y1)) as i32;
    let local_rect = Rect::new(px.saturating_sub(pad), py.saturating_sub(pad), px.saturating_add(pad + 1), py.saturating_add(pad + 1)).intersect(&canvas);
    let (lw, lh) = (local_rect.width(), local_rect.height());
    if lw < 3 || lh < 3 {
        return None;
    }
    let local_buf = photocraft_compose::render(doc, local_rect);
    if local_buf.px.len() != (lw as usize).saturating_mul(lh as usize) {
        return None;
    }
    let local_query = [query_idx.x - f64::from(local_rect.x0), query_idx.y - f64::from(local_rect.y0)];
    let local_map = photocraft_algo::edge_path::EdgeMap::build(&local_buf.px, lw, lh, params.edge.detail, params.edge.tracing);
    let local_trace = local_map.trace_at(local_query, params.edge.tolerance)?;
    let (ox, oy) = (f64::from(local_rect.x0), f64::from(local_rect.y0));
    let local_points: Vec<[f64; 2]> = local_trace.points.iter().map(|&[x, y]| [x + ox, y + oy]).collect();
    let nearest_point = local_points.iter().map(|&[x, y]| Point::new(x, y)).min_by(|a, b| {
        let da = (a.x - query_idx.x).powi(2) + (a.y - query_idx.y).powi(2);
        let db = (b.x - query_idx.x).powi(2) + (b.y - query_idx.y).powi(2);
        da.total_cmp(&db)
    })?;

    // If the local trace is a closed loop that stays strictly away from every clipped border of
    // `local_rect` (outside the blur kernel halo), it is already a complete full-res edge.
    const HALO_MARGIN: f64 = 6.0;
    let complete_in_window = local_trace.closed
        && local_points.iter().all(|&[x, y]| {
            (local_rect.x0 == canvas.x0 || x >= f64::from(local_rect.x0) + HALO_MARGIN)
                && (local_rect.x1 == canvas.x1 || x <= f64::from(local_rect.x1) - HALO_MARGIN)
                && (local_rect.y0 == canvas.y0 || y >= f64::from(local_rect.y0) + HALO_MARGIN)
                && (local_rect.y1 == canvas.y1 || y <= f64::from(local_rect.y1) - HALO_MARGIN)
        });

    // Skip competing-edge classification when the complete-loop fast path will return directly.
    // Otherwise use a local O(E + L) raster mask around `local_trace.points` instead of scanning
    // the full polyline for every edge pixel.
    let other_edge_points = if complete_in_window {
        Vec::new()
    } else {
        let (uw, uh) = (lw as usize, lh as usize);
        let mut near_local = vec![false; uw.saturating_mul(uh)];
        for &[lx, ly] in &local_trace.points {
            let cx = lx.round() as i32;
            let cy = ly.round() as i32;
            for dy in -1..=1 {
                let ny = cy + dy;
                if ny < 0 || ny >= lh as i32 {
                    continue;
                }
                let row = ny as usize * uw;
                for dx in -1..=1 {
                    let nx = cx + dx;
                    if nx >= 0 && nx < lw as i32 {
                        near_local[row + nx as usize] = true;
                    }
                }
            }
        }
        local_map
            .edge_points()
            .filter(|&[lx, ly]| {
                let ix = lx.round().clamp(0.0, (lw - 1) as f64) as usize;
                let iy = ly.round().clamp(0.0, (lh - 1) as f64) as usize;
                !near_local[iy * uw + ix]
            })
            .map(|[lx, ly]| [lx + ox, ly + oy])
            .collect()
    };

    Some(LocalSourceEdge { nearest_point, local_rect, local_points, closed: local_trace.closed, complete_in_window, other_edge_points })
}

/// Closest point on the polyline `pts` (closed if `closed` is true) to `p`, plus its squared distance.
fn closest_point_on_polyline(p: Point, pts: &[[f64; 2]], closed: bool) -> (Point, f64) {
    let mut best_pt = p;
    let mut best_d2 = f64::INFINITY;
    for &[x, y] in pts {
        let dx = p.x - x;
        let dy = p.y - y;
        let d2 = dx * dx + dy * dy;
        if d2 < best_d2 {
            best_d2 = d2;
            best_pt = Point::new(x, y);
        }
    }
    let seg_count = if closed && pts.len() >= 2 { pts.len() } else { pts.len().saturating_sub(1) };
    for i in 0..seg_count {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        let abx = b[0] - a[0];
        let aby = b[1] - a[1];
        let len2 = abx * abx + aby * aby;
        if len2 > 0.0 {
            let t = (((p.x - a[0]) * abx + (p.y - a[1]) * aby) / len2).clamp(0.0, 1.0);
            let cx = a[0] + t * abx;
            let cy = a[1] + t * aby;
            let dx = p.x - cx;
            let dy = p.y - cy;
            let d2 = dx * dx + dy * dy;
            if d2 < best_d2 {
                best_d2 = d2;
                best_pt = Point::new(cx, cy);
            }
        }
    }
    (best_pt, best_d2)
}

/// Minimum squared Euclidean distance from `p` to the polyline `pts` (closed if `closed` is true).
fn point_to_polyline_dist_sq(p: Point, pts: &[[f64; 2]], closed: bool) -> f64 {
    closest_point_on_polyline(p, pts, closed).1
}

/// Composites the visible layers of `doc` (ignoring selection and active layer) and traces the
/// connected edge nearest to `params.point`, fitting it into a cubic Bézier [`Subpath`].
fn detect_edge_subpath(doc: &Document, params: &EdgeCmdParams) -> Option<Subpath> {
    let canvas = doc.bounds();
    if canvas.is_empty() {
        return None;
    }

    // Fast exit when every layer is hidden or all visible layers have empty composite bounds.
    let visible_bounds = doc
        .layers
        .iter()
        .filter(|l| l.visible)
        .map(|l| photocraft_compose::composite_bounds(l, canvas).unwrap_or(canvas))
        .filter(|b| !b.is_empty())
        .reduce(|a, b| a.union(&b))
        .unwrap_or(Rect::EMPTY)
        .intersect(&canvas);
    if visible_bounds.is_empty() {
        return None;
    }

    let (doc_w, doc_h) = (canvas.width(), canvas.height());
    let doc_area = u64::from(doc_w).saturating_mul(u64::from(doc_h));
    let full_res = doc_area <= photocraft_algo::edge_path::MAX_EDGE_PIXELS as u64
        && doc_w <= photocraft_algo::edge_path::MAX_EDGE_DIM
        && doc_h <= photocraft_algo::edge_path::MAX_EDGE_DIM;

    // Convert the document pixel-boundary query once into pixel-index coordinates so input snap
    // tolerance and output path coordinates share the exact same pixel-boundary origin.
    let query_idx = Point::new(params.point.x - 0.5, params.point.y - 0.5);

    // For downsampled documents, first verify against a small full-resolution local composite window
    // so the requested snap tolerance is enforced strictly in document pixels (even when a proxy
    // introduces sampling quantization) and misses exit early without reducing the whole document.
    let local_edge = if full_res {
        None
    } else {
        let quant_pad = doc_w.max(doc_h).div_ceil(HUGE_EDGE_MAX_SIDE).max(1) as i32;
        let local = refine_local_source_edge(doc, canvas, query_idx, params, quant_pad)?;
        if local.complete_in_window {
            let boundary_points: Vec<[f64; 2]> = local.local_points.into_iter().map(|[x, y]| [x + 0.5, y + 0.5]).collect();
            return vector::trace::fit_trace(&boundary_points, params.curve_tolerance, local.closed);
        }
        Some(local)
    };
    let refined_query_pt = local_edge.as_ref().map_or(query_idx, |local| local.nearest_point);

    // Keep at least 10 reduced pixels on any axis the document can fill (8 interior pixels for the
    // Simplified minimum chain length plus the 1-pixel detector border on each side) so very thin
    // wide/tall documents still trace cleanly.
    const MIN_REDUCED_SIDE: u32 = 10;

    // Large documents are reduced from a downsampled proxy (about twice the reduced size), as
    // `photocraft_compose::thumbnail_proxy` does, but the proxy factor is also capped so the proxy
    // keeps at least `MIN_REDUCED_SIDE` samples on the short axis (a 300,000 x 60 document would
    // otherwise shrink to a single row and lose every edge that runs along the long side).
    let proxy_k = (doc_w.max(doc_h) / HUGE_EDGE_MAX_SIDE.saturating_mul(2)).min(doc_w.min(doc_h) / MIN_REDUCED_SIDE);
    let proxy = (!full_res && proxy_k >= 2 && doc.size.area() > photocraft_compose::PROXY_THUMBNAIL_PIXELS && photocraft_compose::proxy::proxy_faithful(doc))
        .then(|| photocraft_compose::proxy::proxy_document(doc, proxy_k));

    let (buf, coord_map) = if full_res {
        (photocraft_compose::render(doc, canvas), ReducedCoordMap::FullRes)
    } else if let Some(proxy) = proxy {
        let (tw, th) = photocraft_compose::thumbnail_size(doc, HUGE_EDGE_MAX_SIDE);
        let proxy_b = proxy.bounds();
        let (tw, th) = (tw.max(proxy_b.width().min(MIN_REDUCED_SIDE)), th.max(proxy_b.height().min(MIN_REDUCED_SIDE)));
        let buf = photocraft_compose::render_reduced(&proxy, tw, th);
        let map = ReducedCoordMap::ProxyAveraged {
            proxy_factor: f64::from(proxy_k.max(1)),
            proxy_w: proxy_b.width(),
            proxy_h: proxy_b.height(),
            buf_w: buf.rect.width(),
            buf_h: buf.rect.height(),
        };
        (buf, map)
    } else if doc_area <= PROXY_EDGE_AREA_LIMIT {
        let (tw, th) = photocraft_compose::thumbnail_size(doc, HUGE_EDGE_MAX_SIDE);
        let (tw, th) = (tw.max(doc_w.min(MIN_REDUCED_SIDE)), th.max(doc_h.min(MIN_REDUCED_SIDE)));
        let buf = photocraft_compose::render_reduced(doc, tw, th);
        let map = ReducedCoordMap::Averaged { src_w: doc_w, src_h: doc_h, buf_w: buf.rect.width(), buf_h: buf.rect.height() };
        (buf, map)
    } else {
        // The factor is also capped so the short axis keeps at least `MIN_REDUCED_SIDE` samples (a
        // 300,000 x 60 document with layer effects would otherwise shrink to a single row). A capped
        // factor leaves a long axis wider than the detector accepts, so only a window of
        // `HUGE_EDGE_MAX_SIDE` samples per axis around the query is sampled; without a cap that
        // window is the whole document.
        let factor = doc_w.max(doc_h).div_ceil(HUGE_EDGE_MAX_SIDE).max(2).min((doc_w.min(doc_h) / MIN_REDUCED_SIDE).max(1));
        let span = HUGE_EDGE_MAX_SIDE.saturating_mul(factor);
        let window_origin = |q: f64, lo: i32, len: u32| -> i32 {
            let win = span.min(len);
            let start = (q - f64::from(win) / 2.0).round().clamp(f64::from(lo), f64::from(lo) + f64::from(len - win));
            start as i32
        };
        let (wx0, wy0) = (window_origin(refined_query_pt.x, canvas.x0, doc_w), window_origin(refined_query_pt.y, canvas.y0, doc_h));
        let window = Rect::from_xywh(wx0, wy0, span.min(doc_w), span.min(doc_h));
        (
            photocraft_compose::render_sampled_by(doc, window, factor),
            ReducedCoordMap::Sampled { factor: f64::from(factor), origin_x: f64::from(wx0), origin_y: f64::from(wy0) },
        )
    };

    let (buf_w, buf_h) = (buf.rect.width(), buf.rect.height());
    if buf_w < 3 || buf_h < 3 || buf.px.len() != (buf_w as usize).saturating_mul(buf_h as usize) {
        return None;
    }

    let query = coord_map.doc_to_buf(refined_query_pt);
    let scaled_tol = coord_map.coarse_tolerance(params.edge.tolerance);

    let trace = if let Some(local) = local_edge.as_ref() {
        let map = photocraft_algo::edge_path::EdgeMap::build(&buf.px, buf_w, buf_h, params.edge.detail, params.edge.tracing);
        map.trace_at_matching(query, scaled_tol, |candidate| local.matches_reduced_trace(candidate, coord_map, buf_w, buf_h))?
    } else {
        photocraft_algo::edge_path::detect_edge(
            &buf.px,
            buf_w,
            buf_h,
            query,
            photocraft_algo::edge_path::EdgePathParams { tolerance: scaled_tol, ..params.edge },
        )?
    };

    let doc_points: Vec<[f64; 2]> = if full_res { trace.points } else { trace.points.into_iter().map(|pt| coord_map.buf_to_doc(pt)).collect() };

    // Detector points are pixel-index coordinates; document paths use pixel-boundary coordinates.
    let boundary_points: Vec<[f64; 2]> = doc_points.into_iter().map(|[x, y]| [x + 0.5, y + 0.5]).collect();

    vector::trace::fit_trace(&boundary_points, params.curve_tolerance, trace.closed)
}

/// Read-only query: detects and fits the connected edge near `point` without changing the document.
pub(super) fn path_detect_edge(s: &Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.detectEdge";
    let params = parse_edge_params(p, CMD, false)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    // Detect on the visible composite: a floating piece is displayed at its offset, not where it was cut.
    let shown = crate::float_cmds::displayed(d, (0, 0));
    let visible_doc: &Document = shown.as_ref().unwrap_or(&d.doc);
    let Some(subpath) = detect_edge_subpath(visible_doc, &params) else {
        return Ok(json!({ "found": false, "closed": false, "knots": 0, "path": Value::Null }));
    };
    let closed = subpath.closed;
    let knots = subpath.knots.len();
    let path = Path { subpaths: vec![subpath], fill_rule: FillRule::NonZero, inverted: false };
    Ok(json!({
        "found": true,
        "closed": closed,
        "knots": knots,
        "path": path_json(&path),
    }))
}

/// Drops any floating piece, then appends `subpath` to the Work Path. Returns whether the Work Path
/// was the painting symmetry before the edit (so the caller lets the symmetry follow it).
fn commit_traced_subpath(s: &mut Session, subpath: &Subpath) -> Result<bool> {
    const CMD: &str = "path.traceEdge";
    crate::float_cmds::drop_floating(s)?;
    let follows = crate::symmetry_cmds::follows_path(s, "work");
    s.edit("New Traced Path", |doc, _| {
        let mut merged = doc.work_path.clone().unwrap_or_else(|| Path { subpaths: Vec::new(), fill_rule: FillRule::NonZero, inverted: false });
        merged.subpaths.push(subpath.clone());
        vector::flatten::validate_path(&merged).map_err(|e| bad(CMD, e))?;
        doc.work_path = Some(merged);
        Ok(())
    })?;
    Ok(follows)
}

/// Traces the connected edge near `point` and adds it to the Work Path in one History step
/// `"New Traced Path"`. A miss changes nothing and adds no step.
pub(super) fn path_trace_edge(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.traceEdge";
    let params = parse_edge_params(p, CMD, true)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    // Detect on the visible composite: a floating piece is displayed at its offset, not where it was cut.
    let shown = crate::float_cmds::displayed(d, (0, 0));
    let visible_doc: &Document = shown.as_ref().unwrap_or(&d.doc);
    let Some(mut subpath) = detect_edge_subpath(visible_doc, &params) else {
        return Ok(json!({ "found": false, "closed": false, "knots": 0, "path": Value::Null }));
    };
    subpath.op = params.op;
    let closed = subpath.closed;
    let knots = subpath.knots.len();
    let traced = Path { subpaths: vec![subpath.clone()], fill_rule: FillRule::NonZero, inverted: false };
    let mut pre_merged = d.doc.work_path.clone().unwrap_or_else(|| Path { subpaths: Vec::new(), fill_rule: FillRule::NonZero, inverted: false });
    pre_merged.subpaths.push(subpath.clone());
    vector::flatten::validate_path(&pre_merged).map_err(|e| bad(CMD, e))?;

    // Drop any active floating selection only once we have a valid traced edge to commit. The drop
    // (a "Move" step when the piece was moved) and the new path share one History step, so one Undo
    // takes back both. A caller's own `coalesce` key is kept and its step is not renamed.
    let previous_key = s.coalesce_request.take();
    let own_key = previous_key.is_none();
    s.coalesce_request = Some(previous_key.clone().unwrap_or_else(|| crate::extra_cmds::step_key(s, "traceEdge")));
    let committed = commit_traced_subpath(s, &subpath);
    s.coalesce_request = previous_key;
    let follows = committed?;
    if own_key && let Some(st) = s.active_mut() {
        st.history.set_current_label("New Traced Path");
    }

    if follows {
        crate::symmetry_cmds::follow_path_edit(s, "work");
    }

    let work = s.active().and_then(|st| st.doc.work_path.as_ref());
    let total_subpaths = work.map_or(0, |w| w.subpaths.len());
    let work_json = work.map_or(Value::Null, path_json);
    Ok(json!({
        "found": true,
        "closed": closed,
        "knots": knots,
        "subpaths": total_subpaths,
        "path": path_json(&traced),
        "workPath": work_json,
    }))
}

#[cfg(test)]
#[path = "stroke_path_pressure_curve_tests.rs"]
mod stroke_path_pressure_curve_tests;
