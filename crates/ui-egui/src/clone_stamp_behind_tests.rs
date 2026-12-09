//! #12602: the Clone Stamp's Mode menu has Behind right after Dissolve and no Clear, greyed on
//! the Background. Picking it makes the next stroke carry `mode:"Behind"`; picking another mode
//! leaves it.

use craft::keymap::Mods;
use photocraft_color::BlendMode;
use serde_json::{Value, json};

use super::{Item, choose, current, enabled, engine_call, items};
use crate::PhotocraftApp;
use crate::state::Tool;

/// A 64 x 64 document with the Clone Stamp and a source, optionally on a layer above the
/// Background.
fn app(layer: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    if layer {
        app.run("layer.new.layer", json!({})).unwrap();
    }
    app.run("cloneSource.set", json!({"source": [8, 8]})).unwrap();
    app.ui.tool = Tool::CloneStamp;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app
}

/// The last journaled command.
fn last_call(app: &PhotocraftApp) -> (String, Value) {
    app.session.journal.last().cloned().unwrap()
}

#[test]
fn behind_is_after_dissolve_in_the_clone_menu() {
    let menu = items(Tool::CloneStamp);
    let behind = menu.iter().position(|item| *item == Item::Behind).expect("Behind");
    assert_eq!(menu[behind - 1], Item::Blend(BlendMode::Dissolve), "Behind follows Dissolve");
    assert!(!menu.contains(&Item::Clear), "no Clear");
    assert_eq!(menu, items(Tool::PatternStamp), "the same list as the Pattern Stamp");
    assert!(!items(Tool::HistoryBrush).contains(&Item::Behind), "the History Brush is separate");
    let app = app(true);
    assert_eq!(engine_call(&app, Tool::CloneStamp, Item::Behind), Some(("tools.setBrush", json!({"brush": {"mode": "Normal", "behind": true}}))));
}

#[test]
fn choosing_behind_sets_the_clone_brush_and_stroke_params() {
    let mut app = app(true);
    assert!(enabled(&app, Item::Behind));
    assert_eq!(current(&app, Tool::CloneStamp), Some(Item::Blend(BlendMode::Normal)));
    choose(&mut app, Item::Behind);
    assert!(app.session.tools.brush.behind);
    assert_eq!(last_call(&app), ("tools.setBrush".into(), json!({"brush": {"mode": "Normal", "behind": true}})));
    assert_eq!(current(&app, Tool::CloneStamp), Some(Item::Behind), "the checked row");
    assert_eq!(crate::retouch_ui::clone_params(&app).unwrap()["mode"], "Behind");

    let n = app.session.journal.len();
    choose(&mut app, Item::Blend(BlendMode::Multiply));
    assert_eq!(app.session.journal.len(), n + 1);
    assert_eq!(last_call(&app), ("tools.setBrush".into(), json!({"brush": {"mode": "Multiply", "behind": false}})));
    assert!(!app.session.tools.brush.behind);
    assert_eq!(current(&app, Tool::CloneStamp), Some(Item::Blend(BlendMode::Multiply)));
    assert_eq!(crate::retouch_ui::clone_params(&app).unwrap()["mode"], "Multiply");
}

/// A Healing stroke can be released after the user switches to the Clone Stamp: it must not carry
/// the Clone Stamp's Behind mode, which `paint.healingBrush` doesn't accept (#12602 review).
#[test]
fn a_healing_release_after_switching_to_the_clone_stamp_does_not_send_behind() {
    let mut app = app(true);
    app.run("paint.pencil", json!({"points": [[8, 8], [40, 40]], "size": 16, "color": "#ff0000"})).unwrap();
    choose(&mut app, Item::Behind);
    let n = app.session.journal.len();
    assert!(crate::retouch_ui::finish_stroke(&mut app, Tool::Healing, &[[24.0, 24.0, 1.0], [40.0, 24.0, 1.0]], Mods::NONE, false));
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(app.session.journal.len(), n + 1);
    let (command, params) = last_call(&app);
    assert_eq!(command, "paint.healingBrush");
    assert_ne!(params["mode"], "Behind");
}

#[test]
fn behind_is_greyed_on_the_background() {
    let mut app = app(false);
    assert!(!enabled(&app, Item::Behind));
    let n = app.session.journal.len();
    choose(&mut app, Item::Behind);
    assert_eq!(app.session.journal.len(), n, "a greyed row runs nothing");
    assert!(!app.session.tools.brush.behind);
    assert_eq!(crate::retouch_ui::clone_params(&app).unwrap()["mode"], "Normal");
}
