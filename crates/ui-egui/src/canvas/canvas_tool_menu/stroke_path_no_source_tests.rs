//! #29338: Stroke Path with Clone Stamp or Healing Brush and no source point says in plain words how
//! to set one, and changes nothing. With a source set, both tools stroke the path.

use serde_json::json;

use super::pen_dialogs::stroke;
use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    let knots = json!([[20, 20], [80, 20], [50, 80]]);
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    app
}

#[test]
fn without_a_source_the_refusal_is_in_plain_words_and_with_one_the_path_is_stroked() {
    for tool in ["cloneStamp", "healingBrush"] {
        let mut app = app();
        let params = json!({"name": "work", "tool": tool, "simulatePressure": false});
        let before = app.session.active().unwrap().revision;

        let message = stroke(&mut app, params.clone()).unwrap_err();
        assert!(message.starts_with("No source point is set."), "{tool}: {message}");
        assert!(message.contains("-click"), "{tool}: {message}");
        assert!(!message.contains("paint.") && !message.contains('`'), "{tool}: {message}");
        assert_eq!(app.session.active().unwrap().revision, before, "{tool}: nothing changes");

        app.run("cloneSource.set", json!({"source": [10, 10]})).unwrap();
        let before = app.session.active().unwrap().revision;
        stroke(&mut app, params).unwrap();
        assert_ne!(app.session.active().unwrap().revision, before, "{tool}: the path is stroked");
    }
}
