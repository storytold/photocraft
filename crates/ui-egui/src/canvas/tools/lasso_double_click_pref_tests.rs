//! #36331: Preferences › Tools › Double-click closes lasso outlines reaches the lasso tools on the canvas. By default a
//! double-click closes the Polygonal Lasso's outline into a selection. With the preference off the outline stays open
//! through the double-click, and Enter closes it. Driven through the real canvas; the preference is set by its command.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// 800 x 600 with the Polygonal Lasso, three vertices clicked and a double-click on a fourth point. `closes` sets the
/// preference; `None` leaves it as a new profile has it.
fn double_clicked(closes: Option<bool>) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    if let Some(closes) = closes {
        app.run("prefs.set", json!({"path": "tools.doubleClickClosesLassoOutlines", "value": closes})).unwrap();
    }
    app.ui.tool = Tool::PolygonLasso;
    for at in [[100.0, 100.0], [300.0, 100.0], [300.0, 300.0]] {
        testing::click(&mut app, at, Modifiers::NONE);
    }
    testing::double_click(&mut app, [120.0, 300.0], Modifiers::NONE);
    app
}

fn selected(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|state| state.doc.selection.is_some())
}

#[test]
fn the_preference_decides_whether_a_double_click_closes_the_polygonal_lasso() {
    let default = double_clicked(None);
    assert!(selected(&default), "by default the double-click closes the outline into a selection");
    assert!(!default.canvas_tools.selection.outline_open());

    let mut off = double_clicked(Some(false));
    assert!(off.canvas_tools.selection.outline_open(), "off: the outline is still open after the double-click");
    assert!(!selected(&off), "and nothing is selected yet");
    testing::key(&mut off, Key::Enter, Modifiers::NONE);
    assert!(selected(&off), "Enter closes it");
    assert!(!off.canvas_tools.selection.outline_open());
}
