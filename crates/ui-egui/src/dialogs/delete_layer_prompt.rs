//! Confirmation for a Layers-panel trash-button click and, with a "Don't show again" of their own, for
//! Layer › Delete › Layer and Hidden Layers and the same two entries of the Layers panel's menu (#30494). Other
//! deletion routes stay immediate.
use craft::behavior::IconId;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_engine::Session;
use serde_json::{Value, json};

use super::alerts;
use crate::PhotocraftApp;

pub(crate) const PREF: &str = "layer.delete.confirmation";
const COMMAND: &str = "layer.delete";

/// The one "Don't show again" of the menu's questions. The trash button and the group question don't read it.
pub(crate) const MENU_PREF: &str = "layer.delete.menuConfirmation";
const HIDDEN: &str = "layer.delete.hiddenLayers";
/// Set on a delete command a person picked in a menu: the Delete key runs the same command and never asks.
const PICKED: &str = "__menuPick";

/// What the prompt asked about: the document, its selection and the command's parameters. The
/// answer runs only while the document and the selection are still these.
pub(crate) struct PendingDelete {
    doc: u64,
    selected: Vec<u64>,
    params: Value,
}

pub fn intercept(app: &mut PhotocraftApp, command: &str, params: &Value) -> Option<Result<Value, String>> {
    if app.automation_input || command != COMMAND || params.get("__trash").and_then(Value::as_bool) != Some(true) || alerts::dismissed(app, PREF) {
        return None;
    }
    // A delete that Lock All refuses asks nothing, so the engine reports it (#30489).
    photocraft_engine::commands::delete_refusal(&app.session, params).ok()?;
    let state = app.session.active()?;
    let selected = state.selected_layers();
    let explicit = params.get("layer").and_then(Value::as_u64).map(photocraft_doc::LayerId);
    let ids = explicit.as_ref().map_or(selected, std::slice::from_ref);
    if ids.is_empty() {
        return None;
    }
    let names: Vec<String> = ids.iter().filter_map(|id| state.doc.layer(*id).map(|layer| layer.name.clone())).take(4).collect();
    let tag = PendingDelete { doc: state.doc.id.0, selected: selected.iter().map(|id| id.0).collect(), params: params.clone() };
    let prompt = StandardPrompt::confirm_delete(names, ids.len()).dont_show_again().tag(tag);
    Some(Ok(match alerts::open_prompt(app, prompt) {
        Ok(id) => json!({"dialog": id.value(), "confirmationPending": true}),
        Err(_) => json!({"confirmationPending": true}),
    }))
}

/// The `PROMPTS` entry: Delete runs the held command when the document and selection are unchanged
/// and keeps a ticked "Don't show again" after it succeeded. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(pending) = answer.take_tag::<PendingDelete>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    match confirm(app, pending) {
        Ok(_) if answer.skip => alerts::remember_skip_or(app, PREF, tl!("Layer deleted, but confirmation preference could not be saved: {error}")),
        Ok(_) => {}
        Err(error) => alerts::report_error(app, error),
    }
    true
}

fn confirm(app: &mut PhotocraftApp, pending: PendingDelete) -> Result<Value, String> {
    let state = app.session.active().ok_or(tl!("The document is closed"))?;
    if pending.doc != state.doc.id.0 || pending.selected != state.selected_layers().iter().map(|id| id.0).collect::<Vec<_>>() {
        return Err(tl!("The document or selected layers changed. Please request deletion again.").into());
    }
    app.run_command(COMMAND, pending.params)
}

/// The parameters a menu pick of `command` runs with: marked when the pick may ask first.
pub(crate) fn picked_in_menu(command: &str) -> Option<Value> {
    matches!(command, COMMAND | HIDDEN).then(|| json!({ PICKED: true }))
}

/// Takes the mark of [`picked_in_menu`] off `params`, so that no policy or recorded step sees it. Whether it was there.
pub(crate) fn take_pick(params: &mut Value) -> bool {
    params.as_object_mut().is_some_and(|fields| fields.remove(PICKED).is_some())
}

/// The menu's question: the command it holds, and the document and layers it is about.
#[derive(PartialEq)]
pub(crate) struct MenuDelete {
    command: &'static str,
    doc: u64,
    layers: Vec<u64>,
}

impl MenuDelete {
    /// What `command` would delete now; `None` when it has no layer to delete.
    fn of(session: &Session, command: &'static str) -> Option<Self> {
        let state = session.active()?;
        let layers: Vec<u64> = if command == HIDDEN {
            state.doc.walk().iter().filter(|(_, _, layer)| !layer.visible).map(|(_, _, layer)| layer.id.0).collect()
        } else {
            state.selected_layers().iter().map(|id| id.0).collect()
        };
        (!layers.is_empty()).then_some(Self { command, doc: state.doc.id.0, layers })
    }
}

/// Opens the question before a menu's Delete; `None` lets the command run as before. One group has a question of its
/// own (`delete_group_alert`), and an empty one goes without. `picked` is what [`take_pick`] found.
pub(crate) fn before_menu_delete(app: &mut PhotocraftApp, command: &str, params: &Value, picked: bool) -> Option<Result<Value, String>> {
    let command = [COMMAND, HIDDEN].into_iter().find(|id| *id == command)?;
    // The control channel's `ui.menu.invoke` is a menu pick too, unless it names what to delete. Parameters that are not
    // an object are left to the command's own validation.
    let invoked = app.control_invoked && (params.is_null() || params.as_object().is_some_and(|fields| fields.is_empty()));
    if !(picked || invoked) || app.automation_input || app.programmatic_playback || alerts::dismissed(app, MENU_PREF) {
        return None;
    }
    // A greyed entry is refused by the command itself, not asked about.
    if !crate::menus::is_enabled(app, command) {
        return None;
    }
    let tag = MenuDelete::of(&app.session, command)?;
    let (title, question) = match tag.layers.as_slice() {
        _ if command == HIDDEN => (tl!("Delete Hidden Layers"), tl!("Remove all hidden layers from the document?").to_owned()),
        [id] => {
            let layer = app.session.active()?.doc.layer(photocraft_doc::LayerId(*id))?;
            if layer.is_group() {
                return None;
            }
            (tl!("Delete Layer"), crate::i18n::fmt(tl!("Remove the layer “{layer}” from the document?"), &[("layer", &layer.name)]))
        }
        _ => (tl!("Delete Layers"), tl!("Remove all selected layers from the document?").to_owned()),
    };
    let prompt = StandardPrompt::custom(question)
        .title(title.to_owned())
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .dont_show_again()
        .tag(tag);
    Some(match alerts::open_prompt(app, prompt) {
        Ok(id) => Ok(json!({"dialog": id.value().to_string(), "confirmationPending": true})),
        Err(_) => Err(tl!("Answer the open question first.").to_owned()),
    })
}

/// The command that Yes on dialog `id` runs, when that is the menu's question: automation confirming it is judged as
/// that command, as a direct request for it is, whoever opened the question.
pub(crate) fn held_command(app: &PhotocraftApp, id: craft::ui::dialog::DialogId) -> Option<(String, Value)> {
    if alerts::prompt_tagged::<MenuDelete>(app) != Some(id) {
        return None;
    }
    alerts::prompt_tag::<MenuDelete>(app).map(|asked| (asked.command.to_owned(), json!({})))
}

/// The `PROMPTS` entry of the menu's question: Yes deletes what it asked about and then keeps a ticked "Don't show
/// again". `false` for another family's answer.
pub(crate) fn answer_menu(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(asked) = answer.take_tag::<MenuDelete>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    if MenuDelete::of(&app.session, asked.command).as_ref() != Some(&asked) {
        alerts::report_error(app, tl!("The document or selected layers changed. Please request deletion again."));
        return true;
    }
    // As a menu's command runs: a held Type box is applied first, and the panels show the new state and layer.
    crate::type_box_preview::end_drag(app);
    let revealed = crate::layer_reveal::mark(app);
    let history = crate::panels::history::mark(app);
    let deleted = app.run(asked.command, json!({}));
    crate::layer_reveal::file(app, revealed);
    crate::panels::history::file(app, history);
    match deleted {
        Ok(_) => {
            crate::palette::note_recent(app, asked.command);
            if answer.skip {
                alerts::remember_skip(app, MENU_PREF);
            }
        }
        Err(error) => alerts::report_error(app, error),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;
    use std::sync::Arc;

    fn session(layer: &str) -> photocraft_engine::Session {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width":8,"height":8})).unwrap();
        s.execute("layer.new.layer", json!({"name":layer})).unwrap();
        s
    }

    fn make_app() -> Box<PhotocraftApp> {
        PhotocraftApp::new(session("Ink"), crate::Services::default())
    }

    /// An app whose preferences live in `files`, as one launch of the program.
    fn launch(files: &Arc<craft::settings::testing::MemoryFiles>, session: photocraft_engine::Session) -> Box<PhotocraftApp> {
        let scratch = std::env::temp_dir().join("photocraft-delete-layer-prompt");
        let options = craft::settings::OpenOptions::new(craft::settings::Location::Dir(scratch)).files(files.clone());
        PhotocraftApp::new(session, crate::Services { settings: Some(craft::settings::SettingsStore::open_with(options)), ..Default::default() })
    }

    fn pending(app: &PhotocraftApp) -> craft::ui::dialog::DialogId {
        alerts::prompt_tagged::<PendingDelete>(app).expect("the delete question is open")
    }

    #[test]
    fn confirmation_deletes_once_and_remembers_across_restart() {
        let files = Arc::new(craft::settings::testing::MemoryFiles::new());
        let mut app = launch(&files, session("Ink"));
        let ctx = app.ctx().clone();
        let target = app.session.active().unwrap().active_layer.unwrap();
        let before = app.session.active().unwrap().history.past_len();
        app.run(COMMAND, json!({"__trash":true})).unwrap();
        let id = pending(&app);
        app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        assert!(app.session.active().unwrap().doc.layer(target).is_none());
        assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);
        assert!(app.framework.dialogs.is_empty());
        app.session.undo();
        assert!(app.session.active().unwrap().doc.layer(target).is_some());
        assert!(alerts::dismissed(&app, PREF));
        let mut fresh = launch(&files, session("Fresh"));
        let fresh_layer = fresh.session.active().unwrap().active_layer.unwrap();
        fresh.run(COMMAND, json!({"__trash":true})).unwrap();
        assert!(fresh.framework.dialogs.is_empty());
        assert!(fresh.session.active().unwrap().doc.layer(fresh_layer).is_none(), "a remembered skip deletes without asking");
    }

    /// #30489: a delete that Lock All refuses asks neither the trash button's question nor the group's.
    #[test]
    fn a_lock_all_layer_is_refused_without_a_question() {
        let mut app = make_app();
        for group in [false, true] {
            if group {
                app.session.execute("layer.setProps", json!({"locked": false})).unwrap();
                app.session.execute("layer.groupLayers", json!({})).unwrap();
            }
            app.session.execute("layer.setProps", json!({"locked": true})).unwrap();
            let params = if group { json!({}) } else { json!({"__trash": true}) };
            let error = app.run(COMMAND, params).unwrap_err();
            assert!(error.contains("is locked") && app.framework.dialogs.is_empty(), "group {group}: {error}");
        }
    }

    #[test]
    fn changed_document_refuses_confirmation_and_clear_does_not_prompt() {
        let mut app = make_app();
        let ctx = app.ctx().clone();
        app.run(COMMAND, json!({"__trash":true})).unwrap();
        let id = pending(&app);
        app.session.execute("file.new", json!({"width":8,"height":8})).unwrap();
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        assert!(app.ui.status_error, "the stale answer reports why nothing was deleted");
        assert_eq!(app.session.documents()[0].doc.layer_count(), 2);
        app.run("select.all", json!({})).unwrap();
        app.run("edit.clear", json!({})).unwrap();
        assert!(app.framework.dialogs.is_empty());
    }

    #[test]
    fn only_trash_click_prompts_and_default_delete_binding_is_unchanged() {
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            // PLAN: assumed `PhotocraftApp::with_context(ctx, session, services)` (hub-w1)
            PhotocraftApp::with_context(cc.egui_ctx.clone(), session("Ink"), crate::Services::default())
        });
        h.run_steps(4);
        let id = h.state().session.active().unwrap().active_layer.unwrap();
        h.get_by_label("Delete layer").click();
        h.run_steps(4);
        let question = pending(h.state());
        assert!(h.state().session.active().unwrap().doc.layer(id).is_some());
        let ctx = h.ctx.clone();
        crate::dialogs::cancel(h.state_mut(), &ctx, question).unwrap();
        h.state_mut().run(COMMAND, json!({})).unwrap();
        assert!(h.state().framework.dialogs.is_empty());
        assert!(h.state().session.active().unwrap().doc.layer(id).is_none());
        // The Delete key is the framework's `edit.delete` binding, which `shortcut_dispatch` runs as Clear, so Delete
        // Layer carries no key of its own.
        let delete = photocraft_engine::commands::find(COMMAND).unwrap();
        assert_eq!(delete.shortcut, None);
    }
}
