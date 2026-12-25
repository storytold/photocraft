//! #33522: After Undo the Dodge tool's ⇧-click lightens a lone spot, with an earlier stroke left as well.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// Dodges a grey document: a click, a second click right of it, `between`, then a ⇧-click below the second one. Which
/// of the three clicks, the middle between the last two and the middle between the first and the last got lighter.
fn dodged(between: impl FnOnce(&mut PhotocraftApp)) -> [bool; 5] {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 200, "height": 200, "background": "white"})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Dodge);
    app.run("tools.setBrush", json!({"brush": {"size": 16, "hardness": 1.0}})).unwrap();
    app.sync_views();
    testing::shown(&mut app);
    let lightness = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        [(50, 50), (150, 50), (150, 150), (150, 100), (100, 100)].map(|(x, y)| surface.rgba(x, y)[0])
    };
    let before = lightness(&app);

    testing::click(&mut app, [50.0, 50.0], Modifiers::NONE);
    testing::click(&mut app, [150.0, 50.0], Modifiers::NONE);
    between(&mut app);
    testing::click(&mut app, [150.0, 150.0], Modifiers::SHIFT);

    let after = lightness(&app);
    std::array::from_fn(|i| after[i] > before[i])
}

#[test]
fn undo_ends_the_dodge_tools_line() {
    assert_eq!(dodged(|_| {}), [true, true, true, true, false], "without an Undo a line joins the last two clicks");
    let undo = |app: &mut PhotocraftApp| testing::key(app, Key::Z, Modifiers::COMMAND);
    assert_eq!(dodged(undo), [true, false, true, false, false], "undone: a lone spot beside the first click");
}
