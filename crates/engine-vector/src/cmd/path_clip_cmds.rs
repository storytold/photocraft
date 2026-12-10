//! Clipboard for path components: what Edit › Copy / Cut / Paste do with the Path Selection
//! tool in Photoshop when a path component is selected. `path.copy` and `path.cut` take the
//! addressed subpaths of a layer's shape path, a vector mask, the work path or a saved path
//! onto the path clipboard (`Session::path_clipboard`); `path.paste` lays the clipboard down
//! in place, as Photoshop pastes path components (an explicit `center` places it) — appended
//! to an addressed path (`"name"`, like Photoshop's paste into the path selected in the Paths
//! panel), else as a new saved path "Pasted Path".
//! Like one real clipboard, a path clip replaces a pixel clip and is replaced by one
//! (`s.clipboard` stays the pixel clipboard). The UI routes the Edit menu's Copy/Cut/Paste
//! here while Path Selection has a component selected; agents drive these commands directly.

use photocraft_doc::{LayerContent, NamedPath, Path};
use photocraft_geom::{Affine, Point};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::vector_cmds::{bad, has_doc, is_work, layer_id, op_from, path_json, pt};
use crate::{EngineError, PathClip, Result, Session};

/// The pasted path's name, as in Photoshop's Paths panel.
const PASTED: &str = "Pasted Path";

/// What a target is: a plain path (the work path or a saved path), a shape layer's path, a
/// layer's vector mask or the Type Path of a text layer.
enum TargetKind {
    /// The work path or a saved path.
    Plain,
    /// A shape layer's path.
    Shape(photocraft_doc::LayerId),
    /// A layer's vector mask.
    Mask(photocraft_doc::LayerId),
    /// A text layer's Type Path.
    Type,
}

/// The path a target addresses and what it is: the components are read from it and appended to
/// it, and the kind says which locks apply to the edit.
struct Target {
    /// The path itself.
    path: Path,
    /// What the target is.
    kind: TargetKind,
}

/// The path `path.copy` / `path.cut` / `path.paste` address: `"layer"` with `"layer"`:id? (a
/// shape layer's path or its vector mask), else the work path, else a saved path by name.
///
/// A text layer's Type Path is its own path: with `"typePath": true`, or when the layer carries
/// no vector mask, `"layer"` addresses the Type Path — the same choice `edit_path` makes, so a
/// copy reads the path a cut edits.
fn resolve_target(s: &Session, cmd: &str, p: &Value) -> Result<Target> {
    let name = p.get("name").and_then(Value::as_str).unwrap_or("work").to_owned();
    let layer = if name == "layer" { Some(layer_id(s, p)?) } else { None };
    let d = s.active().ok_or(EngineError::NoDocument)?;
    match layer {
        Some(id) => {
            let l = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            // Type on a path: its own path. The caller asks for it with "typePath", or it is the
            // layer's only path; a vector mask on the layer stays what "layer" edits otherwise.
            let type_path = p.get("typePath").and_then(Value::as_bool).unwrap_or(false);
            if let LayerContent::Text(t) = &l.content {
                if let Some(path) = crate::type_extra_cmds::type_path(t) {
                    if type_path || l.vector_mask.is_none() {
                        return Ok(Target { path, kind: TargetKind::Type });
                    }
                } else if type_path {
                    // A Type Path that is asked for by name and is gone is an error: the vector
                    // mask is a different path, and the components would land in the wrong one.
                    return Err(bad(cmd, "the layer has no Type Path"));
                }
            }
            match &l.content {
                LayerContent::Shape(sh) => Ok(Target { path: sh.path.clone(), kind: TargetKind::Shape(id) }),
                _ => l
                    .vector_mask
                    .as_ref()
                    .map(|m| Target { path: m.path.clone(), kind: TargetKind::Mask(id) })
                    .ok_or_else(|| bad(cmd, "the layer has no shape path or vector mask")),
            }
        }
        None if is_work(Some(&name)) => d.doc.work_path.clone().map(|path| Target { path, kind: TargetKind::Plain }).ok_or_else(|| bad(cmd, "no work path")),
        None => d
            .doc
            .paths
            .iter()
            .find(|q| q.name == name)
            .map(|q| Target { path: q.path.clone(), kind: TargetKind::Plain })
            .ok_or_else(|| bad(cmd, format!("no path named \"{name}\""))),
    }
}

/// The lock check the delete command does: a locked layer's vector mask is not editable. A
/// shape layer's own edit checks its locks, and a text layer's edit checks its own.
fn check_editable(s: &Session, cmd: &str, kind: &TargetKind) -> Result<()> {
    if let TargetKind::Mask(id) = kind {
        let st = s.active().ok_or_else(|| bad(cmd, "no active document"))?;
        let locks = st.doc.effective_locks(*id);
        if locks.all || locks.pixels {
            return Err(bad(cmd, "layer is locked"));
        }
    }
    Ok(())
}

/// `p`'s `subpaths` param: a non-empty list of distinct indices addressing `path`.
fn subpath_indices(cmd: &str, p: &Value, path: &Path) -> Result<Vec<usize>> {
    let list = p.get("subpaths").and_then(Value::as_array).filter(|a| !a.is_empty()).ok_or_else(|| bad(cmd, "`subpaths` must list subpath indices"))?;
    let mut out: Vec<usize> = Vec::with_capacity(list.len());
    for v in list {
        let i = v.as_u64().and_then(|u| usize::try_from(u).ok()).ok_or_else(|| bad(cmd, "each `subpaths` entry is a subpath index"))?;
        if path.subpaths.get(i).is_none() {
            return Err(bad(cmd, format!("no subpath {i}")));
        }
        if !out.contains(&i) {
            out.push(i);
        }
    }
    Ok(out)
}

/// The clipboard's new content: the addressed subpaths in the given order.
fn picked(path: &Path, indices: &[usize]) -> Path {
    Path { subpaths: indices.iter().filter_map(|&i| path.subpaths.get(i).cloned()).collect(), fill_rule: path.fill_rule, inverted: false }
}

/// Where the components came from, for a paste without an explicit target: the active document
/// and the parameters that addressed the path (`name`/`layer`, without `subpaths`/`op`), as
/// [`resolve_target`] takes them.
///
/// The layer is resolved now and stored by its id: a paste later finds the path the components
/// came from, not the path of the layer that happens to be active then. The resolved kind
/// travels with it: a Type Path stays the Type Path, even when the layer carries a vector mask
/// by the time the components are pasted back.
fn clip_source(s: &Session, p: &Value, kind: &TargetKind) -> Option<(photocraft_doc::DocId, Value)> {
    let doc = s.active()?.doc.id;
    let mut src = p.as_object().cloned().unwrap_or_default();
    src.remove("subpaths");
    src.remove("op");
    if src.get("name").and_then(Value::as_str) == Some("layer")
        && let Ok(id) = layer_id(s, p)
    {
        src.insert("layer".into(), json!(id.0));
    }
    if matches!(kind, TargetKind::Type) {
        src.insert("typePath".into(), json!(true));
    }
    Some((doc, Value::Object(src)))
}

/// The clipboard is busy: a pixel Copy job is still running, and its result is the newer
/// clipboard — it takes the path clipboard when it lands. A copy or a cut now would be lost
/// with it, so it is refused while the job runs.
fn check_clipboard_free(s: &Session, cmd: &str) -> Result<()> {
    if let Some(why) = s.clipboard_busy() {
        return Err(bad(cmd, why));
    }
    Ok(())
}

/// Edit › Copy for a path component: the addressed subpaths become the path clipboard, like
/// Photoshop's; the document is untouched and the pixel clipboard is replaced.
fn path_copy(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.copy";
    check_clipboard_free(s, CMD)?;
    let target = resolve_target(s, CMD, p)?;
    let indices = subpath_indices(CMD, p, &target.path)?;
    let subpaths = picked(&target.path, &indices);
    if subpaths.subpaths.is_empty() {
        return Err(bad(CMD, "no subpaths to copy"));
    }
    let source = clip_source(s, p, &target.kind);
    s.path_clipboard = Some(PathClip { path: subpaths, source });
    *s.clipboard = None;
    Ok(json!({ "copied": indices.len() }))
}

/// Edit › Cut: like [`path_copy`], and the subpaths come out of the target path in one
/// undoable step (a shape layer re-renders, a live shape stops being live). The clipboard
/// only changes when the cut succeeded: a refused edit leaves the previous clip alone.
fn path_cut(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.cut";
    check_clipboard_free(s, CMD)?;
    let target = resolve_target(s, CMD, p)?;
    check_editable(s, CMD, &target.kind)?;
    let indices = subpath_indices(CMD, p, &target.path)?;
    let subpaths = picked(&target.path, &indices);
    if subpaths.subpaths.is_empty() {
        return Err(bad(CMD, "no subpaths to cut"));
    }
    let source = clip_source(s, p, &target.kind);
    crate::path_edit_cmds::edit_path(s, CMD, p, "Cut", |path| {
        let mut rm = indices.clone();
        rm.sort_unstable();
        rm.dedup();
        for &i in rm.iter().rev() {
            if i < path.subpaths.len() {
                path.subpaths.remove(i);
            }
        }
        Ok(())
    })?;
    // One clipboard: a path clip replaces the pixel clip (as a pixel clip replaces this).
    s.path_clipboard = Some(PathClip { path: subpaths, source });
    *s.clipboard = None;
    Ok(json!({ "cut": indices.len() }))
}

/// The paste centre when the caller names one: `center` lands the pasted components' bounds
/// centre there. Without it the paste is in place, as Photoshop pastes path components — the
/// copy lies exactly on the original. Magnitude-bounded like `path.transform`'s coordinates.
fn paste_center(cmd: &str, p: &Value) -> Result<Option<Point>> {
    let at = |q: Point| q.x.is_finite() && q.y.is_finite() && q.x.abs() <= 1_000_000.0 && q.y.abs() <= 1_000_000.0;
    match p.get("center") {
        Some(v) => Ok(Some(pt(v).filter(|q| at(*q)).ok_or_else(|| bad(cmd, "`center` must be [x, y] with finite numbers of magnitude at most 1000000"))?)),
        None => Ok(None),
    }
}

/// The paste's operation override: it applies to the components' heads. A "join" continues its
/// component and keeps that operation, so the contours stay one component — an override on
/// every subpath would separate them and the rendering would fill the hole.
fn override_operation(path: &mut Path, op: photocraft_doc::PathOp) {
    let heads: Vec<usize> = path.components().iter().map(|c| c.start).collect();
    for (i, sp) in path.subpaths.iter_mut().enumerate() {
        if heads.contains(&i) {
            sp.op = op;
        }
    }
}

/// The complete destination path: the components append to it, so the merged path must stay
/// within the path's budget — the 4096 knots a path may hold and the tessellation work a shape
/// with a stroke adds. A path that does not stay is refused before the document or the
/// clipboard changes.
fn check_budget(cmd: &str, s: &Session, destination: &Target, moved: &Path) -> Result<()> {
    let mut merged = destination.path.clone();
    merged.subpaths.extend(moved.subpaths.iter().cloned());
    match destination.kind {
        TargetKind::Shape(id) => {
            let stroke = s.active().and_then(|d| d.doc.layer(id)).and_then(|l| match &l.content {
                photocraft_doc::LayerContent::Shape(sh) => sh.stroke.clone(),
                _ => None,
            });
            photocraft_vector::flatten::validate_shape(&merged, stroke.as_ref()).map_err(|e| bad(cmd, e))?;
        }
        _ => photocraft_vector::flatten::validate_path(&merged).map_err(|e| bad(cmd, e))?,
    }
    Ok(())
}

/// Edit › Paste: with `"name"` (and `"layer"`), the path clipboard's components append to the
/// addressed path — the work path, a saved path, a shape layer's path or its vector mask — in
/// one undoable step, as Photoshop pastes into the path selected in the Paths panel; without
/// a name the clipboard becomes a new saved path "Pasted Path", with a numeric suffix when that
/// name is taken, so an earlier or edited paste is never replaced.
///
/// The position and scale rule: Photoshop pastes path components in place — the copy lies
/// exactly on the original and is dragged away with the Path Selection tool — so without
/// `center` the components keep their coordinates; an explicit `center` lands their bounds
/// centre there. Path components are resolution-independent vectors, so pasting into a
/// document with a different resolution — or any other document — keeps their geometry
/// untouched either way (their print size follows the target's dpi).
fn path_paste(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.paste";
    let clip = s.path_clipboard.clone().ok_or_else(|| bad(CMD, "the clipboard is empty"))?;
    let mut moved = match paste_center(CMD, p)? {
        Some(c) => {
            let (x0, y0, x1, y1) = clip.path.control_bounds().ok_or_else(|| bad(CMD, "the clipboard path has no points"))?;
            let (dx, dy) = (c.x - (x0 + x1) / 2.0, c.y - (y0 + y1) / 2.0);
            if !dx.is_finite() || !dy.is_finite() || dx.abs() > 1_000_000.0 || dy.abs() > 1_000_000.0 {
                return Err(bad(CMD, "the paste centre is too far from the path"));
            }
            clip.path.transform(&Affine::translate(dx, dy))
        }
        None => clip.path.clone(),
    };
    // The operation override is read before the destination is chosen: an unknown operation is
    // an error wherever the components land.
    let op = match p.get("op") {
        Some(o) => Some(o.as_str().and_then(op_from).ok_or_else(|| bad(CMD, "unknown `op`"))?),
        None => None,
    };
    // The paste's target: an explicit `name` wins; a `center` places a new saved path there;
    // otherwise the components return to the path they were copied from, in place, as Photoshop
    // pastes them — while that document is active and the path still resolves.
    let target = if p.get("name").is_some() {
        Some(p.clone())
    } else if p.get("center").is_some() {
        None
    } else {
        clip.source.as_ref().and_then(|(doc, src)| (s.active().is_some_and(|d| d.doc.id == *doc) && resolve_target(s, CMD, src).is_ok()).then(|| src.clone()))
    };
    if let Some(target) = target {
        // A targeted paste: the components append to the addressed path, with `op` overriding
        // their shape mode (like `path.set`'s append).
        if let Some(op) = op {
            override_operation(&mut moved, op);
        }
        // The destination and its budget are checked before the edit: a locked layer and a path
        // that would exceed its knots leave the document and the clipboard as they are.
        let destination = resolve_target(s, CMD, &target)?;
        check_editable(s, CMD, &destination.kind)?;
        // The destination's fill rule renders the appended contours: a component with a hole
        // (EvenOdd) pasted into a NonZero path would fill the hole. The destination's rule
        // stays as it is, so the append is refused instead of changing the geometry.
        if destination.path.fill_rule != moved.fill_rule {
            return Err(bad(CMD, "the copied components use a different fill rule than the destination path"));
        }
        check_budget(CMD, s, &destination, &moved)?;
        return crate::path_edit_cmds::edit_path(s, CMD, &target, "Paste", |path| {
            path.subpaths.extend(moved.subpaths.iter().cloned());
            Ok(())
        });
    }
    // A new saved path has no destination to override: the option is refused there rather
    // than ignored.
    if op.is_some() {
        return Err(bad(CMD, "a new path takes no operation override"));
    }
    // The new path is validated like any other one: a path that breaks the knot budget must
    // not be saved.
    photocraft_vector::flatten::validate_path(&moved).map_err(|e| bad(CMD, e))?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let name = (1..=doc.paths.len().saturating_add(1))
        .map(|i| if i == 1 { PASTED.to_owned() } else { format!("{PASTED} {i}") })
        .find(|name| !doc.paths.iter().any(|p| &p.name == name))
        .ok_or_else(|| bad(CMD, "no free path name"))?;
    s.edit("Paste", |doc, _| {
        doc.paths.push(NamedPath { name: name.clone(), path: moved.clone(), psd_raw: None, symmetry: None });
        Ok(())
    })?;
    Ok(json!({ "name": name, "path": path_json(&moved) }))
}

const TARGET: &str = r#""name":"work"|"layer"="work","layer":id? (with "layer": the layer's shape path or vector mask),"typePath":bool=false (with "layer": the Type Path even when the type layer has a vector mask),"subpaths":[i,…]"#;

/// The shared shape of the three clipboard commands' specs: id, label, params doc, whether the
/// command journals a history step, and its engine function.
fn spec(id: &'static str, label: &'static str, params: &'static str, journal: bool, run: fn(&mut Session, &Value) -> Result<Value>) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: has_doc, run, journal }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec(
            "path.copy",
            "Copy Path Components",
            crate::vector_cmds::leak(format!("{{{TARGET}}} → {{copied}} (the addressed subpaths become the path clipboard, replacing a pixel clipboard)")),
            // Journalled like edit.copy: an action recording replays the copy that a later
            // path.paste in the same recording relies on.
            true,
            path_copy,
        ),
        spec(
            "path.cut",
            "Cut Path Components",
            crate::vector_cmds::leak(format!("{{{TARGET}}} → {{cut}} (like path.copy, and the subpaths leave the target path in one undoable step)")),
            true,
            path_cut,
        ),
        spec(
            "path.paste",
            "Paste Path",
            r#"{"center":[x,y]? (document coordinates the pasted path's bounds centre lands on; default: in place, as Photoshop pastes path components),"name":"work"|"layer"|saved-name?,"layer":id? (with "layer": the layer's shape path or vector mask),"typePath":bool=false (with "layer": the Type Path even when the type layer has a vector mask),"op":"combine"|"subtract"|"intersect"|"exclude"|"join"? (the appended components' shape mode) → {name,path} (with a name: the components append to the addressed path in one step; without a name or center: back into the path they were copied from, in place, as Photoshop pastes them, while that document is active and the path resolves; else: a new saved path "Pasted Path", numbered when the name is taken)"#,
            true,
            path_paste,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use photocraft_doc::LayerContent;
    use serde_json::json;

    use crate::Session;
    use crate::actions_cmds::ActionsExt;

    /// A session with a fresh 200×100 white document.
    fn session() -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
        s
    }

    /// A shape layer with two disjoint rectangles (like the Path Selection tests draw).
    fn two_rects(s: &mut Session) -> u64 {
        let id = s.execute("shape.create", json!({"kind": "rect", "rect": [20, 20, 40, 40], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
        let k = |x: f64, y: f64| json!({"anchor": [x, y]});
        let two = json!({"subpaths": [
            {"closed": true, "knots": [k(20.0, 20.0), k(60.0, 20.0), k(60.0, 60.0), k(20.0, 60.0)]},
            {"closed": true, "knots": [k(100.0, 20.0), k(140.0, 20.0), k(140.0, 60.0), k(100.0, 60.0)]},
        ]});
        s.execute("shape.edit", json!({"layer": id, "path": two})).unwrap();
        id
    }

    /// The addressed shape layer's path.
    fn shape_path(s: &Session, id: u64) -> photocraft_doc::Path {
        let l = s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap();
        let LayerContent::Shape(sh) = &l.content else { panic!("not a shape") };
        sh.path.clone()
    }

    #[test]
    fn copy_takes_the_addressed_subpaths_and_replaces_the_pixel_clipboard() {
        let mut s = session();
        let id = two_rects(&mut s);
        let before = shape_path(&s, id);
        s.execute("edit.copy", json!({})).unwrap();
        assert!(s.clipboard.is_some());
        let r = s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [1]})).unwrap();
        assert_eq!(r["copied"], json!(1));
        assert_eq!(shape_path(&s, id), before, "copy leaves the document alone");
        assert!(s.clipboard.is_none(), "a path clip replaces the pixel clip");
        let clip = s.path_clipboard.as_ref().unwrap();
        assert_eq!(clip.path.subpaths.len(), 1);
        assert_eq!(clip.path.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(100.0, 20.0));
    }

    #[test]
    fn cut_removes_the_subpaths_in_one_undoable_step() {
        let mut s = session();
        let id = two_rects(&mut s);
        let r = s.execute("path.cut", json!({"name": "layer", "layer": id, "subpaths": [1]})).unwrap();
        assert_eq!(r["cut"], json!(1));
        let path = shape_path(&s, id);
        assert_eq!(path.subpaths.len(), 1);
        assert_eq!(path.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(20.0, 20.0), "subpath 0 stays");
        let clip = s.path_clipboard.as_ref().unwrap();
        assert_eq!(clip.path.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(100.0, 20.0));
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Cut"));
        assert!(s.undo());
        assert_eq!(shape_path(&s, id).subpaths.len(), 2, "undo restores the cut component");
    }

    #[test]
    fn paste_without_a_target_returns_the_components_to_their_source_in_place() {
        let mut s = session();
        let id = two_rects(&mut s);
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [1]})).unwrap();
        // Without a name or centre the components return to the path they were copied from, in
        // place, as Photoshop pastes them: the layer's path gains the duplicate, no saved path.
        s.execute("path.paste", json!({})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert!(doc.paths.is_empty(), "no new saved path");
        let LayerContent::Shape(sh) = &doc.layer(photocraft_doc::LayerId(id)).unwrap().content else { panic!("shape") };
        assert_eq!(sh.path.subpaths.len(), 3, "the copy appended to its source path");
        assert_eq!(sh.path.subpaths[2].knots[0].anchor, photocraft_geom::Point::new(100.0, 20.0), "in place: the copied coordinates");
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Paste"));
        // An explicit centre places a new saved path there instead; a second keeps the first.
        let r = s.execute("path.paste", json!({"center": [150.0, 70.0]})).unwrap();
        assert_eq!(r["name"], json!("Pasted Path"));
        let r = s.execute("path.paste", json!({"center": [150.0, 70.0]})).unwrap();
        assert_eq!(r["name"], json!("Pasted Path 2"), "an earlier paste is never replaced");
        let doc = &s.active().unwrap().doc;
        let pasted = doc.paths.iter().find(|q| q.name == "Pasted Path").expect("the centred paste");
        assert_eq!(pasted.path.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(130.0, 50.0), "moved by (+30, +10)");
    }

    #[test]
    fn paste_falls_back_to_a_pasted_path_when_the_source_is_gone() {
        let mut s = session();
        s.execute("path.set", json!({"name": "Origin", "path": {"subpaths": [{"closed": true, "knots": [[100, 20], [140, 20], [140, 60], [100, 60]]}]}}))
            .unwrap();
        s.execute("path.copy", json!({"name": "Origin", "subpaths": [0]})).unwrap();
        s.execute("path.delete", json!({"name": "Origin"})).unwrap();
        // The source no longer resolves: the paste becomes a new saved "Pasted Path", still in
        // place (the copied coordinates), not centred anywhere.
        let r = s.execute("path.paste", json!({})).unwrap();
        assert_eq!(r["name"], json!("Pasted Path"));
        let doc = &s.active().unwrap().doc;
        let pasted = doc.paths.iter().find(|q| q.name == "Pasted Path").expect("the fallback path");
        assert_eq!(pasted.path.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(100.0, 20.0), "in place");
    }

    #[test]
    fn cut_then_paste_returns_the_component_to_its_path_in_place() {
        let mut s = session();
        let id = two_rects(&mut s);
        s.execute("path.cut", json!({"name": "layer", "layer": id, "subpaths": [1]})).unwrap();
        {
            let doc = &s.active().unwrap().doc;
            let LayerContent::Shape(sh) = &doc.layer(photocraft_doc::LayerId(id)).unwrap().content else { panic!("shape") };
            assert_eq!(sh.path.subpaths.len(), 1, "the cut removed the component");
        }
        // Photoshop's cut-and-paste round trip: the component is back where it was, in one step.
        s.execute("path.paste", json!({})).unwrap();
        let doc = &s.active().unwrap().doc;
        let LayerContent::Shape(sh) = &doc.layer(photocraft_doc::LayerId(id)).unwrap().content else { panic!("shape") };
        assert_eq!(sh.path.subpaths.len(), 2, "the paste returned the component to its path");
        assert_eq!(sh.path.subpaths[1].knots[0].anchor, photocraft_geom::Point::new(100.0, 20.0), "in place");
        assert!(doc.paths.is_empty(), "no new saved path");
    }

    #[test]
    fn paste_into_the_work_path_appends_instead_of_creating_a_saved_path() {
        let mut s = session();
        let id = two_rects(&mut s);
        s.execute("path.set", json!({"path": {"subpaths": [{"closed": true, "knots": [[150, 20], [190, 20], [190, 60], [150, 60]]}]}})).unwrap();
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [1]})).unwrap();
        let r = s.execute("path.paste", json!({"name": "work", "center": [100, 50]})).unwrap();
        assert_eq!(r["name"], json!("work"));
        let doc = &s.active().unwrap().doc;
        assert!(doc.paths.is_empty(), "a targeted paste creates no saved path");
        let work = doc.work_path.as_ref().expect("the work path");
        assert_eq!(work.subpaths.len(), 2, "the component appended to the work path");
        // The copied bounds centre (120, 40) lands on (100, 50); anchor (100, 20) follows.
        assert_eq!(work.subpaths[1].knots[0].anchor, photocraft_geom::Point::new(80.0, 30.0));
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Paste"));
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc.work_path.as_ref().unwrap().subpaths.len(), 1, "undo takes the pasted component out again");
    }

    #[test]
    fn paste_into_a_saved_path_appends_and_op_overrides_the_components_mode() {
        let mut s = session();
        let id = two_rects(&mut s);
        s.execute("path.set", json!({"name": "Sister", "path": {"subpaths": [{"closed": true, "knots": [[150, 20], [190, 20], [190, 60], [150, 60]]}]}}))
            .unwrap();
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [1]})).unwrap();
        let r = s.execute("path.paste", json!({"name": "Sister", "center": [100, 50]})).unwrap();
        assert_eq!(r["name"], json!("Sister"));
        let saved = s.active().unwrap().doc.paths.iter().find(|q| q.name == "Sister").unwrap();
        assert_eq!(saved.path.subpaths.len(), 2, "the component appended to the saved path");
        assert_eq!(saved.path.subpaths[1].knots[0].anchor, photocraft_geom::Point::new(80.0, 30.0));
        assert_eq!(saved.path.subpaths[1].op, photocraft_doc::vector::PathOp::Combine, "the copied component keeps its mode");
        // `op` overrides the appended components' mode; one step undoes the paste.
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [0]})).unwrap();
        s.execute("path.paste", json!({"name": "Sister", "center": [100, 50], "op": "subtract"})).unwrap();
        let saved = s.active().unwrap().doc.paths.iter().find(|q| q.name == "Sister").unwrap();
        assert_eq!(saved.path.subpaths.len(), 3);
        assert_eq!(saved.path.subpaths[2].op, photocraft_doc::vector::PathOp::Subtract, "`op` sets the pasted components' mode");
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc.paths.iter().find(|q| q.name == "Sister").unwrap().path.subpaths.len(), 2);
    }

    #[test]
    fn paste_into_a_shape_layer_appends_and_stops_it_being_live() {
        let mut s = session();
        // A fresh shape is a live shape.
        let id = s.execute("shape.create", json!({"kind": "rect", "rect": [20, 20, 40, 40], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
        let live = {
            let l = s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap();
            matches!(&l.content, LayerContent::Shape(sh) if sh.live.is_some())
        };
        assert!(live, "shape.create produces a live shape");
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [0]})).unwrap();
        let r = s.execute("path.paste", json!({"name": "layer", "layer": id, "center": [150, 70]})).unwrap();
        assert_eq!(r["name"], json!("layer"));
        let l = s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap();
        let LayerContent::Shape(sh) = &l.content else { panic!("not a shape") };
        assert_eq!(sh.path.subpaths.len(), 2, "the component appended to the shape's path");
        // The copied bounds centre (40, 40) lands on (150, 70); anchor (20, 20) follows.
        assert_eq!(sh.path.subpaths[1].knots[0].anchor, photocraft_geom::Point::new(130.0, 50.0));
        assert!(sh.live.is_none(), "appending stops the shape being a live shape");
    }

    #[test]
    fn paste_into_a_target_rejects_missing_paths_and_bad_ops() {
        let mut s = session();
        let id = two_rects(&mut s);
        let bg = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        s.execute("layer.select", json!({"layer": bg})).unwrap();
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [0]})).unwrap();
        s.execute("path.set", json!({"name": "Sister", "path": {"subpaths": [{"closed": true, "knots": [[150, 20], [190, 20], [190, 60], [150, 60]]}]}}))
            .unwrap();
        let before = s.active().unwrap().doc.paths.iter().find(|q| q.name == "Sister").unwrap().path.clone();
        assert!(s.execute("path.paste", json!({"name": "nope"})).is_err(), "no saved path named nope");
        assert!(s.execute("path.paste", json!({"name": "layer"})).is_err(), "the active pixel layer has no path to paste into");
        assert!(s.execute("path.paste", json!({"name": "work"})).is_err(), "no work path");
        assert!(s.execute("path.paste", json!({"name": "Sister", "op": "bogus"})).is_err(), "unknown op");
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.paths.iter().find(|q| q.name == "Sister").unwrap().path, before, "a refused paste touches no path");
        assert!(doc.work_path.is_none());
        assert!(s.path_clipboard.is_some(), "the clipboard survives the refusal");
    }

    #[test]
    fn bad_params_fail_without_touching_anything() {
        let mut s = session();
        let id = two_rects(&mut s);
        let before = shape_path(&s, id);
        for params in [
            json!({"name": "layer", "layer": id}),
            json!({"name": "layer", "layer": id, "subpaths": []}),
            json!({"name": "layer", "layer": id, "subpaths": [9]}),
            json!({"name": "layer", "layer": id, "subpaths": [-1]}),
            json!({"name": "layer", "layer": id, "subpaths": ["1"]}),
            json!({"name": "nope", "subpaths": [0]}),
            json!({"subpaths": [0]}),
        ] {
            assert!(s.execute("path.copy", params.clone()).is_err(), "{params}");
            assert!(s.execute("path.cut", params).is_err());
        }
        assert!(s.path_clipboard.is_none(), "a refused copy leaves the clipboard alone");
        assert_eq!(shape_path(&s, id), before, "a refused cut leaves the path alone");
        assert!(s.execute("path.paste", json!({})).is_err(), "nothing on the path clipboard");
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [0]})).unwrap();
        assert!(s.execute("path.paste", json!({"center": [1e300, 0.0]})).is_err(), "centre out of range");
        assert!(s.execute("path.paste", json!({"center": "here"})).is_err());
    }

    #[test]
    fn copy_is_journaled_for_action_recordings() {
        let mut s = session();
        let id = two_rects(&mut s);
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [0]})).unwrap();
        assert_eq!(s.journal.last().map(|(id, _)| id.as_str()), Some("path.copy"), "an action recording replays the copy a later paste relies on");
    }

    /// A recorded path.copy replays and populates the clipboard a later paste relies on: the
    /// journal flag protects the recording, this protects the playback.
    #[test]
    fn a_recorded_copy_replays_and_pastes() {
        let rect = json!({"subpaths": [{"closed": true, "knots": [[100, 20], [140, 20], [140, 60], [100, 60]]}]});
        let mut s = session();
        s.execute("path.set", json!({"name": "work", "path": rect})).unwrap();
        s.execute("actions.record", json!({"name": "Copy component"})).unwrap();
        s.execute("path.copy", json!({"subpaths": [0]})).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        let action = s.actions().list.actions()[0].clone();
        // A fresh session replays the recording (name-based target)…
        let mut fresh = session();
        fresh.execute("path.set", json!({"name": "work", "path": rect})).unwrap();
        fresh.actions_mut().list.push(action).unwrap();
        let played = fresh.execute("actions.play", json!({"action": "Copy component"})).unwrap();
        assert!(played.get("failed").is_none(), "{played}");
        let clip = fresh.path_clipboard.as_ref().expect("the replayed copy populated the path clipboard");
        assert_eq!(clip.path.subpaths.len(), 1);
        assert_eq!(clip.path.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(100.0, 20.0));
        // …and the clip it left pastes.
        let r = fresh.execute("path.paste", json!({"center": [100, 50]})).unwrap();
        assert_eq!(r["name"], json!("Pasted Path"));
    }

    /// Paste into a document at a different resolution keeps the components' scale: the session
    /// clipboard is shared across documents, and path components are resolution-independent
    /// vectors — translated to the paste centre, never scaled.
    #[test]
    fn paste_into_another_document_keeps_the_components_scale() {
        let mut s = session();
        let lo = s.active().unwrap().doc.resolution_dpi;
        let id = two_rects(&mut s);
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [1]})).unwrap();
        // Another document at a different resolution: the session clipboard is shared, and the
        // components keep their scale (paths are resolution-independent vectors) while their
        // bounds centre (120, 40) lands on the paste centre, unscaled.
        s.execute("file.new", json!({"width": 400, "height": 300, "resolution": 300})).unwrap();
        let hi = s.active().unwrap().doc.resolution_dpi;
        assert_ne!(lo, hi, "the two documents differ in resolution");
        let r = s.execute("path.paste", json!({"center": [200, 150]})).unwrap();
        assert_eq!(r["name"], json!("Pasted Path"));
        let doc = &s.active().unwrap().doc;
        let pasted = doc.paths.iter().find(|q| q.name == "Pasted Path").expect("pasted into the active document");
        let anchors: Vec<_> = pasted.path.subpaths[0].knots.iter().map(|k| k.anchor).collect();
        assert_eq!(
            anchors,
            vec![
                photocraft_geom::Point::new(180.0, 130.0),
                photocraft_geom::Point::new(220.0, 130.0),
                photocraft_geom::Point::new(220.0, 170.0),
                photocraft_geom::Point::new(180.0, 170.0),
            ],
            "every knot translated by (+80, +110), not scaled"
        );
        // Without a centre the paste into the other document is in place: the copied
        // coordinates stand, unscaled, even where they fall outside the new canvas.
        let r = s.execute("path.paste", json!({})).unwrap();
        assert_eq!(r["name"], json!("Pasted Path 2"));
        let doc = &s.active().unwrap().doc;
        let in_place = doc.paths.iter().find(|q| q.name == "Pasted Path 2").expect("the in-place paste");
        let anchors: Vec<_> = in_place.path.subpaths[0].knots.iter().map(|k| k.anchor).collect();
        assert_eq!(anchors[0], photocraft_geom::Point::new(100.0, 20.0), "the copied coordinates, not scaled");
    }

    #[test]
    fn a_channel_copy_replaces_the_path_clipboard() {
        let mut s = session();
        let id = two_rects(&mut s);
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [0]})).unwrap();
        assert!(s.path_clipboard.is_some());
        // Copying a colour channel produces a pixel clip on the one clipboard.
        s.execute("channel.target", json!({"channel": "red"})).unwrap();
        s.execute("edit.copy", json!({})).unwrap();
        assert!(s.path_clipboard.is_none(), "a channel copy replaces the path clip");
        assert!(s.clipboard.is_some());
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    }

    #[test]
    fn a_refused_cut_keeps_the_previous_clipboard() {
        let mut s = session();
        let id = two_rects(&mut s);
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [0]})).unwrap();
        let before = s.path_clipboard.clone();
        assert!(before.is_some() && s.clipboard.is_none());
        // No such subpath: the cut fails (as does a locked target) and must leave both
        // clipboards untouched — the clipboard only changes when the cut succeeded.
        assert!(s.execute("path.cut", json!({"name": "layer", "layer": id, "subpaths": [9]})).is_err());
        assert_eq!(s.path_clipboard, before, "the refused cut kept the path clipboard");
        assert!(s.clipboard.is_none());
        assert_eq!(shape_path(&s, id).subpaths.len(), 2, "the refused cut kept the path");
    }

    #[test]
    fn a_pixel_copy_replaces_the_path_clipboard() {
        let mut s = session();
        let id = two_rects(&mut s);
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [0]})).unwrap();
        assert!(s.path_clipboard.is_some());
        s.execute("edit.copy", json!({})).unwrap();
        assert!(s.path_clipboard.is_none(), "a pixel clip replaces the path clip");
        assert!(s.clipboard.is_some());
    }

    /// A text layer with a Type Path: the text attached to a work path.
    fn text_layer_with_a_type_path(s: &mut Session) -> u64 {
        s.execute("file.new", json!({"width": 400, "height": 400, "background": "white"})).unwrap();
        let id = s.execute("type.create", json!({"x": 20, "y": 70, "text": "Hello", "size": 36, "color": "#000000"})).unwrap()["layer"].as_u64().unwrap();
        s.edit("path", |doc, _| {
            doc.work_path = Some(photocraft_doc::Path::new(vec![photocraft_doc::vector::Subpath::polyline(&[(150.0, 10.0), (150.0, 110.0)])]));
            Ok(())
        })
        .unwrap();
        s.execute("type.attachToPath", json!({"layer": id})).unwrap();
        id
    }

    /// The Type Path of a text layer: what "typePath" addresses.
    fn type_path_of(s: &Session, id: u64) -> photocraft_doc::Path {
        let l = s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap();
        let LayerContent::Text(t) = &l.content else { panic!("not a text layer") };
        crate::type_extra_cmds::type_path(t).expect("the text is on a path")
    }

    /// A copy must take the components from the path a cut edits. A text layer's Type Path is
    /// its own path: the copy took the layer's vector mask instead, and a cut removed a
    /// component from the mask while the Type Path kept it — the clipboard and the edit
    /// disagreed.
    #[test]
    fn a_type_path_is_copied_from_the_path_a_cut_edits() {
        let mut s = session();
        let id = text_layer_with_a_type_path(&mut s);
        // A vector mask on the same layer: without "typePath" the mask is the layer's path.
        s.execute("layer.vectorMask.add", json!({"layer": id, "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [30, 10], [30, 30], [10, 30]]}]}}))
            .unwrap();
        let expected = type_path_of(&s, id);
        let mask = |s: &Session| s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().vector_mask.as_ref().unwrap().path.clone();
        let mask_before = mask(&s);
        s.execute("path.copy", json!({"name": "layer", "layer": id, "typePath": true, "subpaths": [0]})).unwrap();
        let clip = s.path_clipboard.as_ref().expect("the copy");
        assert_eq!(clip.path.subpaths.len(), 1);
        assert_eq!(clip.path.subpaths[0].knots[0].anchor, expected.subpaths[0].knots[0].anchor, "the copy holds the Type Path's component, not the mask's");
        // The cut addresses the same path: the Type Path has one subpath and cannot lose it,
        // so the cut is refused — and the mask it would have cut instead stays as it is.
        assert!(
            s.execute("path.cut", json!({"name": "layer", "layer": id, "typePath": true, "subpaths": [0]})).is_err(),
            "a Type Path cannot lose its only component"
        );
        assert_eq!(mask(&s), mask_before, "the mask is untouched");
    }

    /// A Type Path that is asked for by name and is gone is refused: the vector mask on the
    /// same layer is a different path, and the components would land in the wrong one.
    #[test]
    fn an_explicit_type_path_that_is_gone_is_refused() {
        let mut s = session();
        let id = text_layer_with_a_type_path(&mut s);
        s.execute("layer.vectorMask.add", json!({"layer": id, "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [30, 10], [30, 30], [10, 30]]}]}}))
            .unwrap();
        // The type leaves the path: the Type Path is gone.
        s.execute("type.detachFromPath", json!({})).unwrap();
        assert!(
            s.execute("path.copy", json!({"name": "layer", "layer": id, "typePath": true, "subpaths": [0]})).is_err(),
            "a Type Path that is gone is not the vector mask"
        );
        assert!(s.path_clipboard.is_none(), "the refused copy leaves the clipboard alone");
    }

    /// The Type Path stays the Type Path: a vector mask that appears after the copy does not
    /// take the components back.
    ///
    /// The copy asks for "layer" while the layer has no vector mask yet — the Type Path is
    /// then the layer's only path, and the copy takes it. The mask comes afterwards: the
    /// stored parameters must still name the Type Path.
    ///
    /// The paste lands there, and the engine refuses it: a type follows one path, so an
    /// appended component would be a second one. The refusal is the point — the components
    /// must not end up in the mask instead.
    #[test]
    fn the_copied_type_path_does_not_land_in_a_later_mask() {
        let mut s = session();
        let id = text_layer_with_a_type_path(&mut s);
        // The copy without "typePath": the layer has no vector mask, so "layer" is the Type Path.
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [0]})).unwrap();
        // The layer gets a vector mask: "layer" would now address the mask.
        s.execute("layer.vectorMask.add", json!({"layer": id, "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [30, 10], [30, 30], [10, 30]]}]}}))
            .unwrap();
        let mask = |s: &Session| s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().vector_mask.as_ref().unwrap().path.clone();
        let mask_before = mask(&s);
        let r = s.execute("path.paste", json!({}));
        assert!(r.is_err(), "the Type Path refuses the appended component: a type follows one path");
        assert_eq!(mask(&s), mask_before, "the mask did not take the components");
        assert_eq!(type_path_of(&s, id).subpaths.len(), 1, "the Type Path kept its one path");
    }

    /// The components return to the path they were copied from: the layer is resolved when the
    /// copy happens, not when the paste resolves "layer" against the layer that is active then.
    #[test]
    fn the_copied_components_return_to_the_layer_they_came_from() {
        let mut s = session();
        let a = two_rects(&mut s);
        // The copy addresses the active layer, as the Path Selection tool does: the layer's id
        // is not in the request, so the clipboard must remember which layer it was.
        s.execute("path.copy", json!({"name": "layer", "subpaths": [1]})).unwrap();
        // Another shape becomes the active layer.
        let b = s.execute("shape.create", json!({"kind": "rect", "rect": [100, 100, 40, 40], "fill": "#00ff00"})).unwrap()["layer"].as_u64().unwrap();
        s.execute("layer.select", json!({"layer": b})).unwrap();
        s.execute("path.paste", json!({})).unwrap();
        assert_eq!(shape_path(&s, a).subpaths.len(), 3, "the copy went back to the layer it came from");
        assert_eq!(shape_path(&s, b).subpaths.len(), 1, "the layer that happens to be active is untouched");
    }

    /// A locked layer's vector mask is not editable: the cut reaches the path without the lock
    /// check the shape branch has.
    #[test]
    fn a_locked_layers_vector_mask_is_not_cut() {
        let mut s = session();
        let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        s.execute("layer.vectorMask.add", json!({"layer": id, "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [30, 10], [30, 30], [10, 30]]}]}}))
            .unwrap();
        s.execute("layer.select", json!({"layer": id})).unwrap();
        s.execute("layer.lockLayers", json!({"all": true})).unwrap();
        let mask = |s: &Session| s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().vector_mask.as_ref().unwrap().path.clone();
        let before = mask(&s);
        assert!(s.execute("path.cut", json!({"name": "layer", "layer": id, "subpaths": [0]})).is_err(), "a locked layer's mask is not cut");
        assert_eq!(mask(&s), before, "the mask is untouched");
        assert!(s.path_clipboard.is_none(), "a refused cut leaves the clipboard alone");
    }

    /// A component's "join" continues its head: an operation override applies to the heads, so
    /// the contours stay one component. An override on every subpath separated them and the
    /// rendering filled the hole.
    #[test]
    fn a_paste_keeps_the_joined_contours_of_its_components() {
        let mut s = session();
        s.execute(
            "path.set",
            json!({"name": "Source", "path": {"subpaths": [
                {"closed": true, "knots": [[20, 20], [60, 20], [60, 60], [20, 60]]},
                {"closed": true, "op": "join", "knots": [[30, 30], [50, 30], [50, 50], [30, 50]]},
            ]}}),
        )
        .unwrap();
        s.execute("path.copy", json!({"name": "Source", "subpaths": [0, 1]})).unwrap();
        assert_eq!(s.path_clipboard.as_ref().unwrap().path.subpaths.len(), 2, "the clip holds the component");
        s.execute("path.set", json!({"name": "Target", "path": {"subpaths": [{"closed": true, "knots": [[100, 20], [140, 20], [140, 60], [100, 60]]}]}}))
            .unwrap();
        s.execute("path.paste", json!({"name": "Target", "op": "combine"})).unwrap();
        let target = s.active().unwrap().doc.paths.iter().find(|q| q.name == "Target").unwrap().path.clone();
        assert_eq!(target.subpaths.len(), 3);
        assert_eq!(target.subpaths[2].op, photocraft_doc::vector::PathOp::Join, "the joining contour keeps its operation");
        assert_eq!(target.components().len(), 2, "the pasted component stays one component");
    }

    /// A path may hold 4096 knots: a paste that would exceed it is refused before the document
    /// and the clipboard change.
    #[test]
    fn a_paste_that_would_exceed_the_knot_budget_is_refused() {
        let mut s = session();
        let knots: Vec<serde_json::Value> = (0..3000).map(|i| json!([i, 0])).collect();
        s.execute("path.set", json!({"name": "Source", "path": {"subpaths": [{"closed": false, "knots": knots}]}})).unwrap();
        s.execute("path.copy", json!({"name": "Source", "subpaths": [0]})).unwrap();
        let before = s.active().unwrap().doc.paths.iter().find(|q| q.name == "Source").unwrap().path.clone();
        assert!(s.execute("path.paste", json!({"name": "Source"})).is_err(), "the merged path would exceed the knot budget");
        assert_eq!(s.active().unwrap().doc.paths.iter().find(|q| q.name == "Source").unwrap().path, before, "the refused paste changes no path");
        assert!(s.path_clipboard.is_some(), "the clipboard survives the refusal");
    }

    /// A new saved path is validated like every other path: one over the knot budget is not
    /// saved (the targeted paste checks the merged path, this one the pasted path alone).
    #[test]
    fn a_new_saved_path_is_validated() {
        let mut s = session();
        // A path one knot over the budget (4096 knots).
        let points: Vec<(f64, f64)> = (0..4097).map(|i| (i as f64, 0.0)).collect();
        s.path_clipboard = Some(crate::PathClip { path: photocraft_doc::Path::new(vec![photocraft_doc::vector::Subpath::polyline(&points)]), source: None });
        assert!(s.execute("path.paste", json!({"center": [10.0, 10.0]})).is_err(), "the new path would exceed the knot budget");
        assert!(s.active().unwrap().doc.paths.is_empty(), "no path was saved");
        assert!(s.path_clipboard.is_some(), "the clipboard survives the refusal");
    }

    /// The operation override is read before the destination is chosen: an unknown operation is
    /// an error wherever the components land, and a new path has no destination to override.
    #[test]
    fn an_operation_override_is_refused_wherever_it_cannot_apply() {
        let mut s = session();
        let id = two_rects(&mut s);
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [0]})).unwrap();
        // A centred paste becomes a new saved path: the operation is unknown there, too.
        assert!(s.execute("path.paste", json!({"center": [100.0, 50.0], "op": "bogus"})).is_err(), "the unknown operation is refused");
        assert!(s.execute("path.paste", json!({"center": [100.0, 50.0], "op": "combine"})).is_err(), "a new path takes no operation override");
        assert!(s.active().unwrap().doc.paths.is_empty(), "no path was saved");
        assert!(s.path_clipboard.is_some(), "the clipboard survives the refusal");
        // A destination that takes the override still gets it.
        s.execute("path.set", json!({"name": "Sister", "path": {"subpaths": [{"closed": true, "knots": [[150, 20], [190, 20], [190, 60], [150, 60]]}]}}))
            .unwrap();
        s.execute("path.paste", json!({"name": "Sister", "op": "subtract"})).unwrap();
        let saved = s.active().unwrap().doc.paths.iter().find(|q| q.name == "Sister").unwrap();
        assert_eq!(saved.path.subpaths[1].op, photocraft_doc::vector::PathOp::Subtract, "the override applies to the appended component");
    }

    /// The destination's fill rule renders the appended contours: a component with a hole
    /// (EvenOdd) pasted into a NonZero path would fill the hole. The destination's rule stays
    /// as it is, so the append is refused instead of changing the geometry.
    #[test]
    fn a_paste_across_fill_rules_is_refused() {
        let mut s = session();
        let id = two_rects(&mut s);
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [0]})).unwrap();
        // The copied component is filled EvenOdd; the shape's path is filled NonZero.
        let mut clip = s.path_clipboard.take().expect("the component is on the path clipboard");
        clip.path.fill_rule = photocraft_doc::vector::FillRule::EvenOdd;
        s.path_clipboard = Some(clip);
        let before = shape_path(&s, id);
        assert!(s.execute("path.paste", json!({"name": "layer", "layer": id})).is_err(), "the append across fill rules is refused");
        assert_eq!(shape_path(&s, id), before, "the refused paste changes no path");
        assert!(s.path_clipboard.is_some(), "the clipboard survives the refusal");
    }

    /// A pixel Copy job is still running: its result is the newer clipboard, and it takes the
    /// path clipboard when it lands. A copy or a cut now would be lost with it, so both are
    /// refused while the job runs.
    #[test]
    fn a_running_copy_job_keeps_the_path_clipboard() {
        let mut s = session();
        let id = two_rects(&mut s);
        s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [0]})).unwrap();
        let clip = s.path_clipboard.clone().expect("the component is on the path clipboard");
        // A pixel copy runs in the background, as a large copy does.
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        s.start_job(
            "edit.copy",
            json!({}),
            "Copy",
            false,
            move |_ctx| {
                let _ = rx.recv();
                Ok(())
            },
            |_s, _| Ok(json!({})),
        )
        .unwrap();
        assert!(s.execute("path.copy", json!({"name": "layer", "layer": id, "subpaths": [1]})).is_err(), "the copy is refused while the job runs");
        assert!(s.execute("path.cut", json!({"name": "layer", "layer": id, "subpaths": [1]})).is_err(), "the cut is refused while the job runs");
        assert_eq!(s.path_clipboard.as_ref(), Some(&clip), "the clipboard survives the refusal");
        assert_eq!(shape_path(&s, id).subpaths.len(), 2, "the refused cut changes no path");
        tx.send(()).unwrap();
    }
}
