//! #29065: Shift, Alt and Shift+Alt on Load channel as selection add, subtract and intersect, and Alt on Save
//! selection as channel opens New Channel.

use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const LOAD: &str = "Load channel as selection";
const SAVE: &str = "Save selection as channel";

/// The issue's document at a tenth: 60 x 40 px, `Alpha 1` white inside 10,10-30,30 and targeted, the selection
/// 20,15-45,35.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("select.saveSelection", json!({})).unwrap();
    app.run("channel.target", json!({"channel": 0})).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 15, "width": 25, "height": 20})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(320.0, 480.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::show(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// Clicks the footer button `name` with the pointer while `modifiers` are held.
fn click(h: &mut H, name: &str, modifiers: Modifiers) {
    let pos = h.get_by_label(name).rect().center();
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
        h.run_steps(1);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
}

fn selected(h: &H, x: i32, y: i32) -> bool {
    h.state().session.active().unwrap().doc.selection.as_ref().is_some_and(|s| s.sample_channel(x, y, 0) > 0.5)
}

/// Whether a pixel only in the alpha, one in both and one only in the selection are selected.
fn parts(h: &H) -> [bool; 3] {
    [selected(h, 12, 12), selected(h, 25, 20), selected(h, 40, 32)]
}

fn channels(h: &H) -> usize {
    h.state().session.active().unwrap().doc.channels.len()
}

#[test]
fn load_button_combines_by_the_held_keys() {
    for (modifiers, want) in [
        (Modifiers::NONE, [true, true, false]),
        (Modifiers::SHIFT, [true, true, true]),
        (Modifiers::ALT, [false, false, true]),
        (Modifiers::SHIFT | Modifiers::ALT, [false, true, false]),
    ] {
        let mut h = harness();
        click(&mut h, LOAD, modifiers);
        assert_eq!(parts(&h), want, "{modifiers:?}");
    }
}

#[test]
fn load_button_with_a_layer_mask_targeted_combines_too() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("layer.new.layer", json!({"name": "Masked"})).unwrap();
    app.run("layer.layerMask.revealSelection", json!({})).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 15, "width": 25, "height": 20})).unwrap();
    super::target(app, super::Row::LayerMask, false);
    h.run_steps(2);
    click(&mut h, LOAD, Modifiers::ALT);
    assert_eq!(parts(&h), [false, false, true]);
}

#[test]
fn alt_on_save_asks_for_the_options_and_saves_the_selection() {
    let mut h = harness();
    click(&mut h, SAVE, Modifiers::ALT);
    assert!(h.state().dialog_open(), "New Channel is open");
    assert_eq!(channels(&h), 1, "nothing saved yet");
    let ctx = h.ctx.clone();
    let id = h.state().framework.dialogs.stack().top().unwrap();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    assert_eq!(channels(&h), 1, "Cancel makes no channel");

    click(&mut h, SAVE, Modifiers::ALT);
    let id = h.state().framework.dialogs.stack().top().unwrap();
    for (field, value) in [("name", "Kept"), ("indicates", "selected")] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, Value::from(value)).unwrap();
    }
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    let st = h.state().session.active().unwrap();
    let saved = st.doc.channels.last().unwrap();
    assert_eq!((st.doc.channels.len(), saved.name.as_str()), (2, "Kept"));
    assert!(saved.surface.sample_channel(40, 32, 0) < 0.5, "Selected Areas: black where selected");
    assert!(saved.surface.sample_channel(12, 12, 0) > 0.5, "white elsewhere");
    assert!(st.doc.selection.is_some(), "the selection stays");
    assert_eq!(st.channel_view.target, photocraft_engine::channel_cmds::ChannelTarget::Alpha(0), "the active channel stays");
}

#[test]
fn ok_after_another_document_became_active_saves_nothing_there() {
    let mut h = harness();
    click(&mut h, SAVE, Modifiers::ALT);
    let ctx = h.ctx.clone();
    let id = h.state().framework.dialogs.stack().top().unwrap();
    // As when a background open finishes while the dialog is up.
    let session = &mut h.state_mut().session;
    session.execute("file.new", json!({"width": 60, "height": 40})).unwrap();
    session.execute("select.all", json!({})).unwrap();
    let confirmed = crate::dialogs::confirm(h.state_mut(), &ctx, id);
    assert!(confirmed.is_err(), "OK is refused, not silently dropped");
    h.run_steps(2);
    assert_eq!(channels(&h), 0, "the other document gets no channel");
}

/// Confirming the dialog from automation is judged as `select.saveSelection`, the command its OK runs, with the
/// dialog's options, and not as `channel.new`.
#[test]
fn confirming_the_save_dialog_is_judged_as_save_selection() {
    for (denied, refused) in [("select.saveSelection", true), ("channel.new", false)] {
        let mut h = harness();
        click(&mut h, SAVE, Modifiers::ALT);
        let ctx = h.ctx.clone();
        let id = h.state().framework.dialogs.stack().top().unwrap();
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "name", Value::from("Kept")).unwrap();
        let app = h.state_mut();
        let judged = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, Value)>::new()));
        let seen = judged.clone();
        app.automation_input = true;
        app.services.automation_command = Some(Box::new(move |command, params| {
            seen.lock().unwrap().push((command.to_owned(), params.clone()));
            if command == denied { Err(photocraft_engine::EngineError::Other(format!("{command} denied"))) } else { Ok(()) }
        }));
        let result = crate::dialogs::confirm(app, &ctx, id);
        assert_eq!(result.is_err(), refused, "{denied} denied: {result:?}");
        let judged = judged.lock().unwrap();
        assert_eq!(judged.first().map(|(command, _)| command.as_str()), Some("select.saveSelection"));
        assert_eq!(judged.first().and_then(|(_, params)| params["name"].as_str()), Some("Kept"));
        if !refused {
            assert!(judged.iter().all(|(command, _)| command != "channel.new"), "{judged:?}");
        }
    }
}

#[test]
fn alt_on_save_without_a_selection_opens_nothing() {
    let mut h = harness();
    h.state_mut().run("select.deselect", json!({})).unwrap();
    h.run_steps(2);
    click(&mut h, SAVE, Modifiers::ALT);
    assert!(!h.state().dialog_open());
    assert_eq!(channels(&h), 1);
}
