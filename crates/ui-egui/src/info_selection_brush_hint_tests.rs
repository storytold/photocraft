//! The Info panel explains the Selection Brush while a document is open (#25439).

use egui::{Event, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::state::Tool;

const ACTION: &str = "Click and drag to mark an area with the Selection Brush.";
const OPTIONS: &str =
    if cfg!(target_os = "macos") { "Shift, Option and Command change the selection options." } else { "Shift, Alt and Ctrl change the selection options." };

fn has_line(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> bool {
    h.query_all_by_label(label).any(|node| node.accesskit_node().role() != egui::accesskit::Role::Status)
}

#[test]
fn info_shows_selection_brush_guidance_outside_the_canvas() {
    let mut session = photocraft_engine::Session::new();
    session.edit_prefs(|prefs| prefs.interface.language = "en".into());
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
    crate::tool_memory::select(&mut app, Tool::SelectionBrush);
    for panel in ["navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    let mut h = app_harness(app);
    assert!(has_line(&h, ACTION) && has_line(&h, OPTIONS));

    let canvas = h.state().last_canvas_rect.center();
    h.event(Event::PointerMoved(canvas));
    h.run_steps(4);
    assert!(has_line(&h, ACTION) && has_line(&h, OPTIONS), "over the canvas");
    h.event(Event::PointerMoved(Pos2::new(-10.0, -10.0)));
    h.run_steps(4);
    assert!(has_line(&h, ACTION) && has_line(&h, OPTIONS), "outside the canvas");

    crate::tool_memory::select(h.state_mut(), Tool::PolygonLasso);
    h.run_steps(4);
    assert!(!has_line(&h, ACTION) && !has_line(&h, OPTIONS), "another tool");
    assert!(has_line(&h, super::polygon_lasso_hint()), "the current tool has its own hint");
    crate::tool_memory::select(h.state_mut(), Tool::SelectionBrush);
    h.run_steps(4);
    assert!(has_line(&h, ACTION) && has_line(&h, OPTIONS));
    h.state_mut().run("file.close", json!({"save": false})).unwrap();
    h.run_steps(4);
    assert!(h.state().session.active().is_none());
    assert!(!has_line(&h, ACTION) && !has_line(&h, OPTIONS), "no document");
}
