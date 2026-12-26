//! Layer › Delete › Layer and Hidden Layers ask first when picked in a menu (#30494).

use craft::keymap::CommandRef;
use craft::ui::runtime::commands::{FirePhase, FireSource, Fired};
use egui::{Key, Modifiers};
use serde_json::json;

use super::alerts;
use super::delete_group_alert::PendingGroupDelete;
use super::delete_layer_prompt::{MENU_PREF, MenuDelete};
use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::{app_harness, tap};

const LAYER: &str = "layer.delete";
const HIDDEN: &str = "layer.delete.hiddenLayers";

/// A Background and the layers A, B, Hidden (hidden) and Top, which is active.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    for name in ["A", "B", "Hidden", "Top"] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        if name == "Hidden" {
            app.run("layer.hideLayers", json!({})).unwrap();
        }
    }
    app.ui.tool = crate::state::Tool::Move;
    app
}

/// Picks `command` in a menu.
fn pick(app: &mut PhotocraftApp, command: &str) {
    let ctx = app.ctx().clone();
    crate::shortcut_dispatch::run_fired(app, &ctx, &[Fired::new(CommandRef::new(command), FireSource::Menu, FirePhase::Press, 0.0)]);
}

fn asking(app: &PhotocraftApp) -> bool {
    alerts::prompt_tagged::<MenuDelete>(app).is_some()
}

/// Answers the open question Yes with the box as given.
fn yes(app: &mut PhotocraftApp, skip: bool) {
    let id = alerts::prompt_tagged::<MenuDelete>(app).expect("the question is open");
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(skip)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().doc.layers.iter().map(|layer| layer.name.clone()).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn a_menu_pick_asks_and_the_delete_key_does_not() {
    let mut h = app_harness(app());
    for (command, layer) in [(LAYER, "Top"), (HIDDEN, "Hidden")] {
        let (layers, before) = (names(h.state()), steps(h.state()));
        for key in [Key::Escape, Key::Enter] {
            pick(h.state_mut(), command);
            h.run_steps(4);
            assert!(asking(h.state()), "{command} asks");
            assert_eq!((names(h.state()), steps(h.state())), (layers.clone(), before), "{command} waits for the answer");
            tap(&mut h, key, Modifiers::NONE);
            h.run_steps(4);
            assert!(!asking(h.state()), "{key:?} answers {command}");
            let deleted = key == Key::Enter;
            let left: Vec<String> = layers.iter().filter(|name| !(deleted && *name == layer)).cloned().collect();
            assert_eq!(names(h.state()), left, "{command}, {key:?}");
            assert_eq!(steps(h.state()), before + usize::from(deleted), "{command}, {key:?}");
        }
    }
    let layers = names(h.state()).len();
    tap(&mut h, Key::Delete, Modifiers::NONE);
    assert!(!h.state().dialog_open(), "the key never asks");
    assert_eq!(names(h.state()).len(), layers - 1);
}

#[test]
fn one_box_silences_every_question_but_the_groups_until_the_reset() {
    let mut app = app();
    pick(&mut app, HIDDEN);
    yes(&mut app, true);
    assert!(alerts::dismissed(&app, MENU_PREF));
    pick(&mut app, LAYER);
    assert!(!asking(&app));
    assert_eq!(names(&app).len(), 3, "Hidden and Top are gone");
    assert_eq!(app.session.journal.last(), Some(&(LAYER.to_owned(), json!({}))), "a recorded step doesn't hold the menu's mark");

    app.run("layer.groupLayers", json!({})).unwrap();
    pick(&mut app, LAYER);
    let group = alerts::prompt_tagged::<PendingGroupDelete>(&app).expect("a group still asks its own question");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, group).unwrap();

    app.run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    app.run("select.allLayers", json!({})).unwrap();
    assert!(app.session.active().unwrap().selected_layers().len() > 1);
    let before = steps(&app);
    // The control channel's menu click is a menu pick too.
    app.control_invoked = true;
    app.programmatic_playback = true;
    crate::menus::invoke(&mut app, &ctx, LAYER, json!({})).unwrap();
    assert!(!asking(&app) && steps(&app) == before + 1, "a script never waits for an answer");
    app.run("edit.undo", json!({})).unwrap();
    app.programmatic_playback = false;
    crate::menus::invoke(&mut app, &ctx, LAYER, json!({})).unwrap();
    assert!(asking(&app), "a group among several layers has no question of its own");
    yes(&mut app, false);
    assert_eq!(steps(&app), before + 1);
}
