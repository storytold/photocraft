//! #26569: explicit defaults survive Cancel and stay separate from scripted commands.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::SHADOWS_HIGHLIGHTS;
use crate::new_doc_remember_tests::{AppHarness, app, harness};
use crate::shortcut_dispatch::tests::{app_harness, tap};

fn open(h: &mut AppHarness) -> DialogId {
    let id = super::open(h.state_mut(), SHADOWS_HIGHLIGHTS).unwrap();
    h.run_steps(4);
    id
}

fn set(h: &mut AppHarness, id: DialogId, values: &Value) {
    let ctx = h.ctx.clone();
    for (key, value) in values.as_object().unwrap() {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value.clone()).unwrap();
    }
    h.run_steps(2);
}

fn check(h: &AppHarness, id: DialogId, expected: &Value) {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    for (key, value) in expected.as_object().unwrap() {
        assert_eq!(dialog.fields().number(key), value.as_f64(), "{key}");
    }
}

fn alt_reset(h: &mut AppHarness) {
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Reset").click_modifiers(Modifiers::ALT);
    h.run_steps(3);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
}

#[test]
fn save_and_shift_clear_change_both_reset_and_the_next_opening() {
    let factory = json!({
        "shadowAmount":35, "shadowTone":50, "shadowRadius":30, "highlightAmount":0, "highlightTone":50,
        "highlightRadius":30, "color":20, "midtone":0, "blackClip":0.01, "whiteClip":0.01
    });
    let saved = json!({
        "shadowAmount":55, "shadowTone":45, "shadowRadius":28, "highlightAmount":12, "highlightTone":65,
        "highlightRadius":42, "color":-12, "midtone":9, "blackClip":0.25, "whiteClip":0.75
    });
    let mut app = app();
    app.run("file.new", json!({"width":16,"height":16})).unwrap();
    let mut h = harness(app);
    let id = open(&mut h);
    check(&h, id, &factory);
    let more = crate::dialogs::shadows_highlights_dialog::SHOW_MORE;
    set(&mut h, id, &json!({(more): true}));
    set(&mut h, id, &saved);
    h.get_by_role_and_label(Role::Button, "Save as defaults").focus();
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(3);
    set(&mut h, id, &factory);
    alt_reset(&mut h);
    check(&h, id, &saved);

    h.key_press(Key::Escape);
    h.run_steps(3);
    // Playback and Record Again share this editor. Only the recorded field overrides the factory values.
    let recorded = json!({"highlightAmount":27});
    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), SHADOWS_HIGHLIGHTS, &recorded).unwrap();
    h.run_steps(4);
    let mut expected = factory.clone();
    expected["highlightAmount"] = recorded["highlightAmount"].clone();
    check(&h, id, &expected);
    // Alt+Reset of a recorded step also returns to the factory values, not the saved ones. The first Alt+Reset put the
    // compact form back, whose hidden rows take no input.
    set(&mut h, id, &json!({(more): true}));
    set(&mut h, id, &saved);
    alt_reset(&mut h);
    check(&h, id, &factory);

    h.key_press(Key::Escape);
    h.run_steps(3);
    let id = open(&mut h);
    check(&h, id, &saved);
    set(&mut h, id, &json!({(more): true}));
    h.event(Event::ModifiersChanged(Modifiers::SHIFT));
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Reset defaults").click_modifiers(Modifiers::SHIFT);
    h.run_steps(3);
    check(&h, id, &factory);
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    assert_eq!(dialog.fields().bool(more), Some(true), "clearing defaults keeps the expanded form");
    set(&mut h, id, &saved);
    alt_reset(&mut h);
    check(&h, id, &factory);
    h.key_press(Key::Escape);
    h.run_steps(3);
    let id = open(&mut h);
    check(&h, id, &factory);
}

fn undo(h: &mut AppHarness) {
    tap(h, Key::Z, Modifiers::COMMAND);
}

fn redo(h: &mut AppHarness) {
    tap(h, Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
}

#[test]
fn undo_and_redo_step_through_a_save_and_a_shift_clear() {
    let mut app = app();
    app.run("file.new", json!({"width":16,"height":16})).unwrap();
    // The whole app, which hands Undo and Redo to the dialog.
    let mut h = app_harness(app);
    let id = open(&mut h);
    let (opened, edited) = (json!({"shadowAmount":35}), json!({"shadowAmount":55}));
    set(&mut h, id, &edited);
    // Pressed from the keyboard, so no field keeps the focus and takes the dialog's Undo.
    h.get_by_role_and_label(Role::Button, "Save as defaults").focus();
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(3);
    // The save is a step of its own, which changes no row: it only keeps Reset available.
    undo(&mut h);
    check(&h, id, &edited);
    undo(&mut h);
    check(&h, id, &opened);
    redo(&mut h);
    check(&h, id, &edited);
    redo(&mut h);
    check(&h, id, &edited);
    // Undo past the marker and the original edit. The values are the opening ones again, and the library offers Reset
    // only while the values differ from the opening ones, so Alt+Reset is unavailable here and the dialog keeps them.
    // Restoring the saved defaults from this state needs a craft-libs change.
    undo(&mut h);
    undo(&mut h);
    check(&h, id, &opened);
    alt_reset(&mut h);
    check(&h, id, &opened);

    h.key_press(Key::Escape);
    h.run_steps(3);
    let id = open(&mut h);
    check(&h, id, &edited);
    h.event(Event::ModifiersChanged(Modifiers::SHIFT));
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Reset defaults").click_modifiers(Modifiers::SHIFT);
    h.run_steps(3);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    check(&h, id, &opened);
    undo(&mut h);
    check(&h, id, &edited);
    redo(&mut h);
    check(&h, id, &opened);
}

#[test]
fn ctrl_still_saves_but_a_parameterless_command_uses_the_factory_amount() {
    let mut h = harness(app());
    let document = json!({"width":16,"height":16,"background":"#303030"});
    h.state_mut().run("file.new", document.clone()).unwrap();
    let id = open(&mut h);
    set(&mut h, id, &json!({"shadowAmount":0}));
    h.event(Event::ModifiersChanged(Modifiers::CTRL));
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Save as defaults").click_modifiers(Modifiers::CTRL);
    h.run_steps(3);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    h.key_press(Key::Escape);
    h.run_steps(3);
    let id = open(&mut h);
    check(&h, id, &json!({"shadowAmount":0}));
    h.key_press(Key::Escape);
    h.run_steps(3);

    let mut apply = |params| {
        let app = h.state_mut();
        app.run("file.new", document.clone()).unwrap();
        app.run(SHADOWS_HIGHLIGHTS, params).unwrap();
        app.session.active().unwrap().doc.layers[0].surface().unwrap().pixel(8, 8)
    };
    let scripted = apply(json!({}));
    assert_eq!(scripted, apply(json!({"shadowAmount":35})));
    assert_ne!(scripted, apply(json!({"shadowAmount":0})));
}
