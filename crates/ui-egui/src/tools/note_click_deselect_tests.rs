use crate::{PhotocraftApp, canvas::ToolEvent, state::Tool};
use serde_json::json;

#[test]
fn clicking_the_selected_note_restores_tool_defaults_without_an_edit() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::Note;
    app.ui.analysis.note_default_author = "Editor".into();
    app.ui.analysis.note_default_color = [0.25, 0.5, 1.0];
    app.run("notes.add", json!({"x": 20, "y": 20, "author": "Reviewer"})).unwrap();
    let click = |app: &mut PhotocraftApp, x, end| {
        crate::canvas::tool_event(app, ToolEvent::Down { x, y: 22.0, pressure: 1.0 }, egui::Modifiers::NONE);
        crate::canvas::tool_event(app, ToolEvent::Up { x: end, y: 22.0 }, egui::Modifiers::NONE);
    };
    click(&mut app, 22.0, 22.0);
    assert_eq!(super::super::selected_note(&app), Some(0));
    click(&mut app, 22.0, 52.0);
    assert_eq!(super::super::selected_note(&app), Some(0));
    assert_eq!(app.session.active().unwrap().doc.notes[0].position, [50.0, 20.0]);
    let past = app.session.active().unwrap().history.past_len();
    click(&mut app, 52.0, 52.0);
    assert_eq!(super::super::selected_note(&app), None);
    assert_eq!(app.ui.analysis.note_author, "Editor");
    assert_eq!(app.ui.analysis.note_color, [0.25, 0.5, 1.0]);
    assert_eq!(app.session.active().unwrap().history.past_len(), past);
}
