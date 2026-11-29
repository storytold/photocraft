use craft::behavior::dock::PanelPlace;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::control;
use crate::panel_docking::{is_front, is_shown};
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Default::default())
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap_or_else(|error| panic!("{id}: {error}"));
}

fn assert_grouped(app: &PhotocraftApp) {
    let layout = app.ui.docking.layout();
    let notes = layout.place(&"notes".to_owned()).expect("Notes is in the workspace");
    assert!(matches!(notes, PanelPlace::Dock { .. }), "Notes is docked: {notes:?}");
    assert!(layout.group(&notes).is_some_and(|group| group.panels.iter().any(|panel| panel == "layerComps")), "Notes shares the Layer Comps group");
}

#[test]
fn window_notes_opens_in_the_layer_comps_group_in_every_builtin_workspace() {
    for workspace in ["essentials", "photography", "painting", "pixelArt", "graphicAndWeb", "motion"] {
        let mut app = app();
        invoke(&mut app, "window.workspace.select", json!({ "name": workspace }));
        assert!(!is_shown(&app, "notes"), "{workspace}: Notes starts closed");
        invoke(&mut app, "window.panel.notes", json!({ "show": true }));
        assert!(is_front(&app, "notes"), "{workspace}: opening Notes shows its panel");

        // In workspaces that start with this whole group closed, Layer Comps still joins Notes when opened second.
        invoke(&mut app, "window.panel.layerComps", json!({ "show": true }));
        assert_grouped(&app);
        invoke(&mut app, "window.panel.notes", json!({ "show": true }));
        invoke(&mut app, "window.panel.closeGroup", json!({ "panel": "notes" }));
        assert!(!is_shown(&app, "notes") && !is_shown(&app, "layerComps"), "{workspace}: Close Tab Group closes both panels");
    }
}

#[test]
fn making_a_note_opens_the_docked_panel_and_requests_the_caret() {
    let mut app = app();
    app.run("file.new", json!({ "width": 200, "height": 120 })).unwrap();
    app.ui.tool = Tool::Note;
    let answer = control(&mut app, "ui.pointer", json!({ "events": [{ "kind": "down", "x": 80, "y": 60 }, { "kind": "up", "x": 80, "y": 60 }] }));
    assert_eq!(answer["ok"], true);
    assert!(is_front(&app, "notes"));
    assert_grouped(&app);
    assert_eq!(app.ui.analysis.note_selected, Some(0));
    assert!(app.ui.analysis.focus_note_text, "the docked panel is asked to focus the new note");
}

#[test]
fn a_saved_floating_notes_panel_keeps_its_placement() {
    let mut original = app();
    invoke(&mut original, "window.panel.notes", json!({ "show": true }));
    invoke(&mut original, "window.panel.float", json!({ "panel": "notes", "x": 50, "y": 80, "width": 300, "height": 340 }));
    invoke(&mut original, "window.panel.close", json!({ "panel": "notes" }));

    let saved = crate::dock::snapshot(&original);
    let mut restored = app();
    crate::dock::apply(&mut restored, &saved);
    assert!(!is_shown(&restored, "notes"));
    invoke(&mut restored, "window.panel.notes", json!({ "show": true }));
    assert!(matches!(restored.ui.docking.layout().place(&"notes".to_owned()), Some(PanelPlace::Floating { .. })));
}
