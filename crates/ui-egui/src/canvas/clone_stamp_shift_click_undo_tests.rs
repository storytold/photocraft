//! #33271: After Undo the Clone Stamp's ⇧-click clones a lone dab, with an earlier stroke left as well.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// Clones from the black left half onto the white right half: a click, a second click below it, `between`, then a
/// ⇧-click right of the second one. Which of the three clicks, the middle between the last two and the middle between
/// the first and the last are black.
fn cloned(between: impl FnOnce(&mut PhotocraftApp)) -> [bool; 5] {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 400, "height": 200, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 200})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    crate::tool_memory::select(&mut app, Tool::CloneStamp);
    app.run("tools.setBrush", json!({"brush": {"size": 16, "hardness": 1.0}})).unwrap();
    app.sync_views();
    testing::shown(&mut app);

    testing::click(&mut app, [50.0, 50.0], Modifiers::ALT);
    testing::click(&mut app, [250.0, 50.0], Modifiers::NONE);
    testing::click(&mut app, [250.0, 150.0], Modifiers::NONE);
    between(&mut app);
    testing::click(&mut app, [350.0, 150.0], Modifiers::SHIFT);

    let st = app.session.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    [(250, 50), (250, 150), (350, 150), (300, 150), (300, 100)].map(|(x, y)| surface.rgba(x, y)[0] < 0.1)
}

#[test]
fn undo_ends_the_clone_stamps_line() {
    assert_eq!(cloned(|_| {}), [true, true, true, true, false], "without an Undo a line joins the last two clicks");
    let undo = |app: &mut PhotocraftApp| testing::key(app, Key::Z, Modifiers::COMMAND);
    assert_eq!(cloned(undo), [true, false, true, false, false], "undone: a lone dab beside the first click");
}
