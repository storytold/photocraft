//! #17691: synthetic painted documents exercise the unavailable History source without losing the saved Eraser option.

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn app(stored: bool) -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 120, "height": 80, "background": "transparent"})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
    let snapshot = app.run("history.newSnapshot", json!({"name": "Source"})).unwrap()["snapshot"].as_u64().unwrap();
    app.run("history.setSource", json!({"snapshot": snapshot})).unwrap();
    app.ui.tool = Tool::Eraser;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run(
        "tools.setBrush",
        json!({"brush": {"size": 15, "hardness": 1.0, "opacity": 1.0, "flow": 1.0, "pressureSize": false, "smoothing": {"amount": 0.0}}}),
    )
    .unwrap();
    app.ui.tool_options.erase_to_history = stored;
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();
    (app, snapshot)
}

fn resize(app: &mut PhotocraftApp) {
    app.run("image.canvasSize", json!({"width": 140, "height": 80})).unwrap();
}

fn harness(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(2000.0, 160.0)).with_max_steps(64).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            super::members(app, ui, Tool::Eraser);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn checkbox(h: &H) -> (bool, bool) {
    let node = h.get_by_role_and_label(Role::CheckBox, "Erase to History");
    (!node.accesskit_node().is_disabled(), node.accesskit_node().toggled() == Some(Toggled::True))
}

fn alpha(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3]
}

fn stroke(app: &mut PhotocraftApp, modifiers: Modifiers, drag: bool) {
    tool_event(app, ToolEvent::Down { x: 50.0, y: 40.0, pressure: 1.0 }, modifiers);
    let end = if drag { 70.0 } else { 50.0 };
    if drag {
        tool_event(app, ToolEvent::Move { x: end, y: 40.0, pressure: 1.0 }, modifiers);
    }
    tool_event(app, ToolEvent::Up { x: end, y: 40.0 }, modifiers);
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _receiver) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &request) {
        crate::control::Reply::Done(reply) => reply,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

#[test]
fn dimension_changes_hide_the_saved_choice_and_undo_restores_it() {
    for (command, params) in [
        ("image.canvasSize", json!({"width": 140, "height": 80})),
        ("image.imageSize", json!({"width": 60, "height": 40})),
        ("image.crop", json!({"x": 0, "y": 0, "width": 100, "height": 60})),
        ("image.imageRotation.90cw", json!({})),
    ] {
        let mut h = harness(app(true).0);
        assert_eq!(checkbox(&h), (true, true));
        h.state_mut().run(command, params).unwrap();
        h.run_steps(4);
        assert_eq!(checkbox(&h), (false, false), "{command}");
        assert!(h.state().ui.tool_options.erase_to_history, "{command}: the stored choice remains on");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.run_steps(4);
        assert_eq!(checkbox(&h), (true, true), "{command}: Undo restores availability and the stored choice");
    }
}

#[test]
fn an_unrelated_options_edit_does_not_write_back_the_unchecked_presentation() {
    let mut h = harness(app(true).0);
    resize(h.state_mut());
    h.run_steps(4);
    assert_eq!(checkbox(&h), (false, false));
    h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("50".into()));
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(h.state().session.tools.brush.opacity < 1.0, "the other option was edited");
    assert!(h.state().ui.tool_options.erase_to_history);
    assert_eq!(checkbox(&h), (false, false));
}

#[test]
fn plain_clicks_and_drags_erase_in_all_three_modes_with_either_stored_flag() {
    for mode in ["brush", "pencil", "block"] {
        for stored in [false, true] {
            for drag in [false, true] {
                let (mut app, _) = app(stored);
                resize(&mut app);
                app.ui.tool_options.eraser_mode = mode.into();
                let before = app.session.active().unwrap().history.past_len();
                assert!(alpha(&app, 50, 40) > 0.99);
                stroke(&mut app, Modifiers::NONE, drag);
                assert!(alpha(&app, 50, 40) < 0.01, "{mode}, stored={stored}, drag={drag}");
                let st = app.session.active().unwrap();
                assert_eq!(st.history.past_len(), before + 1);
                assert_eq!(st.history.entries().last().map(String::as_str), Some("Eraser"));
                assert!(app.framework.dialogs.open_dialogs().is_empty());
                assert_eq!(app.ui.tool_options.erase_to_history, stored);
            }
        }
    }
}

#[test]
fn alt_clicks_and_drags_show_an_inspectable_alert_without_paint_or_history() {
    for mode in ["brush", "pencil", "block"] {
        for stored in [false, true] {
            for drag in [false, true] {
                let (mut app, _) = app(stored);
                resize(&mut app);
                app.ui.tool_options.eraser_mode = mode.into();
                let before = app.session.active().unwrap().doc.clone();
                let steps = app.session.active().unwrap().history.past_len();
                stroke(&mut app, Modifiers::ALT, drag);
                assert_eq!(app.session.active().unwrap().doc, before);
                assert_eq!(app.session.active().unwrap().history.past_len(), steps);
                let inspect = call(&mut app, "ui.inspect", json!({}));
                let dialogs = inspect["result"]["dialogs"].as_array().unwrap();
                assert_eq!(dialogs.len(), 1, "{mode}, stored={stored}, drag={drag}: {inspect}");
                let message = dialogs[0]["fields"]["message"].as_str().unwrap().to_lowercase();
                assert!(message.contains("canvas") && message.contains("history") && message.contains("different sizes"), "{message}");
                assert_eq!(call(&mut app, "ui.dialog.confirm", json!({"dialog": dialogs[0]["id"]}))["ok"], true);
                assert!(app.framework.dialogs.open_dialogs().is_empty());
                assert_eq!(app.ui.tool_options.erase_to_history, stored);
            }
        }
    }
}

#[test]
fn shift_without_an_anchor_erases_or_alerts_instead_of_connecting() {
    for drag in [false, true] {
        let (mut plain, _) = app(true);
        resize(&mut plain);
        assert!(plain.last_stroke_end.is_none());
        let steps = plain.session.active().unwrap().history.past_len();
        stroke(&mut plain, Modifiers::SHIFT, drag);
        assert!(alpha(&plain, 50, 40) < 0.01);
        assert_eq!(plain.session.active().unwrap().history.past_len(), steps + 1);
        assert!(plain.framework.dialogs.open_dialogs().is_empty());

        let (mut alt, _) = app(false);
        resize(&mut alt);
        assert!(alt.last_stroke_end.is_none());
        let before = alt.session.active().unwrap().doc.clone();
        let steps = alt.session.active().unwrap().history.past_len();
        stroke(&mut alt, Modifiers::SHIFT | Modifiers::ALT, drag);
        assert_eq!(alt.session.active().unwrap().doc, before);
        assert_eq!(alt.session.active().unwrap().history.past_len(), steps);
        assert_eq!(alt.framework.dialogs.open_dialogs().len(), 1);
    }
}

#[test]
fn same_size_rotation_and_resolution_changes_keep_the_option_available() {
    for (command, params) in [("image.imageRotation.180", json!({})), ("image.imageSize", json!({"resolution": 144, "resample": "none"}))] {
        let mut h = harness(app(true).0);
        h.state_mut().run(command, params).unwrap();
        h.run_steps(4);
        assert_eq!(checkbox(&h), (true, true), "{command}");
        assert!(h.state().ui.tool_options.erase_to_history);
    }
}

#[test]
fn selection_mask_shift_lines_and_missing_source_keep_the_existing_refusal() {
    for case in ["selection", "mask", "shift", "no-source"] {
        let (mut app, snapshot) = app(true);
        resize(&mut app);
        let modifiers = match case {
            "selection" => {
                app.run("select.rect", json!({"x": 30, "y": 20, "width": 60, "height": 40})).unwrap();
                Modifiers::NONE
            }
            "mask" => {
                app.run("layer.layerMask.revealAll", json!({})).unwrap();
                app.ui.mask_target = true;
                Modifiers::NONE
            }
            "shift" => {
                app.last_stroke_end = Some((app.session.active().unwrap().doc.id, [70.0, 40.0, 1.0]));
                Modifiers::SHIFT
            }
            _ => {
                app.run("history.deleteSnapshot", json!({"snapshot": snapshot})).unwrap();
                Modifiers::NONE
            }
        };
        let before = app.session.active().unwrap().doc.clone();
        let steps = app.session.active().unwrap().history.past_len();
        stroke(&mut app, modifiers, false);
        assert_eq!(app.session.active().unwrap().doc, before, "{case}: still refused");
        assert_eq!(app.session.active().unwrap().history.past_len(), steps, "{case}");
        assert!(app.framework.dialogs.open_dialogs().is_empty(), "{case}: no new canvas-size alert");
        assert!(app.ui.status_error, "{case}: the existing engine refusal remains");
        assert!(app.ui.tool_options.erase_to_history);
    }
}
