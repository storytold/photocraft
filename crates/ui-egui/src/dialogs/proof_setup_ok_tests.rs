//! #27933: applying View > Proof Setup turns Proof Colors on, so the chosen proof is visible at once.

use craft::ui::dialog::DialogId;
use photocraft_engine::color_cmds::ColorExt;
use serde_json::json;

use crate::PhotocraftApp;

fn open(app: &mut PhotocraftApp) -> DialogId {
    crate::filter_dialog::open(app, "view.proofSetup").unwrap()
}

#[test]
fn ok_turns_proof_colors_on_and_cancel_leaves_it_alone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let first = app.session.active().unwrap().doc.id;
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let second = app.session.active().unwrap().doc.id;
    let other = app.session.color().proof(first);
    let steps = app.session.active().unwrap().history.past_len();

    // Cancel (and Escape, which cancels) changes nothing.
    let before = app.session.color().proof(second);
    let dialog = open(&mut app);
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    assert_eq!(app.session.color().proof(second), before);
    assert!(!before.enabled);

    // OK with no field changed.
    let dialog = open(&mut app);
    crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
    assert!(app.session.color().proof(second).enabled);

    // OK with Proof Colors already on keeps it on.
    let dialog = open(&mut app);
    crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
    assert!(app.session.color().proof(second).enabled);

    // The command does the same and says so.
    app.run("view.proofColors", json!({"on": false})).unwrap();
    let reply = app.run("view.proofSetup", json!({"profile": "srgb"})).unwrap();
    assert_eq!(reply["proofColors"], true);
    assert!(app.session.color().proof(second).enabled);

    assert_eq!(app.session.color().proof(first), other, "the other document keeps its own proof state");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
}
