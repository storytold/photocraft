//! Deleting a note with the Notes panel's trash selects the neighbouring note (#31273).

use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use crate::PhotocraftApp;

type H = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// The Notes panel over a document with notes "0", "1" and "2" (authors "author 0" to "author 2", each its own
/// colour), note `selected` selected.
fn panel(selected: usize) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
    for i in 0..3 {
        app.run(
            "notes.add",
            json!({"x": 10 * i + 5, "y": 10, "text": i.to_string(), "author": format!("author {i}"), "color": [0.2 * (i + 1) as f32, 0.1, 0.3]}),
        )
        .unwrap();
    }
    crate::analysis::select_note(&mut app, Some(selected));
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(400.0, 400.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::analysis::notes_panel::body(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(4);
    h
}

/// Clicks the trash, answering Yes if `asks`; returns the selected note's text.
fn trash(h: &mut H, asks: bool) -> Option<String> {
    h.get_by_label("Delete note").click();
    h.run_steps(3);
    let app = h.state_mut();
    let prompt = crate::dialogs::alerts::prompt_tagged::<crate::analysis::note_alerts::NoteQuestion>(app);
    assert_eq!(prompt.is_some(), asks, "the delete question");
    if let Some(id) = prompt {
        let ctx = app.ctx().clone();
        crate::dialogs::confirm(app, &ctx, id).unwrap();
    }
    h.run_steps(3);
    let app = h.state();
    crate::analysis::selected_note(app).map(|i| app.session.active().unwrap().doc.notes[i].text.clone())
}

/// The options bar shows the selected note's author and colour.
fn assert_options_follow_selection(h: &H, author: &str) {
    let app = h.state();
    let i = crate::analysis::selected_note(app).expect("a note is selected");
    let note = &app.session.active().unwrap().doc.notes[i];
    assert_eq!(note.author, author, "the selected note");
    assert_eq!(app.ui.analysis.note_author, author, "the options bar's author");
    assert_eq!(app.ui.analysis.note_color, note.color.to_rgb(), "the options bar's colour");
}

#[test]
fn the_trash_selects_the_next_note_or_the_previous_after_the_last() {
    let mut h = panel(0);
    assert_eq!(trash(&mut h, true).as_deref(), Some("1"));
    assert!(h.query_by_label("1 / 2").is_some());
    assert_options_follow_selection(&h, "author 1");

    let mut h = panel(2);
    assert_eq!(trash(&mut h, true).as_deref(), Some("1"));
    assert_options_follow_selection(&h, "author 1");
    assert_eq!(trash(&mut h, true).as_deref(), Some("0"));
    assert_options_follow_selection(&h, "author 0");
    assert_eq!(trash(&mut h, true), None, "no note is left");
}

#[test]
fn the_trash_selects_the_next_note_when_the_question_is_turned_off() {
    let mut h = panel(0);
    h.state_mut().session.edit_prefs(|prefs| {
        prefs.dialogs.insert(crate::analysis::note_alerts::DELETE_NOTE_PREF.into(), json!({"skip": true}));
    });
    assert_eq!(trash(&mut h, false).as_deref(), Some("1"));
    assert_options_follow_selection(&h, "author 1");
}
