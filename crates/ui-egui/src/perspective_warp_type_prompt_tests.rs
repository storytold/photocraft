//! #31109: Perspective Warp on a type layer is live in the Edit menu, asks to rasterize the text first, and opens its
//! session on the rasterized layer. A direct engine call still refuses.

use photocraft_engine::distort_cmds::PERSPECTIVE;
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

/// `enabled` of Perspective Warp in `ui.menu.list`.
fn listed(app: &mut PhotocraftApp) -> bool {
    let list = control(app, "ui.menu.list", json!({}));
    let row = list["result"].as_array().unwrap().iter().find(|row| row["id"] == PERSPECTIVE).cloned();
    row.expect("the item is listed")["enabled"].as_bool().unwrap()
}

#[test]
fn ok_rasterizes_in_one_step_and_opens_the_session_and_cancel_changes_nothing() {
    let mut app = app_with(Kind::Type);
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let before = past(&app);
    assert!(listed(&mut app), "enabled on a type layer");

    menu(&mut app, PERSPECTIVE).unwrap();
    let id = prompt(&app).expect("the question opens");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(prompt(&app).is_none() && app.distort.perspective.is_none());
    assert_eq!((active_content(&app), past(&app)), ("Type", before));

    menu(&mut app, PERSPECTIVE).unwrap();
    let id = prompt(&app).expect("the question opens again");
    answer(&mut app, id);
    assert_eq!((active_content(&app), past(&app)), ("Pixel", before + 1), "{}", app.ui.status);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Rasterize Type"));
    assert_eq!(app.distort.perspective.as_ref().map(|s| s.layer), Some(layer), "the session is open on the layer");

    // Cancelling the session keeps the rasterize step.
    app.distort.perspective = None;
    assert_eq!((active_content(&app), past(&app)), ("Pixel", before + 1));
}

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
        menu(&mut app, PERSPECTIVE).unwrap();
        let id = prompt(&app).expect("the question opens");
        for (command, params) in commands {
            app.run(command, params.clone()).unwrap();
        }
        app.sync_mask_targets();
        let before = past(&app);
        answer(&mut app, id);
        assert_eq!((active_content(&app), past(&app)), ("Type", before), "{case}: OK rasterizes nothing");
        assert!(app.ui.status_error && app.distort.perspective.is_none(), "{case}: {}", app.ui.status);
        assert!(!listed(&mut app), "{case}: greyed");
        assert!(menu(&mut app, PERSPECTIVE).is_err(), "{case}: refused");
        assert!(prompt(&app).is_none(), "{case}: no question");
    }
}

/// Text without pixels has nothing to warp: OK must not cost the user the text. A direct engine call never asks and
/// never rasterizes.
#[test]
fn text_without_pixels_stays_text_and_a_direct_call_refuses() {
    let mut app = app_with(Kind::Type);
    app.run("type.create", json!({"x": 10, "y": 40, "text": " "})).unwrap();
    let before = past(&app);
    menu(&mut app, PERSPECTIVE).unwrap();
    let id = prompt(&app).expect("the question opens");
    answer(&mut app, id);
    assert_eq!((active_content(&app), past(&app)), ("Type", before));
    assert!(app.ui.status_error && app.distort.perspective.is_none());

    // Valid, non-degenerate, non-identity planes, so the call passes the parameter checks and is refused only because
    // the layer is type.
    let params = json!({"planes": [{"src": [[0, 0], [10, 0], [10, 10], [0, 10]], "dst": [[0, 0], [12, 0], [10, 10], [0, 10]]}]});
    let mut app = app_with(Kind::Type);
    let before = past(&app);
    let reply = control(&mut app, "engine.execute", json!({"command": PERSPECTIVE, "params": params}));
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!((active_content(&app), past(&app)), ("Type", before));
    assert!(prompt(&app).is_none());
}

/// Another type layer, or another document whose active type layer has the same id, active when OK comes: nothing is
/// rasterized in either.
#[test]
fn ok_after_a_switch_to_another_layer_or_document_rasterizes_nothing() {
    for other_document in [false, true] {
        let mut app = app_with(Kind::Type);
        menu(&mut app, PERSPECTIVE).unwrap();
        let id = prompt(&app).expect("the question opens");
        if other_document {
            let bytes = photocraft_format::save_to_bytes(&app.session.active().unwrap().doc, &Default::default()).unwrap();
            app.session.add_document(photocraft_format::load_from_bytes(&bytes).unwrap(), None);
        } else {
            app.run("type.create", json!({"x": 10, "y": 70, "text": "Other"})).unwrap();
        }
        let steps = |app: &PhotocraftApp| app.session.documents().iter().map(|st| st.revision).collect::<Vec<_>>();
        let before = steps(&app);
        answer(&mut app, id);
        assert_eq!(steps(&app), before, "other document {other_document}: nothing changed");
        assert_eq!(active_content(&app), "Type");
        assert!(app.ui.status_error && app.distort.perspective.is_none(), "other document {other_document}");
    }
}

use egui_kittest::kittest::Queryable as _;

type H = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// The whole app in a kittest harness, with a type layer active, so key presses travel the real dialog and canvas paths.
fn harness() -> H {
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
        app.run("type.create", json!({"x": 20, "y": 90, "text": "Hello", "size": 60})).unwrap();
        app
    });
    h.run_steps(6);
    h
}

fn choose(h: &mut H) {
    let ctx = h.state().ctx().clone();
    crate::menus::invoke(h.state_mut(), &ctx, PERSPECTIVE, json!({})).unwrap();
    h.run_steps(4);
}

/// Escape pressed in the question goes through the dialog's own key handling (not the Cancel answer): the layer, the
/// document and its history stay as they were and no session opens.
#[test]
fn escape_in_the_question_leaves_everything_unchanged_and_opens_no_session() {
    let mut h = harness();
    let (before, revision) = (past(h.state()), h.state().session.active().unwrap().revision);
    choose(&mut h);
    assert!(prompt(h.state()).is_some(), "the question is open");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    let app = h.state();
    assert!(prompt(app).is_none(), "Escape closes the question");
    assert_eq!((active_content(app), past(app), app.session.active().unwrap().revision), ("Type", before, revision));
    assert!(app.distort.perspective.is_none() && !app.ui.status_error, "{}", app.ui.status);
}

/// OK, then the open session's own Cancel button in the options bar: the "Rasterize Type" step stays and the layer stays pixels.
#[test]
fn cancelling_the_session_with_its_cancel_button_keeps_the_rasterize_step() {
    let mut h = harness();
    let before = past(h.state());
    choose(&mut h);
    let id = prompt(h.state()).expect("the question opens");
    answer(h.state_mut(), id);
    h.run_steps(4);
    assert!(h.state().distort.perspective.is_some(), "the session is open: {}", h.state().ui.status);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel Perspective Warp").click();
    h.run_steps(4);
    let app = h.state();
    assert!(app.distort.perspective.is_none(), "Cancel ends the session");
    assert_eq!((active_content(app), past(app)), ("Pixel", before + 1));
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Rasterize Type"));
}
