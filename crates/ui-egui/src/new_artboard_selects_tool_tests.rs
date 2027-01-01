//! Only a user confirming New Artboard switches to the Artboard tool (#25789).

use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::json;

use crate::dialogs::testing::{cancel, confirm, show};
use crate::new_layer_ui::testing::top;
use crate::state::Tool;

#[test]
fn new_artboard_selects_the_tool_only_after_interactive_ok() {
    let command = "layer.new.artboard";
    let mut app = crate::new_doc_remember_tests::app();
    app.run("file.new", json!({"width":80,"height":60})).unwrap();
    app.sync_views();
    crate::tool_memory::select(&mut app, Tool::Move);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap();
    show(&mut app);
    let id = top(&app);
    cancel(&mut app, id).unwrap();
    assert_eq!(app.ui.tool, Tool::Move);
    assert!(app.session.active().unwrap().doc.artboards().is_empty());

    app.run(command, json!({"width":32,"height":24})).unwrap();
    assert_eq!(app.ui.tool, Tool::Move);

    let mut action = Action::new("Board", vec![ActionStep::new(command, json!({"width":48,"height":36}))]);
    action.dialogs.insert(0);
    app.session.actions_mut().list.push(action).unwrap();
    // The step's dialog is shown (#25788): the action waits at it, and its OK keeps the tool too.
    app.run("actions.play", json!({"action":"Board"})).unwrap();
    show(&mut app);
    let id = top(&app);
    confirm(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc.artboards().len(), 2);
    assert_eq!(app.ui.tool, Tool::Move);

    crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap();
    show(&mut app);
    let id = top(&app);
    confirm(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc.artboards().len(), 3);
    assert_eq!(app.ui.tool, Tool::Artboard);
}
