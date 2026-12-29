//! #11806: a double-click inside a pending Perspective Crop quad commits it, in one "Perspective Crop" history
//! state; a double-click on a corner or edge midpoint handle (#11801) or outside does nothing, and a single click leaves the quad as it was.

use craft::behavior::kurbo::Point;
use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::testing::{click, shown};

const QUAD: [[f64; 2]; 4] = [[100.0, 50.0], [300.0, 50.0], [300.0, 250.0], [100.0, 250.0]];
/// The same box flipped on one axis (wound the other way): it still applies, mirrored.
const MIRRORED: [[f64; 2]; 4] = [[300.0, 50.0], [100.0, 50.0], [100.0, 250.0], [300.0, 250.0]];

fn set_quad(app: &mut PhotocraftApp, quad: [[f64; 2]; 4]) {
    app.canvas_tools.perspective.tool.set(Some(quad.map(|[x, y]| Point::new(x, y))));
    shown(app);
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// A double-click well after the clicks before it, so it is no triple one.
fn double_click(app: &mut PhotocraftApp, at: [f64; 2]) {
    app.canvas_tools.frames.as_mut().expect("a frame ran").advance(1.0);
    crate::canvas::testing::double_click(app, at, Modifiers::NONE);
}

#[test]
fn only_a_double_click_inside_the_quad_and_off_its_handles_commits_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PerspectiveCrop;
    app.ui.extras.snap = false;
    set_quad(&mut app, QUAD);
    let before = steps(&app);
    click(&mut app, [200.0, 150.0], Modifiers::NONE);
    assert_eq!((quad(&app), steps(&app)), (Some(QUAD), before), "a single click inside leaves it");
    for (at, place) in [([20.0, 20.0], "outside"), (QUAD[0], "on a corner handle"), ([200.0, 250.0], "on an edge midpoint handle")] {
        double_click(&mut app, at);
        assert_eq!((quad(&app), steps(&app)), (Some(QUAD), before), "a double-click {place} does nothing");
    }
    double_click(&mut app, [200.0, 150.0]);
    assert!(!pending(&app), "committed");
    assert_eq!(steps(&app), before + 1);
    let st = app.session.active().unwrap();
    assert_eq!(st.history.undo_label(), Some("Perspective Crop"));
    assert!(st.doc.size.width < 400 && st.doc.size.height < 300, "cropped to the quad");

    app.run("edit.undo", json!({})).unwrap();
    set_quad(&mut app, MIRRORED);
    double_click(&mut app, [150.0, 100.0]);
    assert!(!pending(&app), "the mirrored quad is committed too");
    assert_eq!(steps(&app), before + 1);
}
