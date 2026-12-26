//! A new vector mask is the selected path in the Paths panel, an empty one too (#30661).

use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn an_empty_vector_mask_becomes_the_selected_path() {
    let path = json!({"subpaths": [{"knots": [[4, 4], [20, 4], [20, 20]]}]});
    for (command, before) in [("layer.vectorMask.revealAll", "Saved"), ("layer.vectorMask.hideAll", "work")] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("path.set", json!({"name": "Saved", "path": path})).unwrap();
        app.run("path.set", json!({"path": path})).unwrap();
        app.ui.selected_path = Some(before.into());
        let paths = |app: &PhotocraftApp| {
            let doc = &app.session.active().unwrap().doc;
            (doc.paths.clone(), doc.work_path.clone())
        };
        let kept = paths(&app);
        assert!(kept.0.len() == 1 && kept.1.is_some(), "a saved path and a work path");

        app.run(command, json!({})).unwrap();

        assert_eq!(app.ui.selected_path.as_deref(), Some("layer"), "{command} with {before} selected");
        assert!(paths(&app) == kept, "{command} leaves the other paths alone");
    }
}
