//! Several paths selected in the Paths panel (#29911), and Free Transform on them (#28380).
//!
//! `ui.selected_path` stays the target path, the first one selected: every command that acts on one path uses it. The
//! others are kept beside it and hold only while that same path is the target, so any code that targets another path or
//! none needs to know nothing about them.

use super::{PhotocraftApp, Value, json};
use crate::direct_select::PathRef;
use photocraft_doc::vector::Path;

/// The paths selected with the target path. Only saved paths and the work path can be selected together.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AlsoSelectedPaths {
    /// The target path they were selected with: `ui.selected_path` and `ui.selected_path_saved`.
    target: (String, bool),
    /// Their names for the engine's `"paths"` lists, never the target's: `"work"` or a saved path's name.
    names: Vec<String>,
}

impl AlsoSelectedPaths {
    /// Whether the path they were selected with is still the target.
    fn holds(&self, app: &PhotocraftApp) -> bool {
        app.ui.selected_path.as_ref() == Some(&self.target.0) && app.ui.selected_path_saved == self.target.1
    }
}

/// The name of a saved path or the work path in the engine's `"paths"` lists, where "layer" is always a saved path and
/// "work" never is: a saved path called exactly that has none.
fn listed_name(app: &PhotocraftApp, key: &PathRef) -> Option<String> {
    match key {
        PathRef::Work => Some("work".into()),
        PathRef::Saved(i) => app.session.active()?.doc.paths.get(*i).map(|p| p.name.clone()).filter(|name| name != "work"),
        _ => None,
    }
}

/// The path a name in a `"paths"` list stands for, if the active document has it.
fn listed_path<'a>(app: &'a PhotocraftApp, name: &str) -> Option<(PathRef, &'a Path)> {
    let doc = &app.session.active()?.doc;
    if name == "work" {
        return doc.work_path.as_ref().map(|p| (PathRef::Work, p));
    }
    doc.paths.iter().enumerate().find(|(_, p)| p.name == name).map(|(i, p)| (PathRef::Saved(i), &p.path))
}

/// The paths selected with the target path that are still in the document; none when the target changed since.
pub(crate) fn also_selected(app: &PhotocraftApp) -> impl Iterator<Item = (PathRef, &Path)> {
    let names = app.ui.also_selected_paths.as_ref().filter(|also| also.holds(app)).map_or(&[][..], |also| &also.names);
    names.iter().filter_map(|name| listed_path(app, name))
}

/// [`also_selected`], less the saved paths whose name the single-path commands read as the work path ("Work Path", any
/// case of "work"): `path.moveAnchors`, `path.set` and the other edits of one path name their path by that name alone, so
/// they would change the real work path. The tools that edit and hit-test the paths selected together take these; the
/// `"paths"` lists of Free Transform and the trash button tell the two apart and take every one.
pub(crate) fn also_editable(app: &PhotocraftApp) -> impl Iterator<Item = (PathRef, &Path)> {
    let doc = app.session.active().map(|st| &st.doc);
    also_selected(app).filter(move |(key, _)| match key {
        PathRef::Saved(i) => doc.and_then(|doc| doc.paths.get(*i)).is_some_and(|p| !photocraft_engine::vector_cmds::is_work(Some(&p.name))),
        _ => true,
    })
}

/// The target path when it is a saved path or the work path.
pub(super) fn target_row(app: &PhotocraftApp) -> Option<PathRef> {
    match app.ui.selected_path.as_deref()? {
        "layer" if !app.ui.selected_path_saved => None,
        name => listed_path(app, name).map(|(key, _)| key),
    }
}

/// Selects `keys`, two rows or more of the Paths panel, to which a Cmd/Ctrl-click or Space added `added`. The target path
/// stays the target while it is among them, else the first of them is. A layer's own path is not selected with others:
/// clicked in addition it is selected alone, and a range leaves it out.
pub(super) fn select(app: &mut PhotocraftApp, keys: &[PathRef], added: Option<PathRef>) {
    if let Some(PathRef::Layer(_)) = added {
        super::paths_panel::select_one(app, added);
        drop_unselected_anchors(app, &[]);
        return;
    }
    let listed: Vec<(PathRef, String)> = keys.iter().filter_map(|key| Some((*key, listed_name(app, key)?))).collect();
    let target = target_row(app).filter(|target| listed.iter().any(|(key, _)| key == target)).or_else(|| listed.first().map(|(key, _)| *key));
    super::paths_panel::select_one(app, target);
    let Some(name) = target.and_then(|key| listed_name(app, &key)) else {
        drop_unselected_anchors(app, &[]);
        return;
    };
    let mut names: Vec<String> = Vec::new();
    for (_, other) in listed {
        if other != name && !names.contains(&other) {
            names.push(other);
        }
    }
    // Selecting the Work Path ends the hide from Make Selection (#6079), beside another path too.
    if names.iter().any(|name| name == "work") {
        app.ui.hidden_work_path = None;
    }
    app.ui.also_selected_paths = (!names.is_empty()).then_some(AlsoSelectedPaths { target: (name, app.ui.selected_path_saved), names });
    let kept: Vec<PathRef> = also_selected(app).map(|(key, _)| key).chain(target_row(app)).collect();
    drop_unselected_anchors(app, &kept);
}

/// Clears Direct Selection's selection when it is on a saved path or the work path that is not among `kept`, the paths
/// still selected in the Paths panel. Its owner compares only the target path's name, so a segment or anchors selected on
/// a path taken out of the selection would stay valid while the paths the tools edit no longer hold that path.
pub(super) fn drop_unselected_anchors(app: &mut PhotocraftApp, kept: &[PathRef]) {
    if let Some(target @ (PathRef::Saved(_) | PathRef::Work)) = app.ui.direct_selection.target
        && !kept.contains(&target)
    {
        app.ui.direct_selection = crate::direct_select::DirectSelection::default();
    }
}

/// Forgets the other selected paths once their target is no longer selected or is gone, and each of them that is gone,
/// so selecting the target again later, or a new path with an old name, does not bring them back.
pub(crate) fn forget_stale(app: &mut PhotocraftApp) {
    let Some(mut also) = app.ui.also_selected_paths.take() else { return };
    if also.holds(app) && listed_path(app, &also.target.0).is_some() {
        also.names.retain(|name| listed_path(app, name).is_some());
        app.ui.also_selected_paths = (!also.names.is_empty()).then_some(also);
    }
}

/// The paths selected together as they are once the path `key`, one of them, is called `text`; `None` when it is not.
pub(super) fn renamed(app: &PhotocraftApp, key: &PathRef, text: &str) -> Option<AlsoSelectedPaths> {
    let old = listed_name(app, key)?;
    // The rename of one path reads a saved path called like the work path as the work path: it renames that one, so
    // this row stays as it is and the paths selected together keep their names.
    if matches!(key, PathRef::Saved(_)) && photocraft_engine::vector_cmds::is_work(Some(&old)) {
        return None;
    }
    let mut also = app.ui.also_selected_paths.clone().filter(|also| also.holds(app))?;
    if target_row(app).as_ref() == Some(key) {
        // Only a saved path called "layer" is told apart from the layer's own path, as `select_one` records it.
        also.target = (text.to_owned(), text == "layer");
    } else {
        *also.names.iter_mut().find(|name| **name == old)? = text.to_owned();
    }
    Some(also)
}

/// Selects the paths of `also` again after a rename.
pub(super) fn reselect(app: &mut PhotocraftApp, also: AlsoSelectedPaths) {
    app.ui.selected_path = Some(also.target.0.clone());
    app.ui.selected_path_saved = also.target.1;
    app.ui.also_selected_paths = Some(also);
}

/// `path.delete`'s params for `rows` when there are several and each is a saved path or the work path.
pub(super) fn delete_params(app: &PhotocraftApp, rows: &[PathRef]) -> Option<Value> {
    let names = rows.iter().map(|key| listed_name(app, key)).collect::<Option<Vec<String>>>()?;
    (names.len() > 1).then(|| json!({ "paths": names }))
}

/// The selected paths Free Transform moves together, as one path to frame and draw, with `path.transform`'s params that
/// name them. `None` with fewer than two selected.
pub(super) fn transform_target(app: &PhotocraftApp) -> Option<(Value, Path)> {
    let mut also = also_selected(app).peekable();
    also.peek()?;
    let (_, target) = listed_path(app, app.ui.selected_path.as_deref()?)?;
    let mut whole = target.clone();
    let mut names = vec![app.ui.selected_path.clone()?];
    for (key, path) in also {
        whole.subpaths.extend(path.subpaths.iter().cloned());
        names.push(listed_name(app, &key)?);
    }
    whole.control_bounds()?;
    Some((json!({ "paths": names }), whole))
}
