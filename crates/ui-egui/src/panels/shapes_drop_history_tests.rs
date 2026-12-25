//! #31961: a shape dropped from the Shapes panel is one History step named "Make Shape from Path"; placing it
//! another way from the panel keeps "New Shape Layer".

use craft::keymap::Mods;
use serde_json::json;

use super::{Act, PresetEvent, PresetKey, SHAPES, panel_act};
use crate::PhotocraftApp;

/// An app with one custom shape, "Tri".
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [50, 80]]}]}})).unwrap();
    app.run("edit.defineCustomShape", json!({"name": "Tri"})).unwrap();
    app
}

/// Runs what the Shapes panel does for `event`: how many steps it added, and the name of the last.
fn steps_of(app: &mut PhotocraftApp, event: PresetEvent<PresetKey>) -> (usize, Option<String>) {
    let before = app.session.active().unwrap().history.past_len();
    let Some(Act::Run(command, params)) = panel_act(app, SHAPES, &event) else { panic!("{event:?} runs no command") };
    app.run(&command, params).unwrap();
    let d = app.session.active().unwrap();
    (d.history.past_len() - before, d.history.undo_label().map(str::to_owned))
}

#[test]
fn a_drop_from_the_panel_is_one_make_shape_from_path_step() {
    let mut app = app();
    let key = PresetKey::Item("Tri".into());
    let drop = PresetEvent::drop_at(key.clone(), egui::pos2(100.0, 100.0), Mods::default());
    assert_eq!(steps_of(&mut app, drop), (1, Some("Make Shape from Path".into())));
    assert_eq!(steps_of(&mut app, PresetEvent::activate(key, Mods::default())), (1, Some("New Shape Layer".into())));
}
