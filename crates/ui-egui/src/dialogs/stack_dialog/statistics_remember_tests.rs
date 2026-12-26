use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::{open, open_statistics};
use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::{fields, set};

#[test]
fn statistics_keeps_only_the_last_confirmed_mode_and_alignment_after_close() {
    // Give Auto-Align two matching images with distinct landmarks.
    let dir = tempfile::tempdir().unwrap();
    let mut source = photocraft_engine::Session::new();
    source.execute("file.new", json!({"width": 96, "height": 72, "background": "#606060"})).unwrap();
    source
        .edit("texture", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for k in 0..40 {
                let (x, y, v) = ((k * 37) % 88, (k * 23) % 66, (k % 7) as f32 / 6.0);
                surface.fill_rect(photocraft_geom::Rect::new(x, y, x + 3 + k % 5, y + 2 + k % 4), &[v, 1.0 - v, 0.5, 1.0]);
            }
            Ok(())
        })
        .unwrap();
    for name in ["a.png", "b.png"] {
        source.execute("file.saveACopy", json!({"path": dir.path().join(name)})).unwrap();
    }

    let mut h = harness(app());
    let id = open_statistics(h.state_mut());
    set(h.state_mut(), id, "files", json!({"files": [], "folder": dir.path(), "useFolder": true})).unwrap();
    set(h.state_mut(), id, "mode", json!("maximum")).unwrap();
    set(h.state_mut(), id, "align", json!(true)).unwrap();
    h.run_steps(3);
    h.get_by_label("OK").click();
    h.run_steps(4);
    h.state_mut().run("file.close", json!({"save": false})).unwrap();
    assert!(h.state().session.documents().is_empty());

    for escape in [false, true] {
        let id = open_statistics(h.state_mut());
        h.run_steps(3);
        let values = fields(h.state(), id);
        assert_eq!(values.text("mode"), Some("maximum"));
        assert_eq!(values.bool("align"), Some(true));
        assert!(!values.bool("files.useFolder").unwrap_or(false));
        assert!(values.text("files.folder").unwrap_or_default().is_empty());
        assert!(values.list("files").is_none_or(|list| list.is_empty()));
        // Align is greyed without two listed files, so change it in Folder mode.
        set(h.state_mut(), id, "files", json!({"files": [], "folder": dir.path(), "useFolder": true})).unwrap();
        h.run_steps(3);
        set(h.state_mut(), id, "mode", json!("range")).unwrap();
        set(h.state_mut(), id, "align", json!(false)).unwrap();
        if escape {
            h.key_press(egui::Key::Escape);
        } else {
            h.get_by_label("Cancel").click();
        }
        h.run_steps(3);
        assert!(h.state().framework.dialogs.stack().top().is_none());
    }
    let id = open_statistics(h.state_mut());
    h.run_steps(3);
    assert_eq!(fields(h.state(), id).text("mode"), Some("maximum"));
    assert_eq!(fields(h.state(), id).bool("align"), Some(true));
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    let id = open(h.state_mut());
    assert_eq!(fields(h.state(), id).bool("align"), Some(false), "Load Layers has its own defaults");
}
