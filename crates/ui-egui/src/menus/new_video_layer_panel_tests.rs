//! New Video Layer from File respects the current Timeline panel visibility (#31270).

use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use serde_json::json;

use crate::{PhotocraftApp, Services, panel_docking};

#[test]
fn only_replace_footage_opens_the_timeline_panel() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("frame1.png").to_string_lossy().into_owned();
    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
    app.run("file.new", json!({"width": 32, "height": 32, "background": "#ff0000"})).unwrap();
    app.run("file.saveACopy", json!({"path": path})).unwrap();
    let ctx = app.ctx().clone();
    let import = |app: &mut PhotocraftApp, command| {
        super::invoke(app, &ctx, command, json!({})).unwrap();
        files.answer(Picked::Paths(vec![path.clone().into()])).unwrap();
        app.poll_file_dialog();
        assert!(!app.ui.status_error, "{}", app.ui.status);
    };
    for (shown, clips) in [(false, 1), (true, 2)] {
        panel_docking::show_panel(&mut app, "timeline", Some(shown)).unwrap();
        import(&mut app, "layer.videoLayers.newVideoLayerFromFile");
        let doc = &app.session.active().unwrap().doc;
        assert!(doc.timeline.is_some());
        assert_eq!(doc.layers.iter().filter(|l| l.video.is_some()).count(), clips);
        assert_eq!(panel_docking::is_shown(&app, "timeline"), shown);
    }
    panel_docking::show_panel(&mut app, "timeline", Some(false)).unwrap();
    import(&mut app, "layer.videoLayers.replaceFootage");
    assert!(panel_docking::is_shown(&app, "timeline"));
}
