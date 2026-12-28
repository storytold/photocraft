//! #30498: Delete and Backspace on the canvas delete a selected group with its contents, without the group question.
//! `delete_group_alert_tests` covers the menu, which still asks.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};

#[test]
fn the_key_deletes_a_group_at_once_on_the_canvas_only() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    app.run("layer.new.layer", json!({"name": "Inside"})).unwrap();
    app.run("layer.groupLayers", json!({"name": "Folder"})).unwrap();
    let mut h = app_harness(app);
    h.hover_at(h.state().last_canvas_rect.center());
    h.run_steps(2);
    let names = |app: &PhotocraftApp| app.session.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l.name.clone()).collect::<Vec<_>>();
    let before = names(h.state());
    assert!(before.contains(&"Folder".to_owned()) && before.contains(&"Inside".to_owned()));

    for key in [Key::Delete, Key::Backspace] {
        let steps = h.state().session.active().unwrap().history.past_len();
        tap(&mut h, key, Modifiers::NONE);
        assert!(h.state().framework.dialogs.is_empty(), "{key:?} asks nothing");
        assert_eq!(names(h.state()), ["Background"], "{key:?}: the group goes with its contents");
        let history = &h.state().session.active().unwrap().history;
        assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Delete Layer")), "{key:?}");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.run_steps(2);
        assert_eq!(names(h.state()), before, "{key:?}: one undo brings both back");
    }

    // With the focus on the group's row in the Layers panel the key asks first, as Layer > Delete does.
    let row = crate::layers_panel_nodes::row(&h, "Folder").center();
    crate::layers_panel_nodes::click(&mut h, row, Modifiers::NONE);
    tap(&mut h, Key::Delete, Modifiers::NONE);
    assert!(!h.state().framework.dialogs.is_empty(), "the key in the Layers panel still asks");
    assert_eq!(names(h.state()), before);
}
