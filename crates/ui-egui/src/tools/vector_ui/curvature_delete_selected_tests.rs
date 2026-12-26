//! #12696: Delete while a path is being drawn with the Curvature Pen removes the anchor that was
//! clicked, not the last one.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

#[test]
fn delete_while_drawing_removes_the_clicked_anchor() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::CurvaturePen;
    app.ui.tool_options.vector_mode = craft::draw::ui::VectorMode::Path;
    let drawn = [[100.0, 300.0], [250.0, 150.0], [400.0, 300.0], [550.0, 150.0], [700.0, 300.0]];
    for at in drawn {
        testing::click(&mut app, at, Modifiers::NONE);
    }
    let canvas = crate::panels::region_versions::canvas(&app);
    testing::click(&mut app, drawn[2], Modifiers::NONE);
    assert_ne!(crate::panels::region_versions::canvas(&app), canvas, "the canvas is drawn again with the clicked anchor selected");
    testing::key(&mut app, egui::Key::Delete, Modifiers::NONE);
    assert!(app.ui.pen.is_some(), "the path is still being drawn");
    testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);

    let path = app.session.active().unwrap().doc.work_path.clone().expect("Esc keeps the path");
    let anchors: Vec<_> = path.subpaths.iter().flat_map(|sp| sp.knots.iter().map(|k| [k.anchor.x, k.anchor.y])).collect();
    assert_eq!(anchors, [drawn[0], drawn[1], drawn[3], drawn[4]]);
}
