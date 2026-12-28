//! BUG-TYPE-TOOL-UNCHANGED-EDIT-NO-HISTORY-STATE (#12050): ending a text edit that changed
//! nothing still adds one `Edit Type` history state.
//!
//! Measured in the reference application: click into an existing text layer, change nothing and
//! end the edit with Escape (when it commits), Ctrl+Enter, the Commit button or a click on the
//! canvas outside the text: one **Edit Type Layer** state is added and the layer is unchanged.
//! The Cancel button discards the session and adds no state. An edit that did change something
//! still gives one state, not two.

use craft::behavior::SelectionChange;
use craft::layers::ui::panel::{LayerSelect, LayersEvent};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

#[path = "layer_row_click_commit_history_tests.rs"]
mod layer_row_click_commit_history_tests;

/// A 400x200 document with one committed type layer: that layer active and the Type tool picked.
fn app() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.sync_views();
    let id = LayerId(app.run("type.create", json!({"text": "Hello", "size": 24, "x": 40, "y": 100})).unwrap()["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    app.ui.tool = Tool::Type;
    (app, id)
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

fn text_of(app: &PhotocraftApp, id: LayerId) -> String {
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(id).unwrap().content else {
        panic!("the layer is not a type layer");
    };
    t.text.clone()
}

/// [`text_of`] in document `doc`, active or not.
fn text_of_in(app: &PhotocraftApp, doc: usize, id: LayerId) -> String {
    let LayerContent::Text(t) = &app.session.documents()[doc].doc.layer(id).unwrap().content else {
        panic!("the layer is not a type layer");
    };
    t.text.clone()
}

fn first_size(app: &PhotocraftApp, id: LayerId) -> f32 {
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { return 0.0 };
    t.char_runs().first().map(|r| r.style.size_pt).unwrap_or_default()
}

/// Click into the existing layer: an edit session with nothing changed yet.
fn click_into(app: &mut PhotocraftApp, id: LayerId) {
    let ctx = crate::canvas::testing::ctx(app);
    crate::type_tool::edit_active(app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_ref().expect("the edit session is open");
    assert_eq!(ed.layer, id.0, "the session edits the layer");
    assert!(!ed.created, "it is an existing layer");
}

/// The Layers panel selecting several rows at once (its Shift-click range): one pass of panel
/// events, which sends `layer.select` with a `layers` list rather than a single `layer`.
fn select_rows(app: &mut PhotocraftApp, ids: &[LayerId]) {
    let ctx = app.ctx().clone();
    let event = LayersEvent::Select(LayerSelect::new(SelectionChange::Set(ids.to_vec()), None));
    crate::panels::layers_events::apply_layers_events(app, &ctx, vec![event]);
}

/// What ending the session with `how` left behind: exactly one state, named like any other edit
/// of an existing type layer, on an unchanged layer.
fn ended(app: &PhotocraftApp, id: LayerId, before: &[String], how: &str) {
    let after = history(app);
    assert!(app.ui.text_edit.is_none(), "{how}: the session ended");
    assert_eq!(after.len(), before.len() + 1, "{how}: exactly one new history state, in {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Edit Type Layer"), "{how}: the name other edits of an existing type layer carry");
    assert_eq!(text_of(app, id), "Hello", "{how}: the layer is unchanged");
}

/// Escape (with Preferences > Type > Use Escape to Commit on, the default), the Commit button and
/// Ctrl+Enter all end the session through `commit` / `commit_with`.
#[test]
fn an_unchanged_edit_records_one_edit_type_state_on_every_commit_path() {
    // How each gesture ends the session: Escape runs the plain `commit`, the Commit button and
    // Ctrl+Enter pass their held modifiers to `commit_with`.
    for (how, mods) in [("Escape (Use Escape to Commit)", None), ("Commit button", Some(egui::Modifiers::NONE)), ("Ctrl+Enter", Some(egui::Modifiers::COMMAND))]
    {
        let (mut app, id) = app();
        click_into(&mut app, id);
        let before = history(&app);
        match mods {
            None => crate::type_tool::commit(&mut app),
            Some(m) => crate::type_tool::commit_with(&mut app, m),
        }
        ended(&app, id, &before, how);
    }
}

/// A click on the canvas outside the text commits the session, and records it too.
#[test]
fn a_click_outside_the_text_records_one_edit_type_state() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    let before = history(&app);
    // Far from the glyphs and from the box: the editor commits on this background press (#15449
    // pipeline: the canvas press ends the session, the tool only sees that it ended).
    super::mask_replace_selection_tests::click(&mut app, 380.0, 20.0, egui::Modifiers::NONE);
    ended(&app, id, &before, "click outside the text");
}

/// Deleting all the text of an existing layer (#33088): Escape and a click outside bring text, name and history back as
/// before the edit, with every step of the edit gone; Ctrl+Enter keeps the empty layer as "Layer N" in the edit's one
/// state, and the next text names it again.
#[test]
fn an_emptied_layer_comes_back_on_escape_and_a_click_outside() {
    use egui::{Key, Modifiers};
    let name = |app: &PhotocraftApp, id| app.session.active().unwrap().doc.layer(id).unwrap().name.clone();
    let rows = |app: &PhotocraftApp| app.session.active().unwrap().history.row_ids().collect::<Vec<_>>();
    for (how, styled) in [("Escape", false), ("Escape", true), ("click outside", false), ("Ctrl+Enter", false)] {
        let (mut app, id) = app();
        let (named, before) = (name(&app, id), rows(&app));
        super::commit_tests::edit_active(&mut app);
        if styled {
            super::toggle_char_style(&mut app, super::CharToggle::FauxBold);
        }
        crate::canvas::testing::key(&mut app, Key::A, Modifiers::COMMAND);
        crate::canvas::testing::key(&mut app, Key::Backspace, Modifiers::NONE);
        assert_eq!(text_of(&app, id), "", "{how}: the text is deleted");
        assert_eq!(rows(&app).len(), before.len() + 1, "{how}: the edit is one state, also with a style in it");
        match how {
            "Escape" => crate::canvas::testing::key(&mut app, Key::Escape, Modifiers::NONE),
            "click outside" => super::mask_replace_selection_tests::click(&mut app, 380.0, 20.0, Modifiers::NONE),
            _ => crate::canvas::testing::key(&mut app, Key::Enter, Modifiers::COMMAND),
        }
        assert!(app.ui.text_edit.is_none(), "{how}: the session ended");
        if how != "Ctrl+Enter" {
            assert_eq!((text_of(&app, id).as_str(), name(&app, id)), ("Hello", named), "{how}");
            assert_eq!(rows(&app), before, "{how}: no state, not even one to redo");
            continue;
        }
        assert_eq!((text_of(&app, id).as_str(), name(&app, id).as_str()), ("", "Layer 1"));
        assert_eq!(rows(&app).len(), before.len() + 1);
        assert_eq!(history(&app).last().map(String::as_str), Some("Edit Type Layer"));
        app.run("type.edit", json!({"layer": id.0, "text": "Again"})).unwrap();
        assert_eq!(name(&app, id), "Again");
    }
}

/// A name the user typed that reads like the engine's own for a layer without text stays theirs (#33088).
#[test]
fn an_emptied_layer_keeps_a_typed_name_that_reads_type_layer() {
    let (mut app, id) = app();
    app.run("layer.renameLayer", json!({"layer": id.0, "name": "Type Layer"})).unwrap();
    super::commit_tests::edit_active(&mut app);
    crate::canvas::testing::key(&mut app, egui::Key::A, egui::Modifiers::COMMAND);
    crate::canvas::testing::key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE);
    crate::canvas::testing::key(&mut app, egui::Key::Enter, egui::Modifiers::COMMAND);
    assert!(app.ui.text_edit.is_none(), "the session ended");
    app.run("type.edit", json!({"layer": id.0, "text": "Again"})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.layer(id).unwrap().name, "Type Layer");
}

/// A recorded action keeps neither a discarded edit nor the History steps that took it back, also when recording
/// started after the text was deleted: played alone, such a step would take back something else (#33088). When the
/// action already holds part of the edit (the Actions panel changed it during the edit), the steps back are kept.
#[test]
fn a_recording_keeps_nothing_of_a_discarded_edit() {
    for (start, taken) in [("before the edit", false), ("after the deletion", false), ("before the edit", true)] {
        let (mut app, id) = app();
        let record = |app: &mut PhotocraftApp| app.run("actions.record", json!({"name": "Rec"})).unwrap()["index"].clone();
        let early = (start == "before the edit").then(|| record(&mut app));
        super::commit_tests::edit_active(&mut app);
        crate::canvas::testing::key(&mut app, egui::Key::A, egui::Modifiers::COMMAND);
        crate::canvas::testing::key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE);
        let action = early.unwrap_or_else(|| record(&mut app));
        if taken {
            app.run("actions.toggle", json!({"action": action, "enabled": true})).unwrap();
        }
        super::mask_replace_selection_tests::click(&mut app, 380.0, 20.0, egui::Modifiers::NONE);
        assert_eq!(text_of(&app, id), "Hello", "{start}");
        let kept_back = app.session.journal.iter().any(|(id, _)| id == "history.stepBackward");
        assert_eq!(kept_back, taken, "{start}, taken: {taken}");
        let steps = app.run("actions.stop", json!({})).unwrap()["steps"].as_u64().unwrap();
        assert_eq!(steps > 0, taken, "{start}, taken: {taken}");
    }
}

/// A History step the user made during a discarded edit goes with the edit: left alone in a recorded action it would take
/// back whatever state the playback document is in (#33088).
#[test]
fn a_recording_keeps_no_history_step_the_user_made_in_a_discarded_edit() {
    let (mut app, id) = app();
    app.run("actions.record", json!({"name": "Rec"})).unwrap();
    app.run("layer.renameLayer", json!({"layer": id.0, "name": "Before"})).unwrap();
    app.run("history.stepBackward", json!({})).unwrap();
    app.run("history.stepForward", json!({})).unwrap();
    super::commit_tests::edit_active(&mut app);
    crate::canvas::testing::key(&mut app, egui::Key::A, egui::Modifiers::COMMAND);
    crate::canvas::testing::key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE);
    // A style joins the edit's one state (#28582), except after a History step: then it makes a second one to step back over.
    let deleted = history(&app).len();
    app.run("history.stepBackward", json!({})).unwrap();
    app.run("history.stepForward", json!({})).unwrap();
    super::toggle_char_style(&mut app, super::CharToggle::FauxBold);
    assert_eq!(history(&app).len(), deleted + 1, "the style after the History steps is a state of its own");
    app.run("history.stepBackward", json!({})).unwrap();
    crate::canvas::testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.ui.text_edit.is_none(), "the session ended");
    assert_eq!(text_of(&app, id), "Hello");
    let steps = |wanted: &str| app.session.journal.iter().filter(|(id, _)| id == wanted).count();
    assert_eq!((steps("history.stepBackward"), steps("history.stepForward")), (1, 1), "only the steps made before the edit stay");
}

/// When the action already holds part of the edit, the steps back for the states made before the recording started are
/// dropped: played, they would take back states the action never made (#33088).
#[test]
fn a_taken_part_of_a_discarded_edit_keeps_only_the_steps_back_it_has_states_for() {
    let (mut app, id) = app();
    super::commit_tests::edit_active(&mut app);
    crate::canvas::testing::key(&mut app, egui::Key::A, egui::Modifiers::COMMAND);
    crate::canvas::testing::key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE);
    let action = app.run("actions.record", json!({"name": "Rec"})).unwrap()["index"].clone();
    super::toggle_char_style(&mut app, super::CharToggle::FauxBold);
    app.run("actions.toggle", json!({"action": action, "enabled": true})).unwrap();
    super::mask_replace_selection_tests::click(&mut app, 380.0, 20.0, egui::Modifiers::NONE);
    assert!(app.ui.text_edit.is_none(), "the session ended");
    assert_eq!(text_of(&app, id), "Hello");
    let back = app.session.journal.iter().filter(|(id, _)| id == "history.stepBackward").count();
    assert_eq!(back, 1, "one state of the edit is in the action, the deletion before it is not: {:?}", app.session.journal);
}

/// While a background job holds the document the History cannot step: the edit stays open, neither discarded nor
/// committed, and Escape takes it back once the job is done (#33088).
#[test]
fn escape_on_an_emptied_text_keeps_the_edit_open_while_history_cannot_step() {
    let (mut app, id) = app();
    super::commit_tests::edit_active(&mut app);
    crate::canvas::testing::key(&mut app, egui::Key::A, egui::Modifiers::COMMAND);
    crate::canvas::testing::key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE);
    let (release, held) = std::sync::mpsc::channel::<()>();
    let work = move |_: &photocraft_engine::jobs::JobCtx| {
        let _ = held.recv();
        Ok(json!({}))
    };
    app.session.start_job("filter.blur.gaussianBlur", json!({}), "Job", true, work, |_, result| Ok(result)).unwrap();
    assert!(app.session.active_job().is_some(), "the job holds the document");
    let before = history(&app);
    crate::canvas::testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.ui.text_edit.is_some(), "the edit stays open");
    assert_eq!((text_of(&app, id), history(&app)), (String::new(), before));
    release.send(()).unwrap();
    while app.session.active_job().is_some() {
        app.session.poll_jobs();
        std::thread::yield_now();
    }
    crate::canvas::testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.ui.text_edit.is_none(), "the session ended");
    assert_eq!(text_of(&app, id), "Hello");
}

/// An edit that cannot be taken back alone is committed on Escape, so nothing else is lost with it (#33088): another
/// change came after a step of it, or the layer had no text before.
#[test]
fn escape_on_an_empty_layer_commits_what_it_cannot_take_back_alone() {
    let escape = |app: &mut PhotocraftApp| crate::canvas::testing::key(app, egui::Key::Escape, egui::Modifiers::NONE);
    let (mut app, id) = app();
    super::commit_tests::edit_active(&mut app);
    super::toggle_char_style(&mut app, super::CharToggle::FauxBold);
    app.run("layer.renameLayer", json!({"layer": id.0, "name": "Renamed"})).unwrap();
    crate::canvas::testing::key(&mut app, egui::Key::A, egui::Modifiers::COMMAND);
    crate::canvas::testing::key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE);
    let before = history(&app);
    escape(&mut app);
    assert!(app.ui.text_edit.is_none());
    assert_eq!((text_of(&app, id), history(&app)), (String::new(), before), "the rename and the edit stay");

    super::commit_tests::edit_active(&mut app);
    let opened = history(&app).len();
    app.run("type.edit", json!({"layer": id.0, "antialias": "none", "coalesce": app.ui.text_edit.as_ref().unwrap().session})).unwrap();
    let before = history(&app);
    assert_eq!(before.len(), opened + 1, "a setting changed in the edit");
    escape(&mut app);
    assert_eq!(history(&app), before, "a change to a layer that was empty before the edit stays");
}

/// With Allow Non-Linear History the states stepped away from sit between the state the edit began on and the edit's own
/// states: Escape on an emptied text must not take the user to one of them (#33088).
#[test]
fn escape_on_an_emptied_text_does_not_jump_to_a_later_non_linear_state() {
    let (mut app, id) = app();
    app.run("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    app.run("type.edit", json!({"layer": id.0, "text": "Other"})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(text_of(&app, id), "Hello", "the state the edit begins on");
    assert!(app.session.active().unwrap().history.redo_labels().count() > 0, "a later state is held");
    super::commit_tests::edit_active(&mut app);
    crate::canvas::testing::key(&mut app, egui::Key::A, egui::Modifiers::COMMAND);
    crate::canvas::testing::key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE);
    assert_eq!(text_of(&app, id), "", "the text is deleted");
    crate::canvas::testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.ui.text_edit.is_none(), "the session ended");
    assert_eq!(text_of(&app, id), "", "the edit is committed where it began, not replaced by the later state");
}

/// A change made after the deletion and stepped back over still holds the emptied text in its state: discarding the
/// edit would leave that state to redo into it, so Escape commits instead (#33088).
#[test]
fn escape_on_an_emptied_text_commits_when_a_later_change_waits_to_redo() {
    let (mut app, id) = app();
    super::commit_tests::edit_active(&mut app);
    crate::canvas::testing::key(&mut app, egui::Key::A, egui::Modifiers::COMMAND);
    crate::canvas::testing::key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE);
    app.run("layer.renameLayer", json!({"layer": id.0, "name": "Renamed"})).unwrap();
    app.run("history.stepBackward", json!({})).unwrap();
    assert!(app.session.active().unwrap().history.redo_labels().count() > 0, "the rename waits to redo");
    assert!(app.ui.text_edit.is_some(), "the editor stays open");
    crate::canvas::testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.ui.text_edit.is_none(), "the session ended");
    assert_eq!(text_of(&app, id), "", "the emptied text is committed, not brought back with a state that redoes into it");
}

/// The Cancel button discards the session and adds no history state.
#[test]
fn cancel_still_adds_no_history_state() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    let before = history(&app);
    crate::type_tool::cancel(&mut app);
    assert!(app.ui.text_edit.is_none());
    assert_eq!(history(&app), before, "Cancel adds nothing");
    assert_eq!(text_of(&app, id), "Hello");
}

/// An edit that did change something gives one state, not two: the commit joins the state the
/// session already opened instead of adding an empty one of its own.
#[test]
fn a_changed_edit_still_gives_one_state_not_two() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    let before = history(&app);
    super::host::type_text(&mut app, "x");
    assert_eq!(text_of(&app, id), "x", "the session changed the text");
    assert_eq!(history(&app).len(), before.len() + 1, "typing opened the session's state");
    crate::type_tool::commit(&mut app);
    let after = history(&app);
    assert_eq!(after.len(), before.len() + 1, "ending it adds no second state, in {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Edit Type Layer"));
}

/// Undo of the state an unchanged edit left behind takes the document back to where it was.
#[test]
fn undoing_the_state_of_an_unchanged_edit_leaves_the_document_as_it_was() {
    let (mut app, id) = app();
    let (text, size) = (text_of(&app, id), first_size(&app, id));
    click_into(&mut app, id);
    let before = history(&app);
    crate::type_tool::commit(&mut app);
    assert_eq!(history(&app).len(), before.len() + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(text_of(&app, id), text, "the text is what it was");
    assert_eq!(first_size(&app, id), size, "the style is what it was");
}

/// Alt+left/right makes Kerning its own step, deliberately not coalesced with the typing session.
/// Ending that session must leave the one `Kerning` state: an empty `Edit Type` state behind it
/// would be a History row that undoes nothing (#12050 review, c4502824768).
#[test]
fn a_kerned_session_ends_with_its_own_step_and_no_empty_one() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    // A caret between two characters: what Alt+left/right needs.
    if let Some(ed) = app.ui.text_edit.as_mut() {
        (ed.caret, ed.anchor) = (2, 2);
    }
    let before = history(&app);
    super::editing::kern_pair(&mut app, id, 2, 20.0);
    let kerned = history(&app);
    assert_eq!(kerned.len(), before.len() + 1, "the kerning is its own step, in {kerned:?}");
    assert_eq!(kerned.last().map(String::as_str), Some("Kerning"));
    crate::type_tool::commit(&mut app);
    assert_eq!(history(&app), kerned, "ending the session adds no state of its own");
}

#[test]
fn committing_after_typing_kerning_and_a_layer_rename_adds_no_undo_step() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    let before = history(&app);
    super::host::type_text(&mut app, "Pair");
    let typed = app.session.active().unwrap().doc.clone();
    super::editing::kern_pair(&mut app, id, 2, 20.0);
    let kerned = history(&app);
    // #17904: the kerning changes the text runs in the same state as the typing.
    let formatted = app.session.active().unwrap().doc.clone();
    assert!(typed.layer(id).unwrap().content != formatted.layer(id).unwrap().content);
    assert_eq!(&kerned[before.len()..], ["Edit Type Layer"]);

    let ctx = app.ctx().clone();
    crate::panels::layers_events::run_actions(&mut app, &ctx, vec![("layer.renameLayer".into(), json!({"layer": id.0, "name": "Renamed"}))]);
    let renamed = history(&app);
    assert_eq!(&renamed[kerned.len()..], ["Name Change"]);
    assert!(app.ui.text_edit.is_some());

    crate::type_tool::commit(&mut app);
    assert_eq!(history(&app), renamed, "commit must not add an empty Edit Type step");
    app.run("edit.undo", json!({})).unwrap();
    assert_ne!(app.session.active().unwrap().doc.layer(id).unwrap().name, "Renamed");
    assert_eq!(text_of(&app, id), "Pair");
    assert!(app.session.active().unwrap().doc.layer(id).unwrap().content == formatted.layer(id).unwrap().content);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(text_of(&app, id), "Hello");
}

#[test]
fn a_layer_rename_does_not_count_as_a_type_edit() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    super::editing::kern_pair(&mut app, id, 0, 20.0);
    app.run("layer.renameLayer", json!({"layer": id.0, "name": "Renamed"})).unwrap();
    let renamed = history(&app);

    crate::type_tool::commit(&mut app);
    ended(&app, id, &renamed, "committing without a text change");
    assert_eq!(app.session.active().unwrap().doc.layer(id).unwrap().name, "Renamed");
}

#[test]
fn committing_after_undo_keeps_the_type_step_available_to_redo() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    super::host::type_text(&mut app, "Pair");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(text_of(&app, id), "Hello");
    assert!(app.ui.text_edit.is_some());
    assert!(app.session.active().unwrap().history.can_redo());

    crate::type_tool::commit(&mut app);
    assert!(app.session.active().unwrap().history.can_redo(), "commit must not discard the undone Type step");
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(text_of(&app, id), "Pair");
}

#[test]
fn committing_after_the_only_step_was_undone_and_discarded_still_records_the_edit() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    super::host::type_text(&mut app, "Pair");
    app.run("edit.undo", json!({})).unwrap();
    app.run("layer.renameLayer", json!({"layer": id.0, "name": "Renamed"})).unwrap();
    assert!(!app.session.active().unwrap().history.can_redo());
    let renamed = history(&app);

    crate::type_tool::commit(&mut app);
    ended(&app, id, &renamed, "committing after the typing was undone and discarded");
}

#[test]
fn typing_again_after_discarding_the_first_step_remembers_the_new_step() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    super::host::type_text(&mut app, "First");
    app.run("edit.undo", json!({})).unwrap();
    app.run("layer.renameLayer", json!({"layer": id.0, "name": "First rename"})).unwrap();
    super::host::type_text(&mut app, "Second");
    app.run("layer.renameLayer", json!({"layer": id.0, "name": "Second rename"})).unwrap();
    let renamed = history(&app);
    crate::type_tool::commit(&mut app);
    assert_eq!(history(&app), renamed);
}

#[test]
fn commit_recognizes_either_surviving_type_row() {
    for undo_second in [false, true] {
        let (mut app, id) = app();
        app.run("prefs.set", json!({"path":"performance.historyStates","value":3})).unwrap();
        click_into(&mut app, id);
        super::host::type_text(&mut app, "A");
        app.run("layer.renameLayer", json!({"layer":id.0,"name":"R1"})).unwrap();
        super::host::type_text(&mut app, "B");
        if undo_second {
            app.run("edit.undo", json!({})).unwrap();
        }
        app.run("layer.renameLayer", json!({"layer":id.0,"name":"R2"})).unwrap();
        if !undo_second {
            app.run("layer.renameLayer", json!({"layer":id.0,"name":"R3"})).unwrap();
        }
        let rows = |app: &PhotocraftApp| app.session.active().unwrap().history.row_ids().collect::<Vec<_>>();
        let before = rows(&app);
        crate::type_tool::commit(&mut app);
        assert_eq!(rows(&app), before, "undo second row: {undo_second}");
    }
}

/// A ⇧⌘ style key opens the session's step; the commit must not add an empty state after it.
#[test]
fn a_styled_session_ends_with_its_own_step_and_no_empty_one() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    let before = history(&app);
    super::toggle_char_style(&mut app, super::CharToggle::FauxBold);
    let styled = history(&app);
    assert_eq!(styled.len(), before.len() + 1, "the style key opens the step, in {styled:?}");
    crate::type_tool::commit(&mut app);
    assert_eq!(history(&app), styled, "ending the session adds no state of its own");
}

/// The "this session already stepped" marker must belong to the session: a *later* unchanged edit
/// of the same layer still records its own state, even when the state before it came from an
/// earlier session's un-coalesced step.
#[test]
fn an_unchanged_edit_still_records_after_an_earlier_session_stepped() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    if let Some(ed) = app.ui.text_edit.as_mut() {
        (ed.caret, ed.anchor) = (2, 2);
    }
    super::editing::kern_pair(&mut app, id, 2, 20.0);
    crate::type_tool::commit(&mut app);
    let before = history(&app);
    click_into(&mut app, id);
    crate::type_tool::commit(&mut app);
    let after = history(&app);
    assert_eq!(after.len(), before.len() + 1, "the second, unchanged session records, in {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Edit Type Layer"));
    assert_eq!(text_of(&app, id), "Hello");
}

/// Not measured in #12050, so it keeps today's behaviour: an unchanged session ended because
/// another layer took the focus records nothing.
#[test]
fn an_unchanged_edit_ended_by_another_layer_records_nothing() {
    let (mut app, id) = app();
    // Made before the session opens, so its own history step is not counted.
    let other = LayerId(app.run("layer.new.layer", json!({"name": "Pixels"})).unwrap()["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    click_into(&mut app, id);
    let before = history(&app);
    app.run("layer.select", json!({"layer": other.0})).unwrap();
    super::end_if_left(&mut app);
    assert!(app.ui.text_edit.is_none(), "selecting another layer ends the session");
    assert_eq!(app.session.active().unwrap().active_layer, Some(other));
    assert_eq!(history(&app), before, "and adds no state to the edited layer's document");
    assert_eq!(text_of(&app, id), "Hello");
}

/// Also not measured, so unchanged: switching tools commits the session, and an unchanged one
/// still adds nothing.
#[test]
fn an_unchanged_edit_ended_by_another_tool_records_nothing() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    let before = history(&app);
    app.ui.tool = Tool::Move;
    crate::type_tool::commit(&mut app);
    assert!(app.ui.text_edit.is_none());
    assert_eq!(history(&app), before, "the tool switch is not an edit of the layer");
    assert_eq!(text_of(&app, id), "Hello");
}

/// A Layers panel click commits before it selects the other layer, so the edit records in its own
/// layer's history (#19595).
#[test]
fn an_unchanged_edit_ended_by_a_layers_panel_click_on_another_layer_records_one_state() {
    let (mut app, id) = app();
    let other = LayerId(app.run("layer.new.layer", json!({"name": "Pixels"})).unwrap()["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    click_into(&mut app, id);
    let before = history(&app);
    // The panel's order: commit first, then select.
    crate::type_tool::commit_before_selecting(&mut app, &[other.0], false);
    app.run("layer.select", json!({"layer": other.0})).unwrap();
    assert_eq!(app.session.active().unwrap().active_layer, Some(other));
    ended(&app, id, &before, "click on another layer's row");
}

/// A Layers panel click on the edited layer's own row ends the edit like a commit (#5584), so it
/// records the state.
#[test]
fn a_layers_panel_click_on_the_edited_layers_row_records_one_state() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    let before = history(&app);
    crate::type_tool::commit_before_selecting(&mut app, &[id.0], false);
    ended(&app, id, &before, "click on the edited layer's row");
}

/// A Shift-click range selects several rows at once, so the panel sends `layer.select` with a
/// `layers` list instead of a single `layer`. While layer A is being edited, a range of other
/// rows excludes A and leaves A inactive, so it remains a layer switch (#6483) and an unchanged
/// session records nothing.
#[test]
fn an_unchanged_edit_ended_by_a_multi_layer_selection_that_excludes_the_edited_layer_records_nothing() {
    let (mut app, id) = app();
    let b = LayerId(app.run("layer.new.layer", json!({"name": "B"})).unwrap()["layer"].as_u64().unwrap());
    let c = LayerId(app.run("layer.new.layer", json!({"name": "C"})).unwrap()["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    click_into(&mut app, id);
    let before = history(&app);
    select_rows(&mut app, &[b, c]);
    assert!(app.ui.text_edit.is_none(), "the multi-layer selection ends the session");
    assert_eq!(app.session.active().unwrap().active_layer, Some(c), "and the last row of the range becomes active");
    assert_eq!(history(&app), before, "a selection that excludes the edited layer is a switch: no state");
    assert_eq!(text_of(&app, id), "Hello");
}

/// The neighbour of that case: a range that names the edited layer among its rows keeps the row
/// click a commit (#5584), so it records the state. Guard test, it pins the boundary.
#[test]
fn a_multi_layer_selection_that_includes_the_edited_layer_records_one_state() {
    let (mut app, id) = app();
    let b = LayerId(app.run("layer.new.layer", json!({"name": "B"})).unwrap()["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    click_into(&mut app, id);
    let before = history(&app);
    select_rows(&mut app, &[b, id]);
    assert_eq!(app.session.active().unwrap().active_layer, Some(id), "the edited layer stays active in the range");
    ended(&app, id, &before, "multi-layer selection that includes the edited layer");
}

/// Another document becoming active ends the edit in its own document (#6483), which is made
/// active again for the commit: that is a document switch, and an unchanged session records
/// nothing there.
#[test]
fn an_unchanged_edit_ended_by_another_document_records_nothing() {
    let (mut app, id) = app();
    click_into(&mut app, id);
    let home = app.session.active_index().unwrap();
    let before = history(&app);
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    assert_ne!(app.session.active_index(), Some(home), "the new document is active");
    super::end_if_left(&mut app);
    assert!(app.ui.text_edit.is_none(), "the document switch ends the session");
    assert_ne!(app.session.active_index(), Some(home), "the new document stays active");
    assert_eq!(app.session.documents()[home].history.entries(), before, "no state in the edited layer's document");
    assert_eq!(text_of_in(&app, home, id), "Hello");
}
