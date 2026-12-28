//! #30844: Undo of View › Guides › Clear Selected Guides brings the guide back selected.

use serde_json::json;

use super::{select, selected};
use crate::PhotocraftApp;

/// A document with guides at V200, V500 and H300, V500 selected.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    for (orientation, position) in [("vertical", 200), ("vertical", 500), ("horizontal", 300)] {
        app.run("view.newGuide", json!({"orientation": orientation, "position": position})).unwrap();
    }
    select(&mut app, true, 1);
    app
}

fn menu(app: &mut PhotocraftApp, id: &str) {
    crate::menus::invoke(app, &egui::Context::default(), id, json!({})).unwrap();
}

/// The position of the selected guide, and whether both menu entries for it are enabled.
fn selection(app: &PhotocraftApp) -> (Option<f64>, bool) {
    let guide = selected(app);
    let enabled =
        ["view.editSelectedGuides", "view.clearSelectedGuides"].map(|id| crate::menus::menu_rows(app).iter().find(|row| row.command.id == id).unwrap().enabled);
    assert_eq!(enabled[0], enabled[1]);
    (guide.map(|(vertical, index)| if vertical { app.session.active().unwrap().doc.guides.vertical[index] } else { f64::NAN }), enabled[0])
}

#[test]
fn undo_of_clear_selected_guides_selects_the_guide_again() {
    let mut app = app();
    let steps = app.session.active().unwrap().history.past_len();
    menu(&mut app, "view.clearSelectedGuides");
    assert_eq!(selection(&app), (None, false), "nothing is selected right after it");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    app.session.undo();
    assert_eq!(selection(&app), (Some(500.0), true));
    assert_eq!(app.session.active().unwrap().history.past_len(), steps, "the selection is no step of its own");

    // It stays selected through the next edit, and Clear Selected Guides removes it again.
    app.run("layer.new.layer", json!({})).unwrap();
    assert_eq!(selection(&app), (Some(500.0), true));
    menu(&mut app, "view.clearSelectedGuides");
    assert_eq!(app.session.active().unwrap().doc.guides.vertical, [200.0]);
    app.session.undo();
    assert_eq!(selection(&app), (Some(500.0), true));
}

/// While the step stands, a guide made at the same place is another one, also once the step has left the history.
#[test]
fn a_new_guide_at_the_place_of_a_cleared_one_is_not_selected() {
    let mut app = app();
    menu(&mut app, "view.clearSelectedGuides");
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 500})).unwrap();
    assert_eq!(selection(&app), (None, false));
    app.run("edit.purge.histories", json!({})).unwrap();
    assert!(!app.session.active().unwrap().history.can_undo());
    assert_eq!(selection(&app), (None, false));
}
