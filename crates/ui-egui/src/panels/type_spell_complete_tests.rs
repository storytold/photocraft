//! #14178: at the end of the scope Check Spelling shows "Spell check complete." with one OK, which closes the alert and
//! the dialog as Done does; with nothing to correct only the alert shows.

use craft::automation::actions::{Action, ActionStep};
use craft::ui::dialog::StandardPrompt;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::actions_cmds::ActionsExt as _;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A new document with one type layer holding `text`.
fn document(app: &mut PhotocraftApp, text: &str) {
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 60, "text": text})).unwrap();
    app.sync_views();
}

/// The dialog host over [`document`].
fn harness(text: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    document(&mut app, text);
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1000.0, 700.0)).build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn open(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.checkSpelling", json!({})).unwrap();
    h.run_steps(3);
}

fn click(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

fn dialog_open(h: &H) -> bool {
    h.state().framework.dialogs.is_open::<CheckSpellingDialog>()
}

fn complete_shown(h: &H) -> bool {
    crate::dialogs::alerts::prompt_tag::<SpellAsk>(h.state()) == Some(&SpellAsk::Complete)
}

fn layer_text(h: &H) -> String {
    let st = h.state().session.active().unwrap();
    let photocraft_doc::LayerContent::Text(t) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("not text") };
    t.text.clone()
}

#[test]
fn the_end_of_a_run_shows_the_alert_and_its_ok_ends_the_run() {
    let mut h = harness("Teh cat");
    open(&mut h);
    assert!(dialog_open(&h) && !complete_shown(&h));
    click(&mut h, "Change");
    assert!(complete_shown(&h), "the last word handled");
    assert!(h.query_all_by_label("Spell check complete.").next().is_some());
    assert!(h.query_by_label("Don't show again").is_none(), "not needed by this item");
    click(&mut h, "OK");
    assert!(!dialog_open(&h), "OK also closes the dialog");
    assert!(h.state().ui.type_panels.spell.is_none());
    assert!(h.state().framework.dialogs.get::<StandardPrompt>().is_none());
    assert_eq!(layer_text(&h), "The cat");

    // With nothing to correct only the alert shows.
    document(h.state_mut(), "hello world");
    open(&mut h);
    assert!(!dialog_open(&h), "no dialog");
    assert!(complete_shown(&h));
    click(&mut h, "OK");
    assert!(h.state().ui.type_panels.spell.is_none());
    assert!(h.state().framework.dialogs.get::<StandardPrompt>().is_none());

    // An action paused at Check Spelling goes on after OK.
    document(h.state_mut(), "Teh cat");
    let mut a = Action::new(
        "Spell",
        vec![ActionStep::new("edit.checkSpelling", json!({"allLayers": true})), ActionStep::new("layer.renameLayer", json!({"name": "Tail"}))],
    );
    a.dialogs.insert(0);
    h.state_mut().session.actions_mut().list.push(a).unwrap();
    crate::actions::play(h.state_mut(), &json!({"action": "Spell"})).unwrap();
    h.run_steps(3);
    assert!(h.state().ui.type_panels.spell.as_ref().is_some_and(|d| d.resume.is_some()), "paused at the dialog");
    click(&mut h, "Ignore");
    assert!(complete_shown(&h));
    click(&mut h, "OK");
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "Tail", "the action went on");
}
