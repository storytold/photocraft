//! #14183: Check All Layers keeps the state Check Spelling was last closed with.

use craft::automation::actions::{Action, ActionStep};
use craft::ui::dialog::StackDialog as _;
use photocraft_engine::actions_cmds::ActionsExt as _;

use super::*;

/// Edit › Check Spelling… as the menu runs it; whether it opens with Check All Layers ticked.
fn open(app: &mut PhotocraftApp, params: Value) -> bool {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.checkSpelling", params).unwrap();
    ticked(app)
}

fn ticked(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.get::<CheckSpellingDialog>().expect("the dialog is open").all_layers_checked()
}

fn tick(app: &mut PhotocraftApp, on: bool) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.get_mut::<CheckSpellingDialog>().unwrap().set_json_field(&ctx, "allLayers", json!(on)).unwrap();
    take(app, &ctx);
}

fn done(app: &mut PhotocraftApp) {
    let id = app.framework.dialogs.get::<CheckSpellingDialog>().unwrap().id();
    crate::dialogs::testing::confirm(app, id).unwrap();
    assert!(app.ui.type_panels.spell.is_none(), "Done closed the dialog");
}

#[test]
fn check_all_layers_opens_as_the_users_last_run_was_closed() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 60, "text": "Teh cat"})).unwrap();
    assert!(open(&mut app, json!({})), "the first open is on");
    tick(&mut app, false);
    assert!(!open(&mut app, json!({})), "the menu reopening an open dialog keeps its state");
    done(&mut app);

    // A recorded run opens unticked as the last one was closed, and records that.
    app.run("actions.record", json!({"name": "Recorded"})).unwrap();
    assert!(!open(&mut app, json!({})), "unticked as it was closed");
    done(&mut app);
    app.run("actions.stop", json!({})).unwrap();
    assert_eq!(app.session.actions().list.action(0).unwrap().steps, vec![ActionStep::new("edit.checkSpelling", json!({"allLayers": false}))]);

    // A played step neither reads nor changes the remembered state.
    let mut a = Action::new("Played", vec![ActionStep::new("edit.checkSpelling", json!({"allLayers": true}))]);
    a.dialogs.insert(0);
    app.session.actions_mut().list.push(a).unwrap();
    crate::actions::play(&mut app, &json!({"action": "Played"})).unwrap();
    assert!(app.ui.type_panels.spell.as_ref().is_some_and(|d| d.resume.is_some()), "the step paused at its dialog");
    assert!(ticked(&app), "the step opens with its own Check All Layers");
    done(&mut app);
    assert!(!open(&mut app, json!({})), "the menu still opens with the state its own run was closed with");
    done(&mut app);

    // An explicit param wins, and its run is remembered too.
    assert!(open(&mut app, json!({"allLayers": true})), "the param wins");
    done(&mut app);
    assert!(open(&mut app, json!({})), "the param's run was closed ticked");

    // Turned off and on again, each remembered.
    tick(&mut app, false);
    done(&mut app);
    assert!(!open(&mut app, json!({})));
    tick(&mut app, true);
    done(&mut app);
    assert!(open(&mut app, json!({})));

    tick(&mut app, false);
    done(&mut app);
    app.run("select.deselectLayers", json!({})).unwrap();
    assert!(open(&mut app, json!({})), "off needs a layer to check");
}
