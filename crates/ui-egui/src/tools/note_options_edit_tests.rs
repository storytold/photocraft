//! #11790: with a note selected, the Note tool's Author and Color edit that note ("Note Author", "Note Color") and
//! leave the tool's defaults alone; with none selected they set the defaults for new notes, and the bar shows the
//! defaults again once nothing is selected.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::*;

const BLUE: [f32; 3] = [0.25, 0.5, 1.0];

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 200 × 100 document with one note (no author, blue) at 20,20, and the Note tool.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.run("notes.add", json!({"x": 20, "y": 20, "author": "", "color": BLUE})).unwrap();
    app.ui.tool = Tool::Note;
    app
}

fn select(app: &mut PhotocraftApp, i: usize) {
    crate::analysis::select_note(app, Some(i));
    show_note_options(app, i);
}

/// The options bar alone, rendered through the real host.
fn harness(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1400.0, 120.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            crate::panels::options_bar(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(4);
    h
}

fn has_fonts(h: &H) -> bool {
    h.ctx.fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into())))
}

/// Puts the keyboard in the Author field.
fn focus_author(h: &mut H) {
    h.get_by_role_and_label(Role::TextInput, "Author").click();
    h.run_steps(2);
}

/// Types `text` into the focused field.
fn type_text(h: &mut H, text: &str) {
    h.event(egui::Event::Text(text.into()));
    h.run_steps(2);
}

fn enter(h: &mut H) {
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn undo_label(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

fn note(app: &PhotocraftApp, i: usize) -> photocraft_doc::Note {
    app.session.active().unwrap().doc.notes[i].clone()
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01)
}

/// Opens the bar's Color Picker on the colour the bar shows, sets `hex` (none: leaves it) and presses OK.
fn pick(app: &mut PhotocraftApp, hex: Option<&str>) {
    let shown = app.ui.analysis.note_color;
    let id = crate::color_picker_ui::open_for_target(app, "noteColor", "Color", shown).unwrap();
    if let Some(hex) = hex {
        crate::color_picker_ui::testing::set_color(app, id, hex);
    }
    crate::dialogs::testing::confirm(app, id).unwrap();
}

#[test]
fn enter_in_author_re_authors_the_selected_note() {
    let mut app = app();
    select(&mut app, 0);
    let before = steps(&app);
    let mut h = harness(app);
    if !has_fonts(&h) {
        return;
    }
    focus_author(&mut h);
    type_text(&mut h, "Tester");
    assert_eq!(note(h.state(), 0).author, "", "typing alone doesn't commit");
    enter(&mut h);
    let app = h.state();
    assert_eq!(note(app, 0).author, "Tester");
    assert_eq!(steps(app), before + 1, "one history step");
    assert_eq!(undo_label(app).as_deref(), Some("Note Author"));
    assert_eq!(app.ui.analysis.note_default_author, "", "the tool default is untouched");
}

#[test]
fn with_nothing_selected_the_bar_shows_and_sets_the_defaults() {
    let mut app = app();
    // A selected note's values are shown while it is selected …
    select(&mut app, 0);
    assert!(close(app.ui.analysis.note_color, BLUE));
    // … and the defaults come back once nothing is selected.
    crate::analysis::select_note(&mut app, None);
    let mut h = harness(app);
    if !has_fonts(&h) {
        return;
    }
    assert_eq!(h.state().ui.analysis.note_author, "");
    assert!(!close(h.state().ui.analysis.note_color, BLUE), "the default colour, not the last note's");
    // Typing an Author with nothing selected sets the default, with no history step.
    let before = steps(h.state());
    focus_author(&mut h);
    type_text(&mut h, "Ann");
    enter(&mut h);
    assert_eq!(h.state().ui.analysis.note_default_author, "Ann");
    assert_eq!(steps(h.state()), before, "no history step");
    assert_eq!(note(h.state(), 0).author, "", "no note changed");
}

#[test]
fn ok_in_the_picker_recolours_the_selected_note_or_sets_the_default() {
    let mut app = app();
    select(&mut app, 0);
    let (before, default) = (steps(&app), app.ui.analysis.note_default_color);
    pick(&mut app, Some("#80c0ff"));
    assert!(close(note(&app, 0).color.to_rgb(), [128.0 / 255.0, 192.0 / 255.0, 1.0]), "{:?}", note(&app, 0).color.to_rgb());
    assert_eq!(steps(&app), before + 1);
    assert_eq!(undo_label(&app).as_deref(), Some("Note Color"));
    assert_eq!(app.ui.analysis.note_default_color, default, "the tool default is untouched");

    let mut app = self::app();
    let before = steps(&app);
    pick(&mut app, Some("#ff8000"));
    assert!(close(app.ui.analysis.note_default_color, [1.0, 128.0 / 255.0, 0.0]));
    assert_eq!(steps(&app), before, "no history step");
    assert!(close(note(&app, 0).color.to_rgb(), BLUE), "no note changed");
}

#[test]
fn ok_on_the_unchanged_colour_leaves_the_note_alone() {
    let mut app = app();
    app.run("notes.set", json!({"index": 0, "color": [0.251, 0.5, 1.0]})).unwrap();
    select(&mut app, 0);
    let (before, finer) = (steps(&app), note(&app, 0).color.to_rgb());
    pick(&mut app, None);
    assert_eq!(note(&app, 0).color.to_rgb(), finer, "the note's finer colour is kept");
    assert_eq!(steps(&app), before, "no \"Note Color\" step");
}

#[test]
fn a_new_note_takes_the_values_shown_in_the_bar() {
    // Made while the blue note is selected: blue, as in the reference application.
    let mut app = app();
    select(&mut app, 0);
    create_note(&mut app, 120.0, 60.0).unwrap();
    assert!(close(note(&app, 1).color.to_rgb(), BLUE));
}

#[test]
fn notes_set_names_a_single_field_change() {
    let mut app = app();
    for (p, want) in [
        (json!({"index": 0, "author": "A"}), "Note Author"),
        (json!({"index": 0, "color": "#102030"}), "Note Color"),
        (json!({"index": 0, "author": "B", "color": "#203040"}), "Edit Note"),
        (json!({"index": 0, "text": "hi"}), "Edit Note"),
        (json!({"index": 0, "x": 40, "y": 30}), "Move Note"),
    ] {
        app.run("notes.set", p.clone()).unwrap();
        assert_eq!(undo_label(&app).as_deref(), Some(want), "{p}");
    }
}

#[test]
fn enter_on_an_unchanged_author_runs_nothing() {
    let mut app = app();
    select(&mut app, 0);
    let before = steps(&app);
    let mut h = harness(app);
    if !has_fonts(&h) {
        return;
    }
    focus_author(&mut h);
    enter(&mut h);
    assert_eq!(steps(h.state()), before, "no history step");
}

#[test]
fn switching_documents_shows_and_edits_that_documents_selected_note() {
    let mut app = app();
    app.run("notes.set", json!({"index": 0, "author": "Ann"})).unwrap();
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.run("notes.add", json!({"x": 20, "y": 20, "author": "Bob", "color": [1.0, 0.0, 0.0]})).unwrap();
    // Note 0 of each document is selected, then the second document comes to the front.
    select(&mut app, 0);
    assert!(app.session.set_active(0));
    select(&mut app, 0);
    assert!(app.session.set_active(1));
    let before = steps(&app);
    let mut h = harness(app);
    if !has_fonts(&h) {
        return;
    }
    assert_eq!(h.state().ui.analysis.note_author, "Bob", "the bar shows this document's note");
    assert!(close(h.state().ui.analysis.note_color, [1.0, 0.0, 0.0]));
    focus_author(&mut h);
    enter(&mut h);
    assert_eq!(note(h.state(), 0).author, "Bob", "the other document's author doesn't overwrite it");
    assert_eq!(steps(h.state()), before, "no history step");
}

/// A selected note whose author and colour change under the bar (undo, redo, a recorded action) shows the committed
/// values, not the ones it loaded when it was selected.
#[test]
fn undo_and_redo_show_the_notes_committed_author_and_colour_in_the_bar() {
    let mut app = app();
    select(&mut app, 0);
    app.run("notes.set", json!({"index": 0, "author": "Tester", "color": [1.0, 0.0, 0.0]})).unwrap();
    let mut h = harness(app);
    if !has_fonts(&h) {
        return;
    }
    assert_eq!(h.state().ui.analysis.note_author, "Tester", "the edit shows");
    assert!(close(h.state().ui.analysis.note_color, [1.0, 0.0, 0.0]));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().ui.analysis.note_author, "", "undo shows the restored author");
    assert!(close(h.state().ui.analysis.note_color, BLUE), "undo shows the restored colour");
    h.state_mut().run("edit.redo", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().ui.analysis.note_author, "Tester", "redo shows the author again");
}

/// CodeRabbit on #12216: an Author field that has the keyboard but holds no typing is no draft. An undo shows the
/// restored author in it, and an Enter then reapplies nothing.
#[test]
fn undo_with_the_untouched_author_field_focused_shows_the_restored_author() {
    let mut app = app();
    select(&mut app, 0);
    app.run("notes.set", json!({"index": 0, "author": "Tester"})).unwrap();
    let mut h = harness(app);
    if !has_fonts(&h) {
        return;
    }
    focus_author(&mut h);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().ui.analysis.note_author, "", "the restored author shows");
    let before = steps(h.state());
    enter(&mut h);
    assert_eq!(note(h.state(), 0).author, "", "Enter does not reapply the undone author");
    assert_eq!(steps(h.state()), before, "no history step");
}

/// What is being typed in the Author field is a draft: a refresh of the committed values leaves it.
#[test]
fn a_refresh_after_undo_keeps_the_author_draft() {
    let mut app = app();
    select(&mut app, 0);
    app.run("notes.set", json!({"index": 0, "author": "Tester"})).unwrap();
    let mut h = harness(app);
    if !has_fonts(&h) {
        return;
    }
    focus_author(&mut h);
    type_text(&mut h, "x");
    let draft = h.state().ui.analysis.note_author.clone();
    assert_ne!(draft, "Tester", "the typing is in the bar");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().ui.analysis.note_author, draft, "the draft stays");
}
