//! Copy, Cut and Paste of path components (#7321, #33233). With Path Selection, Edit › Copy copies the selected
//! components, and Edit › Paste adds them to the targeted path in place, as in the reference
//! application: pasted on a shape layer, they become more components of its path instead of a new
//! layer. The copy is kept beside the pixel clipboard with that clipboard's revision, so the app
//! can tell which of the two was copied last.

use photocraft_doc::{LayerContent, Path, PathOp};
use serde_json::{Value, json};

use photocraft_vector::edit;

use super::{anchor_list, edit_path};
use crate::vector_cmds::{bad, is_work, layer_id, path_json};
use crate::{Result, Session};

/// The `name` a command targets; `typePath` is refused (a Type Path holds one subpath).
fn target_name<'a>(cmd: &str, p: &'a Value) -> Result<&'a str> {
    if p.get("typePath").and_then(Value::as_bool) == Some(true) {
        return Err(bad(cmd, "a Type Path takes no pasted components"));
    }
    match p.get("name") {
        Some(v) => v.as_str().ok_or_else(|| bad(cmd, "`name` must be a path name, \"work\" or \"layer\"")),
        None => Ok("work"),
    }
}

/// The path `p` names, read only: the Work Path, a saved path, or a layer's shape path or vector mask.
fn source(s: &Session, cmd: &str, p: &Value) -> Result<Path> {
    let name = target_name(cmd, p)?;
    let st = s.active().ok_or_else(|| bad(cmd, "no active document"))?;
    // A saved path called "layer" comes with `saved` (#21546).
    let path = if crate::vector_cmds::names_layer(p) {
        let l = st.doc.layer(layer_id(s, p)?).ok_or_else(|| bad(cmd, "no such layer"))?;
        match &l.content {
            LayerContent::Shape(sh) => Some(&sh.path),
            _ => l.vector_mask.as_ref().map(|v| &v.path),
        }
    } else if is_work(Some(name)) {
        st.doc.work_path.as_ref()
    } else {
        st.doc.paths.iter().find(|q| q.name == name).map(|q| &q.path)
    };
    path.cloned().ok_or_else(|| bad(cmd, format!("no path \"{name}\"")))
}

fn copy_components(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.copyComponents";
    let heads = p.get("subpaths").and_then(Value::as_array).filter(|a| !a.is_empty()).ok_or_else(|| bad(CMD, "`subpaths` must list component starts"))?;
    let path = source(s, CMD, p)?;
    let components = path.components();
    let mut picked = vec![false; components.len()];
    for value in heads {
        let head = value.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(CMD, "each component start must be a subpath index"))?;
        let i = components.binary_search_by_key(&head, |r| r.start).map_err(|_| bad(CMD, format!("no component starts at subpath {head}")))?;
        if let Some(v) = picked.get_mut(i) {
            *v = true;
        }
    }
    let components = keep_copy(s, &path, &picked);
    Ok(json!({ "components": components }))
}

/// Makes the `picked` components of `path` (one flag each, in order) the copy Paste adds; how many there are.
fn keep_copy(s: &mut Session, path: &Path, picked: &[bool]) -> usize {
    let components = path.components();
    // The whole-path fill rule and invert flag stay with the source: a Work Path made from the
    // copy starts with the defaults, and a path pasted into keeps its own.
    let mut copy = Path::new(Vec::new());
    for (range, _) in components.iter().zip(picked).filter(|(_, v)| **v) {
        let start = copy.subpaths.len();
        copy.subpaths.extend(path.subpaths.get(range.clone()).unwrap_or_default().iter().cloned());
        // A component pasted after others keeps the operation it draws with: the first component
        // always combines, and a stored Join would fold it into the component before it.
        if let Some(sp) = copy.subpaths.get_mut(start) {
            sp.op = match path.effective_op(range.start) {
                PathOp::Join => PathOp::Combine,
                op => op,
            };
        }
    }
    let count = picked.iter().filter(|v| **v).count();
    s.path_clipboard = Some((copy, s.clipboard.revision()));
    s.path_clipboard_overtaken = false;
    count
}

/// Edit > Cut with anchors selected (#33233): the components that have one are copied, as Copy takes them, and
/// the anchors go with their segments, as with Delete; one History step.
fn cut_anchors(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.cutAnchors";
    const STEP: &str = "Cut Path";
    let anchors = anchor_list(CMD, p)?;
    let before = source(s, CMD, p)?;
    let mut after = before.clone();
    let left = edit::delete_anchors_and_segments(&mut after, &anchors).map_err(|e| bad(CMD, e))?;
    let on_layer = crate::vector_cmds::names_layer(p);
    if on_layer {
        let id = layer_id(s, p)?;
        let locks = s.active().ok_or_else(|| bad(CMD, "no active document"))?.doc.effective_locks(id);
        if locks.all || locks.pixels {
            return Err(bad(CMD, "layer has no editable shape path or vector mask"));
        }
        if after.is_empty() {
            return Err(bad(CMD, "cannot remove the last component of a shape path or vector mask"));
        }
    }
    let mut r = if after.is_empty() && !on_layer && is_work(Some(target_name(CMD, p)?)) {
        // Nothing is left of the Work Path: it goes, as with Path Selection's Delete. A saved path stays listed, empty.
        let delete = crate::commands::find("path.delete").ok_or_else(|| bad(CMD, "the Work Path cannot be removed"))?;
        (delete.run)(s, &json!({ "name": "work" }))?;
        if let Some(st) = s.active_mut() {
            st.history.set_current_label(STEP);
        }
        json!({ "name": "work", "path": path_json(&after) })
    } else {
        edit_path(s, CMD, p, STEP, |path| {
            path.subpaths = after.subpaths;
            Ok(())
        })?
    };
    let mut cut = vec![false; before.subpaths.len()];
    for [subpath, _] in &anchors {
        if let Some(v) = cut.get_mut(*subpath) {
            *v = true;
        }
    }
    let picked: Vec<bool> = before.components().into_iter().map(|c| cut.get(c).is_some_and(|c| c.contains(&true))).collect();
    keep_copy(s, &before, &picked);
    if let Some(o) = r.as_object_mut() {
        o.insert("anchors".into(), json!(left));
    }
    Ok(r)
}

fn paste_components(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.pasteComponents";
    let name = target_name(CMD, p)?.to_owned();
    let copy =
        s.path_clipboard.as_ref().map(|(path, _)| path.clone()).filter(|c| !c.subpaths.is_empty()).ok_or_else(|| bad(CMD, "no path components copied"))?;
    let heads: Vec<usize> = copy.components().into_iter().map(|r| r.start).collect();
    if crate::vector_cmds::names_layer(p) {
        let id = layer_id(s, p)?;
        let st = s.active().ok_or_else(|| bad(CMD, "no active document"))?;
        let layer = st.doc.layer(id).ok_or_else(|| bad(CMD, "no such layer"))?;
        let locks = st.doc.effective_locks(id);
        if locks.all || locks.pixels || (!matches!(layer.content, LayerContent::Shape(_)) && layer.vector_mask.is_none()) {
            return Err(bad(CMD, "layer has no editable shape path or vector mask"));
        }
    }
    // No Work Path yet: the components make one, as the Pen's first path does.
    let create = is_work(Some(&name)) && s.active().is_some_and(|st| st.doc.work_path.is_none());
    let (mut r, start) = if create {
        let path = s.edit("Paste Path", |doc, _| {
            doc.work_path = Some(copy.clone());
            Ok(path_json(&copy))
        })?;
        (json!({ "name": name, "path": path }), 0)
    } else {
        let mut start = 0;
        let r = edit_path(s, CMD, p, "Paste Path", |path| {
            start = path.subpaths.len();
            path.subpaths.extend(copy.subpaths.iter().cloned());
            Ok(())
        })?;
        (r, start)
    };
    if let Some(o) = r.as_object_mut() {
        o.insert("subpaths".into(), json!(heads.iter().map(|h| h + start).collect::<Vec<_>>()));
    }
    Ok(r)
}

/// Is the path components copy newer than the pixel clipboard: no pixels were copied since? An
/// empty pixel clipboard holds nothing newer when the image that was there came before the
/// components (an imported image that went stale was dropped), so they stay the copy then; not
/// when pixels were copied after them and then dropped ([`pixels_clipboard_clearing`]).
pub fn components_copied_last(s: &Session) -> bool {
    !s.path_clipboard_overtaken && s.path_clipboard.as_ref().is_some_and(|(_, revision)| s.clipboard.is_none() || *revision == s.clipboard.revision())
}

/// Call before the pixel clipboard is emptied other than by Purge: pixels copied after the
/// components, which are about to go, still make the components the older copy.
pub fn pixels_clipboard_clearing(s: &mut Session) {
    if s.path_clipboard.as_ref().is_some_and(|(_, revision)| *revision != s.clipboard.revision()) {
        s.path_clipboard_overtaken = true;
    }
}

pub(super) fn specs() -> [crate::commands::CommandSpec; 3] {
    use crate::commands::CommandSpec;
    [
        CommandSpec {
            id: "path.copyComponents",
            label: "Copy",
            menu: &[],
            shortcut: None,
            params: r#"{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"|"layer"="work" (a saved path, the Work Path, or a shape path or vector mask),"layer":id? (with "layer"),"subpaths":[i,…] (the first subpath of each component to copy)} → {components} (Path Selection's Copy: the components, with their operations, are kept for path.pasteComponents)"#,
            enabled: crate::vector_cmds::has_doc,
            run: copy_components,
            journal: true,
        },
        CommandSpec {
            id: "path.cutAnchors",
            label: "Cut Path",
            menu: &[],
            shortcut: None,
            params: r#"{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"|"layer"="work" (a saved path, the Work Path, or a shape path or vector mask),"layer":id? (with "layer"),"anchors":[[subpath,knot],…]} → {name,path,anchors} (Cut with path anchors selected: the components they are on are kept for path.pasteComponents, and the anchors go with their segments, one History step; a saved path may end up empty, a Work Path with nothing left goes, a shape path or vector mask keeps at least one anchor; anchors lists those left of the subpaths that were cut)"#,
            enabled: crate::vector_cmds::has_doc,
            run: cut_anchors,
            journal: true,
        },
        CommandSpec {
            id: "path.pasteComponents",
            label: "Paste",
            menu: &[],
            shortcut: None,
            params: r#"{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"|"layer"="work" (a saved path, the Work Path (made when there is none), or a shape path or vector mask),"layer":id? (with "layer")} → {name,path,subpaths} (Path Selection's Paste: the copied components are added in place after the path's own, one History step; subpaths lists the first subpath of each pasted component)"#,
            enabled: crate::vector_cmds::has_doc,
            run: paste_components,
            journal: true,
        },
    ]
}
