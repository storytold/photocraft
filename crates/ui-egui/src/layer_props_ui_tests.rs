//! The Layers panel's blend mode, Opacity, Fill and lock controls change every selected layer,
//! as in Photoshop, not only the active one.

use egui::Modifiers;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;

fn app() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app
    });
    h.run_steps(6);
    h
}

/// The actual Layers panel's Lock all control finishes a new Type layer before applying the lock.
#[test]
fn panel_lock_all_commits_a_new_type_name_before_locking() {
    let mut h = app();
    let state = h.state_mut();
    state.ui.tool = crate::state::Tool::Type;
    crate::canvas::testing::tool_event(state, crate::canvas::ToolEvent::Down { x: 50.0, y: 30.0, pressure: 1.0 }, Modifiers::NONE);
    crate::canvas::testing::tool_event(state, crate::canvas::ToolEvent::Up { x: 50.0, y: 30.0 }, Modifiers::NONE);
    let edit = state.ui.text_edit.clone().expect("a new Type session started");
    assert!(edit.created);
    state.run("type.edit", json!({"layer": edit.layer, "text": "Hi", "coalesce": edit.session})).unwrap();
    let id = edit.layer;
    h.run_steps(3);

    h.get_by_label("Lock all").click();
    h.run_steps(3);

    let state = h.state();
    let layer = state.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap();
    assert!(state.ui.text_edit.is_none(), "the panel action ends the Type session");
    assert_eq!(layer.name, "Hi", "the layer takes its text-derived name before locking");
    assert!(layer.locks.all, "the panel's requested Lock All still applies");
}

/// A new Type session with the text "Hi" in `h`'s document; the layer's id.
fn typing_hi(h: &mut Harness<'static, Box<PhotocraftApp>>) -> u64 {
    let state = h.state_mut();
    state.ui.tool = crate::state::Tool::Type;
    crate::canvas::testing::tool_event(state, crate::canvas::ToolEvent::Down { x: 50.0, y: 30.0, pressure: 1.0 }, Modifiers::NONE);
    crate::canvas::testing::tool_event(state, crate::canvas::ToolEvent::Up { x: 50.0, y: 30.0 }, Modifiers::NONE);
    let edit = state.ui.text_edit.clone().expect("a new Type session started");
    state.run("type.edit", json!({"layer": edit.layer, "text": "Hi", "coalesce": edit.session})).unwrap();
    h.run_steps(3);
    edit.layer
}

/// `ui.click` sent to the control channel, which waits for the frames that take the injected input.
fn control_click(h: &mut Harness<'static, Box<PhotocraftApp>>, params: serde_json::Value) {
    let ctx = h.ctx.clone();
    let (req, _rx) = crate::control::ControlRequest::new("ui.click", params.clone());
    match crate::control::handle(h.state_mut(), &ctx, &req) {
        crate::control::Reply::AfterInput => {}
        crate::control::Reply::Done(v) => panic!("ui.click {params} was refused: {v}"),
        _ => panic!("ui.click {params}: expected to wait for input"),
    }
    h.run_steps(4);
}

/// #26494: a click on the panel's Lock all that the control channel injects, by the control's name or at its place,
/// finishes the new Type layer before locking it, as the person's own click does.
#[test]
fn a_control_channel_lock_all_click_commits_a_new_type_name_first() {
    for by_label in [true, false] {
        let mut h = app();
        craft::ui::runtime::windows::WindowHost::of(&h.ctx).keep_access_trees();
        let id = typing_hi(&mut h);
        let params = if by_label {
            json!({"label": "Lock all"})
        } else {
            let at = h.get_by_label("Lock all").rect().center();
            json!({"x": at.x, "y": at.y})
        };
        control_click(&mut h, params);

        let state = h.state();
        let layer = state.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap();
        assert!(state.ui.text_edit.is_none(), "by label {by_label}: the click ends the Type session");
        assert_eq!(layer.name, "Hi", "by label {by_label}: the layer takes its text-derived name before locking");
        assert!(layer.locks.all, "by label {by_label}: the click's Lock All still applies");
    }
}

/// An injected Lock all click the automation gate refuses leaves the Type session open and the layer unlocked.
#[test]
fn a_lock_all_click_the_automation_gate_refuses_keeps_the_type_session() {
    fn deny_props(id: &str, _: &serde_json::Value) -> Result<(), photocraft_engine::EngineError> {
        if id == "layer.setProps" { Err(photocraft_engine::EngineError::Other("refused".into())) } else { Ok(()) }
    }
    let mut h = app();
    h.state_mut().services.automation_authorize = Some(deny_props);
    craft::ui::runtime::windows::WindowHost::of(&h.ctx).keep_access_trees();
    let id = typing_hi(&mut h);
    control_click(&mut h, json!({"label": "Lock all"}));

    let state = h.state();
    let layer = state.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap();
    assert!(state.ui.text_edit.is_some(), "the refused lock ends no Type session");
    assert!(!layer.locks.all, "the refused lock does not apply");
}

/// A command-only automation policy that refuses the lock also leaves the Type session open and the layer unlocked.
#[test]
fn a_lock_all_click_the_command_policy_refuses_keeps_the_type_session() {
    let mut h = app();
    h.state_mut().services.automation_command =
        Some(Box::new(
            |id: &str, _: &serde_json::Value| {
                if id == "layer.setProps" { Err(photocraft_engine::EngineError::Other("refused".into())) } else { Ok(()) }
            },
        ));
    craft::ui::runtime::windows::WindowHost::of(&h.ctx).keep_access_trees();
    let id = typing_hi(&mut h);
    control_click(&mut h, json!({"label": "Lock all"}));

    let state = h.state();
    let layer = state.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap();
    assert!(state.ui.text_edit.is_some(), "the refused lock ends no Type session");
    assert!(!layer.locks.all, "the refused lock does not apply");
}

/// The Layers panel's lock buttons change every selected layer (as do blend mode, Opacity and
/// Fill), not only the active one.
#[test]
fn the_layers_panel_locks_every_selected_layer() {
    let mut h = app();
    let ids: Vec<u64> = h.state().session.active().unwrap().doc.layers.iter().map(|l| l.id.0).collect();
    let extra = h.state_mut().run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    h.state_mut().run("layer.select", json!({"layer": ids[1], "mode": "add"})).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), 2);
    h.query_by_label_contains("Lock all").expect("the Lock all button").click();
    h.run_steps(3);
    let st = h.state().session.active().unwrap();
    let locked = |id: u64| st.doc.layer(photocraft_doc::LayerId(id)).unwrap().locks.all;
    assert!(locked(extra) && locked(ids[1]), "both selected layers lock");
    assert!(!locked(ids[0]), "the unselected Background doesn't");
}

/// The panel's Lock all locks every selected layer.
#[test]
fn lock_all_locks_every_selected_layer() {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::studio());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.save_theme(&crate::theme::AppTheme::studio()).unwrap();
        app.ui.theme = crate::theme::AppTheme::studio();
        app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
        app
    });
    let a = h.state_mut().run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let b = h.state_mut().run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    h.state_mut().run("layer.select", json!({"layer": a, "mode": "add"})).unwrap();
    h.run_steps(4);
    h.get_by_label("Lock all").click();
    h.run_steps(3);
    let st = h.state().session.active().unwrap();
    let locked = |id: u64| st.doc.layer(photocraft_doc::LayerId(id)).unwrap().locks.all;
    assert!(locked(a) && locked(b), "both selected layers lock");
}

/// The Background, selected with other layers, is left out of their change (Opacity here)
/// until Photoshop's behaviour is confirmed (#5856): it stays the Background.
#[test]
fn a_selected_background_is_left_out_of_a_several_layer_change() {
    let mut h = app();
    let st = h.state().session.active().unwrap();
    let (bg, top) = (st.doc.layers[0].id.0, st.active_layer.unwrap().0);
    h.state_mut().run("layer.select", json!({"layer": bg})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": top, "mode": "add"})).unwrap();
    h.run_steps(3);
    h.get_by_label("Lock all").click();
    h.run_steps(3);
    let st = h.state().session.active().unwrap();
    let l = |id: u64| st.doc.layer(photocraft_doc::LayerId(id)).unwrap().clone();
    assert!(l(top).locks.all, "the layer locks");
    assert!(st.doc.is_background(photocraft_doc::LayerId(bg)) && !l(bg).locks.all, "the Background is left as it was");
}
