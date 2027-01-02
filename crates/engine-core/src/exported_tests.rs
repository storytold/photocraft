use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

fn path_in(dir: &tempfile::TempDir, name: &str) -> String {
    dir.path().join(name).to_string_lossy().into_owned()
}

fn edited() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

fn last_export(s: &Session) -> Option<(String, bool)> {
    s.active().unwrap().last_export().map(|(path, unchanged)| (path.to_owned(), unchanged))
}

#[test]
fn an_export_is_current_until_the_document_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = path_in(&dir, "photo.png");
    let mut s = edited();
    assert_eq!(last_export(&s), None);
    s.execute("file.export.quickExport", json!({"path": path})).unwrap();
    assert_eq!(last_export(&s), Some((path.clone(), true)));
    assert!(s.active().unwrap().is_dirty(), "an export is no save");

    s.execute("select.all", json!({})).unwrap();
    assert_eq!(last_export(&s), Some((path.clone(), true)), "a selection is no change");
    s.execute("layer.new.layer", json!({})).unwrap();
    assert_eq!(last_export(&s), Some((path.clone(), false)));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(last_export(&s), Some((path, true)), "Undo is back at what was exported");

    s.saved_to(path_in(&dir, "photo.psd"));
    assert_eq!(last_export(&s), None, "the save holds everything");
}

/// What leaves a saved document unmodified leaves an exported one as exported, also when nothing else holds the
/// document that was exported any more: the history was purged, or the document was changed in place.
#[test]
fn an_export_stays_current_over_what_is_no_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = path_in(&dir, "photo.png");
    let mut s = edited();
    s.execute("layer.groupLayers", json!({"name": "group"})).unwrap();
    s.execute("file.export.quickExport", json!({"path": path})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setExpanded", json!({"layer": group.0})).unwrap();
    assert_eq!(last_export(&s), Some((path.clone(), true)), "the Layers panel shows a group open or closed");
    s.execute("image.analysis.rulerTool", json!({"start": [0, 0], "end": [4, 4]})).unwrap();
    assert_eq!(last_export(&s), Some((path.clone(), true)), "a line was measured");
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.purge.histories", json!({})).unwrap();
    assert_eq!(last_export(&s), Some((path.clone(), true)), "the history that held the exported state is gone");

    // Undo and Redo between states that differ in what is no edit.
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.setExpanded", json!({"layer": group.0})).unwrap();
    s.execute("image.analysis.rulerTool", json!({"start": [0, 0], "end": [2, 2]})).unwrap();
    for command in ["edit.undo", "edit.redo", "edit.undo"] {
        s.execute(command, json!({})).unwrap();
        assert_eq!(last_export(&s), Some((path.clone(), true)), "{command}");
    }

    // Back over an edit and a selection in one move, then the states after it go.
    let selected = s.active().unwrap().history.past_len();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert_eq!(last_export(&s), Some((path.clone(), false)));
    s.execute("history.selectState", json!({"state": selected})).unwrap();
    s.execute("edit.purge.histories", json!({})).unwrap();
    assert_eq!(last_export(&s), Some((path, true)));
}

/// The history joins the steps of an action, and one that changed nothing brings back the document from before it.
#[test]
fn an_action_that_only_exports_leaves_the_export_current() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};

    let dir = tempfile::tempdir().unwrap();
    let path = path_in(&dir, "photo.png");
    let mut s = edited();
    let export = ActionStep::new("file.export.quickExport", json!({"path": path}));
    let steps = vec![ActionStep::new("select.all", json!({})), export, ActionStep::new("select.deselect", json!({}))];
    s.actions_mut().list.push(Action::new("Export", steps)).unwrap();
    s.execute("actions.play", json!({"action": "Export"})).unwrap();
    assert_eq!(last_export(&s), Some((path, true)));
}

/// Moved pixels are in no document until they are dropped, so an export just before lacks the move.
#[test]
fn moved_pixels_are_a_change_before_they_are_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let path = path_in(&dir, "photo.png");
    let mut s = edited();
    s.edit("square", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(1, 1, 5, 5), &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.all", json!({})).unwrap();
    s.execute("file.export.quickExport", json!({"path": path})).unwrap();
    s.execute("select.float", json!({"dx": 2})).unwrap();
    assert_eq!(last_export(&s), Some((path, false)));
}

#[test]
fn only_a_finished_export_of_the_whole_image_counts() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = edited();
    std::fs::create_dir(dir.path().join("taken.png")).unwrap();
    s.execute("file.export.quickExport", json!({"path": path_in(&dir, "taken.png")})).unwrap_err();
    s.execute("file.export.share", json!({"path": path_in(&dir, "shared.jpg")})).unwrap();
    s.execute("file.export.saveForWebLegacy", json!({"format": "png24"})).unwrap();
    assert_eq!(last_export(&s), None, "a failed export, a temporary file and an estimate leave nothing to rely on");

    let path = path_in(&dir, "web.png");
    s.execute("file.export.saveForWebLegacy", json!({"format": "png24", "path": path})).unwrap();
    assert_eq!(last_export(&s), Some((path, true)));
}

#[test]
fn a_file_exported_over_counts_only_for_the_later_document() {
    let dir = tempfile::tempdir().unwrap();
    let path = path_in(&dir, "photo.png");
    let mut s = edited();
    s.execute("file.export.quickExport", json!({"path": path})).unwrap();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let same_file = path_in(&dir, "./photo.png");
    s.execute("file.export.quickExport", json!({"path": same_file})).unwrap();
    assert_eq!(last_export(&s), Some((same_file, true)));
    s.set_active(0);
    assert_eq!(last_export(&s), None, "the file no longer holds the first document");

    for (command, params) in [("file.saveACopy", json!({"path": path})), ("layer.quickExportAsPng", json!({"path": path}))] {
        s.set_active(0);
        s.execute("file.export.quickExport", json!({"path": path})).unwrap();
        s.set_active(1);
        s.execute(command, params).unwrap();
        s.set_active(0);
        assert_eq!(last_export(&s), None, "{command} wrote over the file");
    }

    // A failed write can have replaced the file already, so it counts as one that did.
    s.execute("file.export.quickExport", json!({"path": path})).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    s.set_active(1);
    s.execute("file.export.quickExport", json!({"path": path})).unwrap_err();
    s.set_active(0);
    assert_eq!(last_export(&s), None);
}
