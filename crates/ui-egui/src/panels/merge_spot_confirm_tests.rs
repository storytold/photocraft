//! #27563: Merge Spot Channel in the Channels panel menu asks "Flatten layers?" with OK and Cancel when the document has
//! more than one layer. OK merges in one `Merge Spot Channel` step, Cancel and Escape change nothing, a document with
//! one layer merges at once, and `channel.mergeSpot` run directly never asks.

use super::*;
use craft::ui::dialog::{DialogId, StandardPrompt};

use crate::dialogs::alerts;
use crate::dialogs::merge_spot_prompt::MergeSpot;

/// 32 x 24 with a Background, a "Top" layer when `layered`, an "Alpha 1" channel and a spot channel "Ink" (listed first),
/// targeted.
fn app_with_spot(layered: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    if layered {
        app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
        app.run("edit.fill", json!({"contents": "black"})).unwrap();
    }
    app.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 24})).unwrap();
    app.run("channel.newSpot", json!({"name": "Ink", "color": "#0000ff", "solidity": 100})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("channel.target", json!({"channel": 0})).unwrap();
    app
}

fn channels(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().doc.channels.iter().map(|c| c.name.clone()).collect()
}

fn layers(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l.name.clone()).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn merge(app: &mut PhotocraftApp, ctx: &egui::Context) {
    assert!(run_fired(app, ctx, &CommandRef::from(ChannelsCommands::MergeSpot)));
}

fn question(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<MergeSpot>(app)
}

#[test]
fn a_layered_document_asks_flatten_layers_with_ok_and_cancel() {
    let mut app = app_with_spot(true);
    let ctx = app.ctx().clone();
    let (before, n) = ((layers(&app), channels(&app)), steps(&app));
    merge(&mut app, &ctx);
    assert!(question(&app).is_some(), "the merge asks first");
    let prompt = app.framework.dialogs.get::<StandardPrompt>().unwrap();
    let host = app.framework.host();
    assert_eq!(prompt.shown_message(host), "Flatten layers?");
    let buttons: Vec<String> = prompt.shown_buttons(host).into_iter().map(|(_, label)| label).collect();
    assert_eq!(buttons, ["OK", "Cancel"]);
    assert_eq!(((layers(&app), channels(&app)), steps(&app)), (before, n), "nothing changes while it asks");
}

#[test]
fn ok_flattens_and_merges_in_one_step() {
    let mut app = app_with_spot(true);
    let ctx = app.ctx().clone();
    let (before, n) = ((layers(&app), channels(&app)), steps(&app));
    merge(&mut app, &ctx);
    let id = question(&app).unwrap();
    let _ = crate::panels::history::take(&mut app);
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(question(&app).is_none());
    assert!(crate::panels::history::take(&mut app).is_some(), "the History panel shows the new step");
    assert_eq!(layers(&app), ["Background"], "the layers are flattened");
    assert_eq!(channels(&app), ["Alpha 1"], "the spot channel is merged, the alpha kept");
    assert_eq!(steps(&app), n + 1, "one step");
    let st = app.session.active().unwrap();
    assert_eq!(st.history.undo_label(), Some("Merge Spot Channel"));
    assert!(app.session.undo());
    assert_eq!(((layers(&app), channels(&app)), steps(&app)), (before, n), "one undo brings layers and channel back");
}

#[test]
fn cancel_and_escape_change_nothing() {
    for escape in [false, true] {
        let mut app = app_with_spot(true);
        let ctx = app.ctx().clone();
        let (before, n) = ((layers(&app), channels(&app)), steps(&app));
        merge(&mut app, &ctx);
        let id = question(&app).unwrap();
        if escape {
            crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
        } else {
            app.framework.dialogs.set_json_field(&ctx, id, "choice", json!("cancel")).unwrap();
            crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        }
        assert!(question(&app).is_none(), "escape {escape}: the question closes");
        assert_eq!(((layers(&app), channels(&app)), steps(&app)), (before, n), "escape {escape}: nothing changes");
    }
}

#[test]
fn a_document_with_only_a_background_merges_at_once() {
    let mut app = app_with_spot(false);
    let ctx = app.ctx().clone();
    let n = steps(&app);
    merge(&mut app, &ctx);
    assert!(question(&app).is_none(), "nothing to flatten, nothing to ask");
    assert_eq!(channels(&app), ["Alpha 1"]);
    assert_eq!(steps(&app), n + 1);
}

#[test]
fn ok_after_the_document_changed_merges_nothing() {
    // An edit meanwhile: the targeted spot channel may no longer be the one asked about.
    let mut app = app_with_spot(true);
    let ctx = app.ctx().clone();
    merge(&mut app, &ctx);
    let id = question(&app).unwrap();
    app.run("channel.new", json!({"name": "Later"})).unwrap();
    let (before, n) = ((layers(&app), channels(&app)), steps(&app));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(((layers(&app), channels(&app)), steps(&app)), (before, n), "an edit meanwhile: nothing merges");

    // Another document became active.
    let mut app = app_with_spot(true);
    merge(&mut app, &ctx);
    let id = question(&app).unwrap();
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let (before, n) = (layers(&app), steps(&app));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!((layers(&app), steps(&app)), (before, n), "the other document is not flattened");
    assert_eq!(app.session.documents().len(), 2);
}

#[test]
fn the_command_run_directly_never_asks() {
    let mut app = app_with_spot(true);
    app.run("channel.mergeSpot", json!({"channel": 0})).unwrap();
    assert!(question(&app).is_none());
    assert_eq!(layers(&app), ["Background"]);
    assert_eq!(channels(&app), ["Alpha 1"]);
}

#[test]
fn ok_after_the_document_was_reopened_with_its_id_merges_nothing() {
    // The same ID and revision, but another opening of the document.
    let mut app = app_with_spot(true);
    let ctx = app.ctx().clone();
    merge(&mut app, &ctx);
    let id = question(&app).unwrap();
    let (doc, revision) = app.session.active().map(|st| ((*st.doc).clone(), st.revision)).unwrap();
    let index = app.session.active_index().unwrap();
    app.session.close(index);
    app.session.add_document(doc, None);
    app.session.active_mut().unwrap().revision = revision;
    let (before, n) = ((layers(&app), channels(&app)), steps(&app));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(((layers(&app), channels(&app)), steps(&app)), (before, n), "a reopened document is not the one asked about");
}

#[test]
fn two_layers_that_share_an_id_still_ask() {
    let mut app = app_with_spot(false);
    app.session
        .edit("fixture", |doc, _| {
            let twin = doc.layers[0].clone();
            doc.layers.push(twin);
            Ok(())
        })
        .unwrap();
    assert_eq!(app.session.active().unwrap().doc.walk().len(), 2);
    let ctx = app.ctx().clone();
    merge(&mut app, &ctx);
    assert!(question(&app).is_some(), "two layers to flatten");
}

#[test]
fn a_refused_merge_does_not_ask() {
    // Grayscale has no colours to print the ink in (#32128): the merge is refused, with or without layers.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24, "mode": "grayscale"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 24})).unwrap();
    app.run("channel.newSpot", json!({"name": "Ink", "color": "#0000ff", "solidity": 100})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("channel.target", json!({"channel": 0})).unwrap();
    assert_eq!(layers(&app), ["Background", "Top"], "a layered Grayscale document");
    assert!(app.session.disabled_reason_with("channel.mergeSpot", &json!({"channel": 0})).is_some());
    let ctx = app.ctx().clone();
    let (before, n) = ((layers(&app), channels(&app)), steps(&app));
    merge(&mut app, &ctx);
    assert!(question(&app).is_none(), "no question for a merge that is refused");
    assert_eq!(((layers(&app), channels(&app)), steps(&app)), (before, n));
}

#[test]
fn ok_after_a_switch_away_and_back_merges_nothing() {
    // Another document was active while the question was open, even if nothing was edited.
    let mut app = app_with_spot(true);
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("document.activate", json!({"document": 0})).unwrap();
    merge(&mut app, &ctx);
    let id = question(&app).unwrap();
    app.run("document.activate", json!({"document": 1})).unwrap();
    app.run("document.activate", json!({"document": 0})).unwrap();
    let (before, n) = ((layers(&app), channels(&app)), steps(&app));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(((layers(&app), channels(&app)), steps(&app)), (before, n), "a switch away and back: nothing merges");
}
