//! #25819: the Pattern Fill dialog's "Create a new preset from this pattern" button adds a copy of the current pattern
//! to the end of the pattern library, one per click, without a name dialog and without changing the dialog's values;
//! the copies stay after Cancel. Without the GUI, `pattern.duplicate` does the same.

use craft::draw::ui::pattern::{PatternFillDialog, PatternFillOptions};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::Pattern;
use photocraft_engine::pattern_cmds::DUPLICATE;
use photocraft_engine::pattern_fill_cmds as cmds;
use serde_json::json;

use crate::PhotocraftApp;

const NEW_PRESET: &str = "Create a new preset from this pattern";

type H = Harness<'static, Box<PhotocraftApp>>;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app
}

/// The app drawn by its dialog layer, with Layer › New Fill Layer › Pattern… open.
fn harness() -> H {
    let app = app();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, cmds::CREATE, json!({})).unwrap();
    let id = h.state().framework.dialogs.open_dialogs()[0].id;
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    h
}

fn current(h: &H) -> PatternFillOptions {
    h.state().framework.dialogs.get::<PatternFillDialog>().expect("the Pattern Fill dialog is open").current().clone()
}

fn library(app: &PhotocraftApp) -> Vec<Pattern> {
    app.session.patterns.items.clone()
}

fn click(h: &mut H) {
    h.get_by_role_and_label(Role::Button, NEW_PRESET).click();
    h.run_steps(4);
}

/// `copy` is `source` under another id: same name, size and pixels.
fn is_copy_of(copy: &Pattern, source: &Pattern) -> bool {
    copy.id != source.id && copy.name == source.name && (copy.width, copy.height) == (source.width, source.height) && copy.surface == source.surface
}

#[test]
fn each_click_appends_a_copy_of_the_current_pattern_and_keeps_the_dialog_as_it_was() {
    let mut h = harness();
    let opened = current(&h);
    let before = library(h.state());
    let source = before.iter().find(|p| p.id == opened.pattern).expect("the dialog starts on a library pattern").clone();
    let doc = h.state().session.active().unwrap().doc.clone();

    click(&mut h);
    let after = library(h.state());
    assert_eq!(after.len(), before.len() + 1, "one click adds one preset");
    assert_eq!(after[..before.len()], before[..], "the existing presets stay as they were, in order");
    assert!(is_copy_of(after.last().unwrap(), &source), "the new preset at the end is a copy of the dialog's pattern");
    assert_eq!(h.state().framework.dialogs.open_dialogs().len(), 1, "no name dialog opens; Pattern Fill stays open");
    assert_eq!(current(&h), opened, "the dialog keeps its pattern and values");

    click(&mut h);
    click(&mut h);
    let after = library(h.state());
    assert_eq!(after.len(), before.len() + 3, "two more clicks add two more presets");
    let copies = &after[before.len()..];
    assert!(copies.iter().all(|p| is_copy_of(p, &source)), "every new preset is a copy of the dialog's pattern");
    assert!(copies[0].id != copies[1].id && copies[1].id != copies[2].id && copies[0].id != copies[2].id, "each copy is its own preset");
    assert_eq!(current(&h), opened, "the dialog still has its pattern and values");
    assert!(std::sync::Arc::ptr_eq(&doc, &h.state().session.active().unwrap().doc), "the document is not changed by a copy");

    let dialog = h.state().framework.dialogs.open_dialogs()[0].id;
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, dialog).unwrap();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get::<PatternFillDialog>().is_none(), "Cancel closes the dialog");
    assert_eq!(library(h.state())[..], after[..], "Cancel keeps the added presets");
}

#[test]
fn the_copy_command_appends_a_new_preset_without_the_gui() {
    let mut app = app();
    let before = library(&app);
    let source = before.iter().find(|p| p.name == "Bricks").expect("a built-in pattern").clone();
    let first = app.run(DUPLICATE, json!({"pattern": "Bricks"})).unwrap();
    let second = app.run(DUPLICATE, json!({"pattern": source.id})).unwrap();
    let after = library(&app);
    assert_eq!(after.len(), before.len() + 2, "each run adds one preset");
    let copies = &after[before.len()..];
    assert!(copies.iter().all(|p| is_copy_of(p, &source)), "by name or by id, the copy is the named pattern");
    assert_eq!(first["pattern"], json!(copies[0].id), "the reply names the new preset");
    assert_eq!(second["pattern"], json!(copies[1].id), "the reply names the new preset");
    assert_ne!(copies[0].id, copies[1].id, "two copies are two presets");

    assert!(app.run(DUPLICATE, json!({"pattern": "No such pattern"})).is_err(), "an unknown pattern is refused");
    assert!(app.run(DUPLICATE, json!({})).is_err(), "a missing pattern is refused");
    assert_eq!(library(&app).len(), after.len(), "a refused copy adds nothing");
}
