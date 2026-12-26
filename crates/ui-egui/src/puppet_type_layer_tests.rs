//! #29675: the pin warp on a type layer is live in the Edit menu, asks to rasterize the text first, and opens its
//! session on the rasterized layer.

use serde_json::{Value, json};

use super::tests::{active_content, answer, app_with, menu, past, prompt};
use super::*;

fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &request) {
        crate::control::Reply::Done(reply) => reply,
        _ => panic!("{method}: deferred"),
    }
}

/// `enabled` of the pin warp in `ui.menu.list`.
fn listed(app: &mut PhotocraftApp) -> bool {
    let list = control(app, "ui.menu.list", json!({}));
    let row = list["result"].as_array().unwrap().iter().find(|row| row["id"] == PUPPET).cloned();
    row.expect("the item is listed")["enabled"].as_bool().unwrap()
}

#[test]
fn ok_rasterizes_in_one_step_and_opens_the_session_and_cancel_changes_nothing() {
    let mut app = app_with(Kind::Type);
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let before = past(&app);
    assert!(listed(&mut app));

    menu(&mut app, PUPPET).unwrap();
    let id = prompt(&app).expect("the question opens");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(prompt(&app).is_none() && app.distort.puppet.is_none());
    assert_eq!((active_content(&app), past(&app)), ("Type", before));

    menu(&mut app, PUPPET).unwrap();
    let id = prompt(&app).expect("the question opens again");
    answer(&mut app, id);
    assert_eq!((active_content(&app), past(&app)), ("Pixel", before + 1), "{}", app.ui.status);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Rasterize Type"));
    assert_eq!(app.distort.puppet.as_ref().map(|s| s.layer), Some(layer), "the session is open on the layer");
}

/// The greyed cases, and OK after one of them came up while the question was open.
#[test]
fn a_selection_a_lock_a_hidden_layer_and_a_targeted_mask_keep_it_greyed() {
    let cases: [(&str, &[(&str, Value)]); 4] = [
        ("selection", &[("select.rect", json!({"x": 5, "y": 5, "width": 60, "height": 60}))]),
        ("position lock", &[("layer.setProps", json!({"locks": {"position": true}}))]),
        ("hidden", &[("layer.setProps", json!({"visible": false}))]),
        ("mask", &[("layer.layerMask.revealAll", json!({})), ("channel.target", json!({"channel": "mask"}))]),
    ];
    for (case, commands) in cases {
        let mut app = app_with(Kind::Type);
        menu(&mut app, PUPPET).unwrap();
        let id = prompt(&app).expect("the question opens");
        for (command, params) in commands {
            app.run(command, params.clone()).unwrap();
        }
        app.sync_mask_targets();
        let before = past(&app);
        answer(&mut app, id);
        assert_eq!((active_content(&app), past(&app)), ("Type", before), "{case}: OK rasterizes nothing");
        assert!(app.ui.status_error && app.distort.puppet.is_none(), "{case}: {}", app.ui.status);
        assert!(!listed(&mut app), "{case}: greyed");
        assert!(menu(&mut app, PUPPET).is_err(), "{case}: refused");
        assert!(prompt(&app).is_none(), "{case}: no question");
    }
}

/// Text without pixels has nothing to warp: OK must not cost the user the text.
#[test]
fn text_without_pixels_stays_text_and_a_direct_call_never_asks() {
    let mut app = app_with(Kind::Type);
    app.run("type.create", json!({"x": 10, "y": 40, "text": " "})).unwrap();
    let before = past(&app);
    menu(&mut app, PUPPET).unwrap();
    let id = prompt(&app).expect("the question opens");
    answer(&mut app, id);
    assert_eq!((active_content(&app), past(&app)), ("Type", before));
    assert_eq!(app.session.active().unwrap().history.redo_labels().next(), None, "nothing was rasterized and taken back");
    assert!(app.ui.status_error && app.distort.puppet.is_none());

    for params in [json!({}), json!({"pins": [{"src": [20, 30], "dst": [25, 35]}]})] {
        let mut app = app_with(Kind::Type);
        let reply = control(&mut app, "engine.execute", json!({"command": PUPPET, "params": params}));
        assert_eq!(reply["ok"], false, "{reply}");
        assert_eq!(active_content(&app), "Type");
        assert!(prompt(&app).is_none());
    }
}

/// Another type layer, or another document whose active type layer has the same id, active when OK comes: nothing is
/// rasterized in either.
#[test]
fn ok_after_a_switch_to_another_layer_or_document_rasterizes_nothing() {
    for other_document in [false, true] {
        let mut app = app_with(Kind::Type);
        menu(&mut app, PUPPET).unwrap();
        let id = prompt(&app).expect("the question opens");
        let layer = app.session.active().unwrap().active_layer;
        if other_document {
            let bytes = photocraft_format::save_to_bytes(&app.session.active().unwrap().doc, &Default::default()).unwrap();
            app.session.add_document(photocraft_format::load_from_bytes(&bytes).unwrap(), None);
        } else {
            app.run("type.create", json!({"x": 10, "y": 70, "text": "Other"})).unwrap();
        }
        assert_eq!((active_content(&app), app.session.active().unwrap().active_layer == layer), ("Type", other_document));
        assert_eq!(menu(&mut app, PUPPET), Err("answer the open question first".into()));
        assert_eq!(prompt(&app), Some(id));
        let steps = |app: &PhotocraftApp| app.session.documents().iter().map(|st| st.revision).collect::<Vec<_>>();
        let before = steps(&app);
        answer(&mut app, id);
        assert_eq!(steps(&app), before, "other document {other_document}: nothing changed");
        assert!(app.ui.status_error && app.distort.puppet.is_none(), "other document {other_document}");
    }
}

/// Remove strokes that come in while the question is open hold the pin warp: OK rasterizes nothing.
#[test]
fn ok_with_remove_strokes_waiting_rasterizes_nothing() {
    let mut app = app_with(Kind::Type);
    menu(&mut app, PUPPET).unwrap();
    let id = prompt(&app).expect("the question opens");
    app.ui.tool = crate::Tool::Remove;
    app.remove_pending.push(json!({}));
    assert!(crate::retouch_ui::wait::blocks(&app, PUPPET));
    let before = past(&app);
    answer(&mut app, id);
    assert_eq!((active_content(&app), past(&app)), ("Type", before), "OK rasterizes nothing");
    assert!(app.ui.status_error && app.distort.puppet.is_none(), "{}", app.ui.status);
    assert!(!listed(&mut app), "greyed");
}

/// The open question is answered with OK while an automation policy refuses the pin warp: returns once it is answered.
fn answer_with_the_session_refused(app: &mut PhotocraftApp) {
    menu(app, PUPPET).unwrap();
    let id = prompt(app).expect("the question opens");
    app.automation_input = true;
    app.services.automation_command =
        Some(Box::new(|command, _| if command == PUPPET { Err(photocraft_engine::EngineError::Other("denied pin warp".into())) } else { Ok(()) }));
    answer(app, id);
}

/// What the history holds: the past steps, the last one's name, the redo names and the document.
fn history_of(app: &PhotocraftApp) -> (usize, Option<String>, Vec<String>, std::sync::Arc<photocraft_doc::Document>) {
    let st = app.session.active().unwrap();
    (st.history.past_len(), st.history.undo_label().map(str::to_owned), st.history.redo_labels().map(str::to_owned).collect(), st.doc.clone())
}

/// A refusal only the invoke sees (an automation policy that came in while the question was open) takes the rasterize
/// step back: the layer stays editable text and no session opens.
#[test]
fn a_late_refusal_of_the_session_takes_the_rasterize_step_back() {
    let mut app = app_with(Kind::Type);
    let before = history_of(&app);
    answer_with_the_session_refused(&mut app);
    assert_eq!(active_content(&app), "Type", "the rasterize step is taken back");
    let after = history_of(&app);
    assert_eq!((&after.0, &after.1, &after.2), (&before.0, &before.1, &before.2));
    assert!(std::sync::Arc::ptr_eq(&after.3, &before.3), "the document is the one before the question");
    assert!(app.ui.status_error && app.distort.puppet.is_none(), "{}", app.ui.status);
    assert!(app.ui.status.contains("denied pin warp"), "{}", app.ui.status);
}

/// In linear history the rasterize step discards the states that had been undone: taking it back brings them back, so
/// the refused request leaves the edit redoable.
#[test]
fn a_late_refusal_keeps_the_redo_states_of_linear_history() {
    let mut app = app_with(Kind::Type);
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(active_content(&app), "Type");
    let before = history_of(&app);
    assert!(!before.2.is_empty(), "a state waits to be redone");
    assert!(!app.session.active().unwrap().history.non_linear);
    answer_with_the_session_refused(&mut app);
    assert_eq!(active_content(&app), "Type", "{}", app.ui.status);
    let after = history_of(&app);
    assert_eq!((&after.0, &after.1, &after.2), (&before.0, &before.1, &before.2), "{}", app.ui.status);
    assert!(std::sync::Arc::ptr_eq(&after.3, &before.3));
    assert!(app.distort.puppet.is_none());
    app.run("edit.redo", json!({})).unwrap();
    assert!(history_of(&app).2.is_empty(), "the undone edit can still be redone");
}

/// In non-linear history the rasterize step moved a state that had been undone to the past side: the restore puts it
/// back on the redo side, where an undo would have left the one before it.
#[test]
fn a_late_refusal_keeps_the_redo_states_of_non_linear_history() {
    let mut app = app_with(Kind::Type);
    app.run("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(active_content(&app), "Type");
    let before = history_of(&app);
    assert!(!before.2.is_empty(), "a state waits to be redone");
    answer_with_the_session_refused(&mut app);
    assert_eq!(active_content(&app), "Type");
    let after = history_of(&app);
    assert_eq!((&after.0, &after.1, &after.2), (&before.0, &before.1, &before.2), "{}", app.ui.status);
    assert!(std::sync::Arc::ptr_eq(&after.3, &before.3));
    assert!(app.distort.puppet.is_none());
}

/// With History States at 1 the rasterize step dropped the state before it: the rollback brings it back.
#[test]
fn a_late_refusal_brings_back_the_state_the_history_limit_dropped() {
    let mut app = app_with(Kind::Type);
    app.session.active_mut().unwrap().history.max_states = 1;
    let before = history_of(&app);
    answer_with_the_session_refused(&mut app);
    assert_eq!(active_content(&app), "Type", "{}", app.ui.status);
    let after = history_of(&app);
    assert_eq!((&after.0, &after.1, &after.2), (&before.0, &before.1, &before.2));
    assert!(std::sync::Arc::ptr_eq(&after.3, &before.3));
    assert!(app.distort.puppet.is_none());
}
