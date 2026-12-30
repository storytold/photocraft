//! New targets the saved row for the next Pen path (#31557).

use craft::draw::ui::VectorMode;
use craft::draw::ui::paths::{PathsEvent, PathsFooterButton};
use craft::keymap::Mods;

use super::paths_panel::apply;
use super::*;

#[test]
fn new_targets_the_new_path_and_the_pen_continues_there() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.sync_views();
    for name in ["Path 1", "Path 2"] {
        apply(&mut app, PathsEvent::footer(PathsFooterButton::New, vec![], Mods::default()));
        assert_eq!(app.ui.selected_path.as_deref(), Some(name));
        assert_eq!(app.session.active().unwrap().history.entries().last().map(String::as_str), Some("New Path"));
    }
    app.ui.tool = Tool::Pen;
    app.ui.tool_options.vector_mode = VectorMode::Path;
    app.ui.pen = Some(PenPath::corners(&[[10.0, 10.0], [80.0, 10.0], [80.0, 80.0]], capture_pen_owner(&app)));
    pen_commit(&mut app, true);
    let doc = &app.session.active().unwrap().doc;
    assert!(doc.paths[0].path.subpaths.is_empty());
    assert_eq!(doc.paths[1].path.subpaths.len(), 1);
    assert!(doc.work_path.is_none());
}
