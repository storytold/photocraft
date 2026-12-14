//! #19581: the Type context menu and Check Spelling's Change use the live edit's history.

use craft::text::ui::spelling::CheckSpellingDialog;
use craft::ui::dialog::StackDialog as _;
use egui::accesskit::Role;
use egui::{Event, ViewportCommand, pos2, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_doc::{LayerContent, LayerId, TextLayer, text::AntiAlias};
use serde_json::{Value, json};

use super::canvas_tool_menu::{self, FAUX_BOLD, FAUX_ITALIC};
use crate::PhotocraftApp;

type Editor = Harness<'static, Box<PhotocraftApp>>;

fn editor() -> (Editor, LayerId) {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app
    });
    let id = h.state_mut().run("type.create", json!({"x": 20, "y": 80, "text": "Teh cat", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    h.run_steps(3);
    (h, LayerId(id))
}

fn begin(h: &mut Editor) {
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(3);
}

fn text(h: &Editor, id: LayerId) -> &TextLayer {
    let LayerContent::Text(t) = &h.state().session.active().unwrap().doc.layer(id).unwrap().content else { panic!("expected an editable Type layer") };
    t
}

fn appearance(h: &Editor, id: LayerId) -> Value {
    let t = text(h, id);
    json!([t.text, t.char_runs(), t.paragraph_runs(), t.antialias])
}

fn steps(h: &Editor) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn assert_edit_step(h: &Editor, before: usize) {
    let history = &h.state().session.active().unwrap().history;
    assert_eq!(history.past_len(), before + 1);
    assert_eq!(history.undo_label(), Some("Edit Type Layer"));
}

fn open_type_menu(h: &mut Editor, command: &str) {
    let app = h.state_mut();
    let tool = app.ui.tool;
    assert!(canvas_tool_menu::open_at(app, tool, Default::default(), pos2(640.0, 450.0), [30.0, 76.0], None));
    let menu = app.ui.canvas_tool_menu.as_ref().unwrap();
    assert!(matches!(menu.kind, canvas_tool_menu::MenuKind::TypeEdit { .. }));
    assert!(canvas_tool_menu::available(app, menu, command), "{command} is offered by the Type edit menu");
}

fn pick(h: &mut Editor, command: &str) {
    open_type_menu(h, command);
    let app = h.state_mut();
    let ctx = app.ctx().clone();
    canvas_tool_menu::choose(app, &ctx, command);
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

fn request_paste(h: &mut Editor) {
    open_type_menu(h, "edit.paste");
    h.run_steps(3);
    let row = h.query_all_by_label("Paste").find(|node| node.accesskit_node().role() == Role::MenuItem).expect("the Type menu shows Paste");
    assert!(!row.accesskit_node().is_disabled());
    // Activate the rendered row during the UI pass so it can return focus before dispatching Paste.
    row.click();
    let requested = (0..4).any(|_| {
        h.step();
        h.output().viewport_output.values().any(|out| out.commands.contains(&ViewportCommand::RequestPaste))
    });
    assert!(requested, "the Type menu asks the host for clipboard text");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}

fn spell_change(h: &mut Editor) {
    let ctx = h.ctx.clone();
    h.run_steps(3);
    let dialog = h.state_mut().framework.dialogs.get_mut::<CheckSpellingDialog>().unwrap();
    assert_eq!(dialog.current().unwrap().word, "Teh");
    dialog.set_json_field(&ctx, "changeTo", json!("The")).unwrap();
    h.run();
    h.get_by_label("Change").click();
    h.run_steps(3);
    // The last word changed: "Spell check complete." comes up, and its OK closes the dialog as Done does (#14178). A
    // refused change leaves the word, and Done closes it.
    let close = if h.query_by_label("OK").is_some() { "OK" } else { "Done" };
    h.get_by_label(close).click();
    h.run_steps(3);
    assert!(h.state().ui.type_panels.spell.is_none());
}

#[test]
fn context_formatting_paste_and_spelling_commit_or_cancel_as_one_edit() {
    for cancel in [false, true] {
        let (mut h, id) = editor();
        let original = appearance(&h, id);
        let original_steps = steps(&h);
        begin(&mut h);
        if cancel {
            // Check Spelling can be the first mutation in a session.
            pick(&mut h, "edit.checkSpelling");
            spell_change(&mut h);
            assert_eq!(text(&h, id).text, "The cat");
            assert_edit_step(&h, original_steps);
            // The check leaves its last word selected (#14186); the formatting below goes over the whole text.
            let edit = h.state_mut().ui.text_edit.as_mut().unwrap();
            (edit.anchor, edit.caret) = (0, 7);
        }
        pick(&mut h, "type.antiAlias.sharp");
        assert_eq!(text(&h, id).antialias, AntiAlias::Sharp);
        assert_edit_step(&h, original_steps);
        pick(&mut h, FAUX_BOLD);
        pick(&mut h, FAUX_ITALIC);
        assert!(text(&h, id).char_runs().iter().all(|r| r.style.faux_bold && r.style.faux_italic));
        let edit = h.state_mut().ui.text_edit.as_mut().unwrap();
        (edit.anchor, edit.caret) = (7, 7);
        request_paste(&mut h);
        h.event(Event::Paste(" again".into()));
        h.run_steps(3);
        if !cancel {
            assert_eq!(text(&h, id).text, "Teh cat again");
            // A caret checks from it to the end of the text (#14186): put it before "Teh".
            let edit = h.state_mut().ui.text_edit.as_mut().unwrap();
            (edit.anchor, edit.caret) = (0, 0);
            pick(&mut h, "edit.checkSpelling");
            spell_change(&mut h);
        }
        assert_eq!(text(&h, id).text, "The cat again");
        assert_edit_step(&h, original_steps);
        if cancel {
            crate::type_tool::cancel(h.state_mut());
        } else {
            crate::type_tool::commit(h.state_mut());
            assert_edit_step(&h, original_steps);
            h.state_mut().run("edit.undo", json!({})).unwrap();
        }
        assert!(h.state().ui.text_edit.is_none());
        assert_eq!(appearance(&h, id), original, "one Undo or Cancel restores the text and styles");
        assert_eq!(steps(&h), original_steps);
    }
}

#[test]
/// Opened while editing type, the check stays in the edited layer (#14186): Check All Layers cannot reach the other
/// layer's "Teh", and the change in the edited layer joins the live edit.
fn spelling_while_editing_stays_in_the_edited_layer_and_joins_the_live_type_edit() {
    for cancel in [false, true] {
        let (mut h, edited) = editor();
        let other = h.state_mut().run("type.create", json!({"x": 20, "y": 120, "text": "Teh dog", "size": 20})).unwrap()["layer"].as_u64().unwrap();
        let other = LayerId(other);
        h.state_mut().session.select_layer(edited).unwrap();
        h.run_steps(3);
        let original = (appearance(&h, edited), appearance(&h, other));
        let original_steps = steps(&h);

        begin(&mut h);
        pick(&mut h, FAUX_BOLD);
        assert!(text(&h, edited).char_runs().iter().all(|run| run.style.faux_bold));
        pick(&mut h, "edit.checkSpelling");
        let ctx = h.ctx.clone();
        let refused = h.state_mut().framework.dialogs.get_mut::<CheckSpellingDialog>().unwrap().set_json_field(&ctx, "allLayers", json!(true));
        assert!(refused.is_err(), "Check All Layers is greyed while editing type");
        h.run_steps(3);
        let dialog = h.state().framework.dialogs.get::<CheckSpellingDialog>().unwrap();
        assert_eq!(dialog.current().unwrap().object, edited.0);
        h.get_by_label("Ignore").click();
        h.run_steps(3);
        let dialog = h.state().framework.dialogs.get::<CheckSpellingDialog>().unwrap();
        assert!(dialog.current().is_none(), "the other layer's word is not reached");
        let close = if h.query_by_label("OK").is_some() { "OK" } else { "Done" };
        h.get_by_label(close).click();
        h.run_steps(3);
        assert!(h.state().ui.type_panels.spell.is_none());
        assert_eq!(appearance(&h, other), original.1, "the other layer is unchanged");
        assert_eq!(text(&h, edited).text, "Teh cat");
        assert_edit_step(&h, original_steps);

        pick(&mut h, "edit.checkSpelling");
        spell_change(&mut h);
        assert_eq!(text(&h, edited).text, "The cat");
        assert_edit_step(&h, original_steps);
        if cancel {
            crate::type_tool::cancel(h.state_mut());
        } else {
            crate::type_tool::commit(h.state_mut());
            assert_edit_step(&h, original_steps);
            h.state_mut().run("edit.undo", json!({})).unwrap();
        }
        assert!(h.state().ui.text_edit.is_none());
        assert_eq!((appearance(&h, edited), appearance(&h, other)), original);
        assert_eq!(steps(&h), original_steps);
    }
}

#[test]
fn spelling_outside_the_type_edit_keeps_its_own_history() {
    let (mut h, id) = editor();
    let original_steps = steps(&h);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.checkSpelling", json!({})).unwrap();
    spell_change(&mut h);
    let history = &h.state().session.active().unwrap().history;
    assert_eq!(history.past_len(), original_steps + 1);
    assert_eq!(history.undo_label(), Some("Spell Check"));
    assert_eq!(text(&h, id).text, "The cat");
}

#[test]
fn spelling_opened_during_type_does_not_edit_a_different_document() {
    let (mut h, first) = editor();
    // Opening the same file twice gives distinct document IDs with identical layer IDs.
    let duplicate = h.state().session.active().unwrap().doc.as_ref().clone();
    let second = h.state_mut().session.add_document(duplicate, None);
    let other_steps = steps(&h);
    assert!(h.state_mut().session.set_active(0));
    h.run_steps(3);
    begin(&mut h);
    pick(&mut h, "edit.checkSpelling");
    assert!(h.state_mut().session.set_active(second));
    spell_change(&mut h);
    assert_eq!(text(&h, first).text, "Teh cat");
    assert_eq!(steps(&h), other_steps);
}
