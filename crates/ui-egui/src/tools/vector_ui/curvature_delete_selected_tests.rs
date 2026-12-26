//! #12696: Delete while a path is being drawn with the Curvature Pen removes the anchor that was
//! clicked, not the last one.

use craft::draw::ui::pen::BezierTool;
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

// What the draft keeps selected while an anchor goes from the middle, what the overlay shows selected under ⌘/Ctrl,
// and what Undo gives back after an arrow-key move of the first anchor.

const ANCHORS: [[f64; 2]; 5] = [[100.0, 300.0], [250.0, 150.0], [400.0, 300.0], [550.0, 150.0], [700.0, 300.0]];

fn drawing(anchors: &[[f64; 2]]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::CurvaturePen;
    app.ui.tool_options.vector_mode = craft::draw::ui::VectorMode::Path;
    for &at in anchors {
        testing::click(&mut app, at, Modifiers::NONE);
    }
    app
}

fn draft_anchors(app: &PhotocraftApp) -> Vec<[f64; 2]> {
    app.ui.pen.as_ref().expect("the path is still being drawn").triples().iter().map(|t| t[0]).collect()
}

/// The draft anchors the Direct Selection state holds selected.
fn selected_points(app: &PhotocraftApp) -> Vec<[f64; 2]> {
    let anchors = draft_anchors(app);
    let mut points: Vec<_> = app.ui.direct_selection.anchors.iter().map(|a| anchors[a[1]]).collect();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]));
    points
}

#[test]
fn deleting_an_earlier_anchor_keeps_the_ctrl_selection_on_the_same_anchors() {
    let mut app = drawing(&ANCHORS);
    testing::click(&mut app, ANCHORS[2], Modifiers::COMMAND);
    testing::click(&mut app, ANCHORS[3], Modifiers { shift: true, ..Modifiers::COMMAND });
    testing::modifiers(&mut app, Modifiers::NONE);
    assert_eq!(selected_points(&app), [ANCHORS[2], ANCHORS[3]], "the two anchors are selected with ⌘/Ctrl");
    testing::click(&mut app, ANCHORS[1], Modifiers::NONE);
    testing::key(&mut app, egui::Key::Delete, Modifiers::NONE);
    assert_eq!(draft_anchors(&app), [ANCHORS[0], ANCHORS[2], ANCHORS[3], ANCHORS[4]], "the clicked anchor went");
    assert_eq!(selected_points(&app), [ANCHORS[2], ANCHORS[3]], "the same two anchors stay selected");
}

#[test]
fn holding_ctrl_shows_the_clicked_anchor_selected_not_the_last() {
    let mut app = drawing(&ANCHORS);
    testing::click(&mut app, ANCHORS[2], Modifiers::NONE);
    testing::modifiers(&mut app, Modifiers::COMMAND);
    let shown = crate::direct_select::selection(&app, BezierTool::Direct);
    let at = |k: &craft::draw::ui::pen::KnotRef| draft_anchors(&app)[k.knot];
    assert_eq!(shown.anchors.iter().map(at).collect::<Vec<_>>(), [ANCHORS[2]], "the clicked anchor is the selected one");
}

#[test]
fn undo_after_finishing_gives_back_the_arrow_key_move_of_the_first_anchor() {
    let mut app = drawing(&ANCHORS[..3]);
    testing::click(&mut app, ANCHORS[0], Modifiers::ALT);
    for _ in 0..3 {
        testing::key(&mut app, egui::Key::ArrowRight, Modifiers::NONE);
    }
    let moved = draft_anchors(&app);
    assert_ne!(moved[0], ANCHORS[0], "an arrow key moved the first anchor");
    testing::key(&mut app, egui::Key::Enter, Modifiers::NONE);
    assert!(app.ui.pen.is_none(), "↩ finished the path");
    let app_ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &app_ctx, "edit.undo", json!({})).unwrap();
    assert_eq!(draft_anchors(&app), moved, "Undo gives the path back with the first anchor where the keys put it");
}
