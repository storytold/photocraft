//! ⌘-hover measures whole layers, whatever the selection holds of them (#28920).

use craft::behavior::kurbo::Rect;
use serde_json::json;

use super::current;
use crate::PhotocraftApp;
use crate::state::Tool;

const A: Rect = Rect::new(100.0, 100.0, 300.0, 260.0);
const B: Rect = Rect::new(600.0, 400.0, 750.0, 520.0);
const OVER_A: Option<[f64; 2]> = Some([200.0, 180.0]);

/// The issue's document: 1000×800 with a white Background and layers A and B (top and active).
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800, "background": "white"})).unwrap();
    for (name, r) in [("A", A), ("B", B)] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        select(&mut app, r);
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.view.extras = true;
    app.ui.view.show.smart_guides = true;
    app
}

fn select(app: &mut PhotocraftApp, r: Rect) {
    app.run("select.rect", json!({"x": r.x0, "y": r.y0, "width": r.width(), "height": r.height(), "mode": "new"})).unwrap();
}

#[test]
fn a_selection_does_not_change_what_command_hover_measures() {
    let mut app = app();
    // Inside the active layer, across part of the hovered layer, and clear of both.
    for selection in [Rect::new(620.0, 420.0, 700.0, 480.0), Rect::new(150.0, 150.0, 350.0, 300.0), Rect::new(800.0, 600.0, 900.0, 700.0)] {
        select(&mut app, selection);
        assert_eq!(current(&mut app, OVER_A, true, false), Some((B, A)), "selection {selection:?}");
        // The outline of the active layer is drawn from this box.
        assert_eq!(app.move_distance.as_ref().and_then(|cache| cache.selected_bounds), Some([B.x0, B.y0, B.x1, B.y1]), "selection {selection:?}");
        let canvas = Rect::new(0.0, 0.0, 1000.0, 800.0);
        assert_eq!(current(&mut app, Some([500.0, 50.0]), true, false), Some((B, canvas)), "over empty canvas, selection {selection:?}");
    }
}

#[test]
fn a_selected_group_is_measured_whole_with_a_selection() {
    let mut app = app();
    app.run("layer.groupLayers", json!({"name": "G"})).unwrap();
    select(&mut app, Rect::new(620.0, 420.0, 700.0, 480.0));
    assert_eq!(current(&mut app, OVER_A, true, false), Some((B, A)));
}
