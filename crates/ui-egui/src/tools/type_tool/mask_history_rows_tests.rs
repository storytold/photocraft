//! #13097: the reference application lists nothing in History while a Type Mask is typed. Its
//! commit adds one state named "Type Mask Tool", and a cancelled mask adds nothing. Sessions start
//! through the canvas's tool events and the rows are the ones the History panel lists.

use egui::Modifiers;
use serde_json::json;

use super::commit_tests::type_keys;
use super::{cancel, commit_with};
use crate::PhotocraftApp;
use crate::canvas::testing::{self, ToolEvent, tool_event};
use crate::panels::history::{current_key, shown_rows};
use crate::state::Tool;
use craft::ui::patterns::panels::HistoryKey;

const MASKS: [Tool; 2] = [Tool::HorizontalTypeMask, Tool::VerticalTypeMask];

fn new_app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool = tool;
    app
}

/// Opens a mask session (a click makes point text, a drag a paragraph box) and types "Mask" over
/// its placeholder, without committing.
fn type_mask(app: &mut PhotocraftApp, paragraph: bool) {
    let (from, to) = if paragraph { ((100.0, 100.0), (400.0, 300.0)) } else { ((100.0, 200.0), (100.0, 200.0)) };
    tool_event(app, ToolEvent::Down { x: from.0, y: from.1, pressure: 1.0 }, Modifiers::NONE);
    if paragraph {
        tool_event(app, ToolEvent::Move { x: to.0, y: to.1, pressure: 1.0 }, Modifiers::NONE);
    }
    tool_event(app, ToolEvent::Up { x: to.0, y: to.1 }, Modifiers::NONE);
    testing::frame(app);
    type_keys(app, "Mask"); // replaces the selected placeholder, if the tool starts with one
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "a mask session is open");
}

/// Makes all the typed text bold: a state of its own beside the session's first (#17904).
fn toggle_bold(app: &mut PhotocraftApp) {
    let states = app.session.active().unwrap().history.entries().len();
    testing::key(app, egui::Key::A, Modifiers::COMMAND);
    super::toggle_char_style(app, super::CharToggle::FauxBold);
    assert_eq!(app.session.active().unwrap().history.entries().len(), states + 1, "the toggle is a state");
}

/// The states the History panel lists up to the current one (no snapshot or redo rows), by name.
fn listed(app: &PhotocraftApp) -> Vec<String> {
    shown_rows(app).iter().filter(|r| matches!(r.key, HistoryKey::State(_)) && !r.redo).map(|r| r.label.as_str().to_string()).collect()
}

fn cases() -> impl Iterator<Item = (Tool, bool)> {
    MASKS.into_iter().flat_map(|tool| [false, true].map(|paragraph| (tool, paragraph)))
}

/// Done when: while a Type Mask is being edited, History gains no row, for both Type Mask tools,
/// and the row shown as current stays the one before the mask.
#[test]
fn a_type_mask_being_typed_lists_no_history_row() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        let (before, current) = (listed(&app), current_key(&app));
        type_mask(&mut app, paragraph);
        assert!(app.session.active().unwrap().history.entries().len() > before.len(), "{what}: the session holds a state of its own");
        assert_eq!(listed(&app), before, "{what}: no row while the mask is typed");
        assert_eq!(current_key(&app), current, "{what}: the current row is still the one before the mask");
    }
}

/// The row shown as current and the trash act on the state before the mask: a click on that row and
/// the trash leave the typed mask and its states alone.
#[test]
fn the_panel_actions_leave_a_typed_mask_alone() {
    use craft::ui::patterns::panels::HistoryEvent;
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        type_mask(&mut app, paragraph);
        let states = app.session.active().unwrap().history.entries();
        let key = current_key(&app).unwrap();
        crate::panels::history::apply(&mut app, HistoryEvent::Select(key));
        crate::panels::history::apply(&mut app, HistoryEvent::Delete(None));
        crate::panels::history::apply(&mut app, HistoryEvent::Delete(Some(key)));
        assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "{what}: the mask session is still open");
        assert_eq!(app.session.active().unwrap().history.entries(), states, "{what}: no state changed");
    }
}

/// The History Copy picker lists the rows the panel lists and preselects the panel's current row; confirming it copies
/// the state before the mask, without the mask's hidden working layer.
#[test]
fn the_history_copy_picker_follows_the_panel_while_a_mask_is_typed() {
    use craft::ui::patterns::panels::HistoryEvent;
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        let ctx = app.ctx().clone();
        let layers = app.session.active().unwrap().doc.layers.len();
        let source_id = app.session.active().unwrap().doc.id;
        type_mask(&mut app, paragraph);
        let key = current_key(&app).unwrap();
        let HistoryKey::State(current) = key else { panic!("{what}: the current row is a state") };
        crate::panels::history::apply(&mut app, HistoryEvent::NewDocument);
        let dialog = app.framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref().is_some_and(crate::dialogs::history_copy::owns));
        let dialog = dialog.unwrap_or_else(|| panic!("{what}: the picker is open"));
        assert_eq!(dialog.fields.unwrap().get("historyState").and_then(|v| v.as_str()), Some(current.to_string().as_str()), "{what}: the panel's current row");
        crate::dialogs::confirm(&mut app, &ctx, dialog.id).unwrap();
        assert_eq!(app.session.documents().len(), 2, "{what}: a copy opened");
        let copy = app.session.active().unwrap();
        assert_ne!(copy.doc.id, source_id, "{what}: the copy is another document");
        assert_eq!(copy.doc.layers.len(), layers, "{what}: no working layer of the mask");
    }
}

/// Done when: committing the mask adds exactly one state, named "Type Mask Tool".
#[test]
fn a_committed_type_mask_lists_one_type_mask_tool_row() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        let before = listed(&app);
        type_mask(&mut app, paragraph);
        commit_with(&mut app, Modifiers::NONE);
        assert!(app.ui.text_edit.is_none(), "{what}: the session ended");
        let after = listed(&app);
        assert_eq!(after[..before.len()], before[..], "{what}: the earlier rows stay");
        assert_eq!(after[before.len()..], ["Type Mask Tool"], "{what}: one row for the mask");
        let last = shown_rows(&app).iter().rfind(|r| !r.redo).map(|r| r.key);
        assert_eq!(current_key(&app), last, "{what}: the mask's row is the current one");
    }
}

/// Done when: cancelling a session still adds no state.
#[test]
fn a_cancelled_type_mask_lists_no_row() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        let (before, states) = (listed(&app), app.session.active().unwrap().history.entries());
        type_mask(&mut app, paragraph);
        cancel(&mut app);
        assert!(app.ui.text_edit.is_none(), "{what}: the session ended");
        assert_eq!(listed(&app), before, "{what}: no row");
        assert_eq!(app.session.active().unwrap().history.entries(), states, "{what}: no state");
    }
}

/// #33252: a Type Mask cancelled, undone as a whole, or emptied and ended with Escape leaves
/// nothing to redo, so Redo cannot bring its working layer back as a text layer. With the legacy
/// undo shortcuts Undo is itself a redo after it, so it must not bring the layer back either.
#[test]
fn an_ended_type_mask_leaves_no_layer_to_redo() {
    let both = ["cancel", "undo, cancel", "undo"].into_iter().flat_map(|end| [(false, end), (true, end)]);
    for (legacy, end) in both.chain([(false, "empty"), (false, "row click")]) {
        let what = format!("legacy={legacy}, {end}");
        let mut app = new_app(Tool::HorizontalTypeMask);
        app.session.edit_prefs(|prefs| prefs.legacy_undo_keys = legacy);
        let before = app.session.active().unwrap().history.entries();
        let layers = app.session.active().unwrap().doc.layers.len();
        type_mask(&mut app, false);
        match end {
            // A character toggle is a state of its own, so the cancel takes back two.
            "cancel" | "undo, cancel" => {
                toggle_bold(&mut app);
                if end == "undo, cancel" {
                    app.run("edit.undo", json!({})).unwrap();
                    assert!(app.ui.text_edit.is_some(), "{what}: only the toggle is undone");
                }
                cancel(&mut app);
            }
            "row click" => {
                app.run("history.selectState", json!({"state": 0})).unwrap();
                app.run("edit.redo", json!({})).unwrap();
            }
            "undo" => {
                for _ in 0..10 {
                    if app.ui.text_edit.is_some() {
                        app.run("edit.undo", json!({})).unwrap();
                    }
                }
            }
            _ => {
                testing::key(&mut app, egui::Key::A, Modifiers::COMMAND);
                testing::key(&mut app, egui::Key::Backspace, Modifiers::NONE);
                testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
            }
        }
        assert!(app.ui.text_edit.is_none(), "{what}: the session ended");
        assert_eq!(app.session.active().unwrap().history.entries(), before, "{what}: no new state");
        assert!(!app.session.active().unwrap().history.can_redo(), "{what}: nothing to redo");
        let _ = app.run("edit.redo", json!({}));
        assert_eq!(app.session.active().unwrap().doc.layers.len(), layers, "{what}: Redo changes no layer");
        if legacy {
            let _ = app.run("edit.undo", json!({}));
        }
        let doc = app.session.active().unwrap().doc.clone();
        assert!(!doc.walk().iter().any(|(_, _, l)| matches!(l.content, photocraft_doc::LayerContent::Text(_))), "{what}: no text layer");
    }
}

/// #33252: a Cancel stops at another command's step, also after an Undo inside the edit: Canvas Size
/// moves the working layer too, but it is not the mask's to take back.
#[test]
fn cancelling_a_type_mask_keeps_a_canvas_size_made_meanwhile() {
    for undo in [false, true] {
        let mut app = new_app(Tool::HorizontalTypeMask);
        let layers = app.session.active().unwrap().doc.layers.len();
        type_mask(&mut app, false);
        app.run("image.canvasSize", json!({"width": 900, "height": 500})).unwrap();
        toggle_bold(&mut app);
        if undo {
            app.run("edit.undo", json!({})).unwrap();
        }
        cancel(&mut app);
        let st = app.session.active().unwrap();
        assert_eq!((st.doc.size.width, st.doc.size.height), (900, 500), "undo={undo}: the new canvas size stays");
        assert_eq!(st.doc.layers.len(), layers, "undo={undo}: no layer of the mask stays");
        assert!(!st.history.can_redo(), "undo={undo}: nothing to redo");
    }
}

/// #33252: undoing a whole Type Mask keeps the redo of another command's step made while it was
/// open, without the working layer: Canvas Size comes back on Redo, and no text layer with it. The
/// mask's own step does not come back. In non-linear History too, where a later state is a row.
#[test]
fn undoing_a_type_mask_keeps_the_redo_of_a_canvas_size_made_meanwhile() {
    for non_linear in [false, true] {
        let what = format!("non-linear={non_linear}");
        let mut app = new_app(Tool::HorizontalTypeMask);
        app.session.active_mut().unwrap().history.non_linear = non_linear;
        let layers = app.session.active().unwrap().doc.layers.len();
        type_mask(&mut app, false);
        app.run("image.canvasSize", json!({"width": 900, "height": 500})).unwrap();
        for _ in 0..10 {
            if app.ui.text_edit.is_some() {
                app.run("edit.undo", json!({})).unwrap();
            }
        }
        assert!(app.ui.text_edit.is_none(), "{what}: the session ended");
        assert_eq!(app.session.active().unwrap().history.redo_labels().count(), 1, "{what}: only the Canvas Size is left to redo");
        app.run("edit.redo", json!({})).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!((st.doc.size.width, st.doc.size.height), (900, 500), "{what}: Redo brings the new canvas size back");
        assert_eq!(st.doc.layers.len(), layers, "{what}: no layer of the mask comes with it");
        assert!(!st.doc.walk().iter().any(|(_, _, l)| matches!(l.content, photocraft_doc::LayerContent::Text(_))), "{what}: no text layer");
        assert!(!st.history.can_redo(), "{what}: nothing more to redo");
    }
}

/// #33252: another command's step that changes neither the canvas nor a layer (Select All) keeps
/// its redo too, without the working layer, whether the mask is undone as a whole or cancelled
/// after that step was undone.
#[test]
fn an_ended_type_mask_keeps_the_redo_of_a_selection_made_meanwhile() {
    for (non_linear, cancelled) in [(false, false), (false, true), (true, false), (true, true)] {
        let what = format!("non-linear={non_linear}, cancelled={cancelled}");
        let mut app = new_app(Tool::HorizontalTypeMask);
        app.session.active_mut().unwrap().history.non_linear = non_linear;
        let layers = app.session.active().unwrap().doc.layers.len();
        type_mask(&mut app, false);
        app.run("select.all", json!({})).unwrap();
        let selection = app.session.active().unwrap().doc.selection.clone();
        assert!(selection.is_some() && app.ui.text_edit.is_some(), "{what}: the mask stays open over Select All");
        if cancelled {
            app.run("edit.undo", json!({})).unwrap();
            cancel(&mut app);
        } else {
            for _ in 0..10 {
                if app.ui.text_edit.is_some() {
                    app.run("edit.undo", json!({})).unwrap();
                }
            }
        }
        assert!(app.ui.text_edit.is_none(), "{what}: the session ended");
        assert_eq!(app.session.active().unwrap().history.redo_labels().count(), 1, "{what}: only Select All is left to redo");
        app.run("edit.redo", json!({})).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.selection, selection, "{what}: Redo brings the selection back");
        assert_eq!(st.doc.layers.len(), layers, "{what}: no layer of the mask comes with it");
    }
}

/// #33252: with Allow Non-Linear History, a mask started after stepping back over a step (Canvas
/// Size) has that step listed before the mask's own. Cancel still gives the document the mask started
/// from, leaves the stepped-back state to redo, and no state left holds the working layer (so Undo
/// brings none back); undoing the mask leaves nothing of it to redo.
#[test]
fn a_type_mask_started_after_stepping_back_in_non_linear_history_is_taken_back_cleanly() {
    let has_text = |doc: &photocraft_doc::Document| doc.walk().iter().any(|(_, _, l)| matches!(l.content, photocraft_doc::LayerContent::Text(_)));
    // The mask has a step of its own (a character toggle) or not; with one, the toggle may be undone before the end.
    for (cancelled, toggle, undo_toggle) in [(true, false, false), (false, false, false), (true, true, false), (true, true, true), (false, true, false)] {
        let what = format!("cancelled={cancelled}, toggle={toggle}, undo_toggle={undo_toggle}");
        let mut app = new_app(Tool::HorizontalTypeMask);
        app.session.active_mut().unwrap().history.non_linear = true;
        let (size, layers) = {
            let st = app.session.active().unwrap();
            (st.doc.size, st.doc.layers.len())
        };
        app.run("image.canvasSize", json!({"width": 900, "height": 500})).unwrap();
        app.run("history.stepBackward", json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.size, size, "{what}: stepped back over Canvas Size");
        type_mask(&mut app, false);
        if toggle {
            toggle_bold(&mut app);
        }
        if undo_toggle {
            app.run("edit.undo", json!({})).unwrap();
        }
        if cancelled {
            cancel(&mut app);
        } else {
            for _ in 0..10 {
                if app.ui.text_edit.is_some() {
                    app.run("edit.undo", json!({})).unwrap();
                }
            }
        }
        assert!(app.ui.text_edit.is_none(), "{what}: the session ended");
        let st = app.session.active().unwrap();
        if cancelled {
            assert_eq!((st.doc.size, st.doc.layers.len()), (size, layers), "{what}: the document the mask started from");
            assert_eq!(st.history.redo_labels().count(), 1, "{what}: the state stepped back over stays to redo");
        } else {
            assert_eq!(st.history.redo_labels().count(), 0, "{what}: nothing of the mask is left to redo");
        }
        assert!(!has_text(&st.doc), "{what}: no text layer");
        let h = &st.history;
        assert!((0..h.past_len()).all(|i| h.state(i).is_some_and(|d| !has_text(&d))), "{what}: no past state holds the working layer");
        if cancelled {
            app.run("edit.redo", json!({})).unwrap();
            let st = app.session.active().unwrap();
            assert_eq!((st.doc.size.width, st.doc.size.height), (900, 500), "{what}: Redo brings Canvas Size back");
            assert!(!has_text(&st.doc), "{what}: Redo brings no text layer");
        }
    }
}

/// #33252: Image Size that changes only the resolution is another command's step too, though it
/// leaves the layers as they were but for the working layer's type: Cancel keeps it, also with a
/// step of the mask after it, and takes back only the mask.
#[test]
fn cancelling_a_type_mask_keeps_a_resolution_change_made_meanwhile() {
    let mut app = new_app(Tool::HorizontalTypeMask);
    let (layers, dpi) = {
        let st = app.session.active().unwrap();
        (st.doc.layers.len(), st.doc.resolution_dpi)
    };
    type_mask(&mut app, false);
    app.run("image.imageSize", json!({"resolution": dpi * 2.0, "resample": "none"})).unwrap();
    let size = app.session.active().unwrap().doc.size;
    toggle_bold(&mut app);
    cancel(&mut app);
    let st = app.session.active().unwrap();
    assert!(st.doc.resolution_dpi > dpi, "the new resolution stays");
    assert_eq!(st.doc.size, size, "the pixel size is as Image Size left it");
    assert_eq!(st.doc.layers.len(), layers, "no layer of the mask stays");
}

/// #33252: an Undo that takes the working layer away while a Type transform is held ends the edit
/// with the transform, during the command; the mask's undone state still leaves nothing to redo.
#[test]
fn an_undone_type_mask_with_a_held_transform_leaves_no_layer_to_redo() {
    use craft::behavior::geometry::quad::BoxState;
    use craft::draw::ui::transform::TransformSession;
    // A box held over the typed line at the current revision. The hidden working layer shows no box
    // until ⌘ is held, so this one stands in for it.
    let hold = |app: &mut PhotocraftApp| {
        let ed = app.ui.text_edit.as_ref().unwrap();
        let st = app.session.active().unwrap();
        let photocraft_doc::LayerContent::Text(text) = &st.doc.layer(photocraft_doc::LayerId(ed.layer)).unwrap().content else {
            panic!("the working layer is a text layer")
        };
        let rect = craft::behavior::kurbo::Rect::new(100.0, 170.0, 200.0, 210.0);
        let quad = crate::type_transform::quad_of(rect, &text.transform).unwrap();
        let session = TransformSession::with_state(rect, BoxState::new(quad, quad[0].midpoint(quad[2])));
        app.ui.type_transform =
            Some(crate::state::TypeTransform { document: st.doc.id.0, revision: st.revision, original: text.transform, session, from_reach: false });
    };
    let mut app = new_app(Tool::HorizontalTypeMask);
    let layers = app.session.active().unwrap().doc.layers.len();
    type_mask(&mut app, false);
    for _ in 0..10 {
        if app.ui.text_edit.is_some() {
            hold(&mut app);
            app.run("edit.undo", json!({})).unwrap();
        }
    }
    assert!(app.ui.text_edit.is_none(), "the session ended");
    assert!(!app.session.active().unwrap().history.can_redo(), "nothing to redo");
    let _ = app.run("edit.redo", json!({}));
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers, "Redo changes no layer");
}

/// #33252: a redo that would leave the document without a layer is not kept. The mask's working layer
/// counts as one while it is open, so the only original layer can be deleted; undoing that and
/// cancelling the mask must not leave a Redo that brings the document back with no layer.
#[test]
fn cancelling_a_type_mask_keeps_no_redo_of_a_document_without_layers() {
    for non_linear in [false, true] {
        let what = format!("non-linear={non_linear}");
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
        app.sync_views();
        app.ui.extras.snap = false;
        app.ui.tool = Tool::HorizontalTypeMask;
        app.session.active_mut().unwrap().history.non_linear = non_linear;
        let layers = app.session.active().unwrap().doc.layers.len();
        assert_eq!(layers, 1, "{what}: the document has one layer");
        type_mask(&mut app, false);
        let original = app.session.active().unwrap().doc.layers[0].id;
        app.run("layer.delete", json!({"layer": original.0})).unwrap();
        assert!(app.ui.text_edit.is_some(), "{what}: the mask stays open over the deletion");
        app.run("edit.undo", json!({})).unwrap();
        assert!(app.ui.text_edit.is_some(), "{what}: only the deletion is undone");
        cancel(&mut app);
        assert!(app.ui.text_edit.is_none(), "{what}: the session ended");
        assert!(!app.session.active().unwrap().history.can_redo(), "{what}: nothing to redo");
        let _ = app.run("edit.redo", json!({}));
        assert_eq!(app.session.active().unwrap().doc.layers.len(), layers, "{what}: Redo leaves the document its layer");
    }
}

/// #33252: what another command's step changes besides the layers (a group's own fields, the
/// selection) tells it from the mask's own steps; expanding a group does not.
#[test]
fn a_step_of_a_group_or_the_selection_is_more_than_the_masks() {
    let mut app = new_app(Tool::HorizontalTypeMask);
    app.run("layer.new.group", json!({})).unwrap();
    let doc = |app: &PhotocraftApp| app.session.active().unwrap().doc.clone();
    let group = doc(&app).walk().into_iter().find(|(_, _, l)| l.is_group()).map(|(_, _, l)| l.id).expect("a group");
    let worker = photocraft_doc::LayerId(u64::MAX);
    let before = doc(&app);
    assert!(!super::editing::changes_more_than(&before, &before.clone(), worker), "no step is no change");
    app.run("layer.renameLayer", json!({"layer": group.0, "name": "Renamed"})).unwrap();
    let renamed = doc(&app);
    assert!(super::editing::changes_more_than(&before, &renamed, worker), "a group's rename is another command's");
    app.run("select.all", json!({})).unwrap();
    assert!(super::editing::changes_more_than(&renamed, &doc(&app), worker), "a selection is another command's");
    let mut collapsed = (*renamed).clone();
    if let Some(photocraft_doc::LayerContent::Group(g)) = collapsed.layer_mut(group).map(|l| &mut l.content) {
        g.expanded = !g.expanded;
    }
    assert!(!super::editing::changes_more_than(&renamed, &collapsed, worker), "expanding a group is no step");
}

/// #33252: a state of the mask's own that the user made the History Brush's source stays the source
/// when the mask is cancelled or undone, without the working layer, and Redo does not offer it. With
/// the legacy undo shortcuts too, where Undo takes the source state off the list.
#[test]
fn an_ended_type_mask_keeps_the_history_source_without_its_working_layer() {
    for (non_linear, end) in [false, true].into_iter().flat_map(|non_linear| ["undo", "cancel", "legacy undo"].map(|end| (non_linear, end))) {
        let what = format!("non-linear={non_linear}, {end}");
        let legacy = end == "legacy undo";
        let mut app = new_app(Tool::HorizontalTypeMask);
        app.session.edit_prefs(|prefs| prefs.legacy_undo_keys = legacy);
        app.session.active_mut().unwrap().history.non_linear = non_linear;
        let layers = app.session.active().unwrap().doc.layers.len();
        type_mask(&mut app, false);
        // The dimmed row of an undone toggle; with the legacy shortcuts the mask's current state.
        if !legacy {
            toggle_bold(&mut app);
            app.run("edit.undo", json!({})).unwrap();
        }
        let history = &app.session.active().unwrap().history;
        let row = history.past_len() + usize::from(!legacy);
        let source = history.row_id(row).unwrap();
        app.run("history.setSource", json!({"state": row})).unwrap();
        if end == "cancel" {
            cancel(&mut app);
        } else {
            for _ in 0..10 {
                if app.ui.text_edit.is_some() {
                    app.run("edit.undo", json!({})).unwrap();
                }
            }
        }
        assert!(app.ui.text_edit.is_none(), "{what}: the session ended");
        let st = app.session.active().unwrap();
        assert_eq!(crate::panels::history::source_key(st), Some(HistoryKey::State(source)), "{what}: still the source");
        let doc = st.history.row_doc(st.history.row_of(source).unwrap(), &st.doc).unwrap();
        assert_eq!(doc.layers.len(), layers, "{what}: without the working layer");
        assert!(st.history.is_kept_source(source) && !st.history.can_redo(), "{what}: nothing to redo");
        app.run("edit.fill", json!({"contents": "history"})).unwrap_or_else(|e| panic!("{what}: Fill from the source: {e}"));
    }
}

/// #33252: a source state with another command's step beyond it stays on the way there: Redo passes
/// it without a text layer and reaches the Canvas Size.
#[test]
fn a_history_source_before_another_commands_step_keeps_its_redo() {
    let mut app = new_app(Tool::HorizontalTypeMask);
    let layers = app.session.active().unwrap().doc.layers.len();
    type_mask(&mut app, false);
    toggle_bold(&mut app);
    app.run("image.canvasSize", json!({"width": 900, "height": 500})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    let history = &app.session.active().unwrap().history;
    let row = history.past_len() + 1;
    let source = history.row_id(row).unwrap();
    app.run("history.setSource", json!({"state": row})).unwrap();
    for _ in 0..10 {
        if app.ui.text_edit.is_some() {
            app.run("edit.undo", json!({})).unwrap();
        }
    }
    assert!(app.ui.text_edit.is_none(), "the session ended");
    let st = app.session.active().unwrap();
    assert_eq!(crate::panels::history::source_key(st), Some(HistoryKey::State(source)), "still the source");
    for _ in 0..2 {
        app.run("edit.redo", json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.layers.len(), layers, "no layer of the mask comes back");
    }
    let st = app.session.active().unwrap();
    assert_eq!((st.doc.size.width, st.doc.size.height), (900, 500), "Redo reaches the Canvas Size");
}
