//! Ctrl+Shift+/ opens the Lock Layers dialog outside a type edit, while Ctrl+/ still locks at once (#28590), also on a
//! layout that types / with Shift, where Ctrl+/ holds Shift too. During a type edit the key is Strikethrough:
//! `input_tests::type_tool_format_keys_toggle_character_styles`.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::key;

const SHIFTED: Modifiers = Modifiers { shift: true, ..Modifiers::COMMAND };

fn locks(app: &PhotocraftApp) -> photocraft_doc::Locks {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().locks
}

#[test]
fn shifted_slash_opens_the_dialog_only_where_the_menu_item_is_live() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    // No document: the runtime declines the key itself, and the status names the menu item.
    key(&mut app, Key::Slash, SHIFTED);
    assert!(!app.dialog_open());
    assert!(app.ui.status_error && app.ui.status.contains("Lock Layers"), "{}", app.ui.status);

    // A lone Background still refuses the direct toggle, even though the dialog is available.
    app.run("file.new", json!({"width": 20, "height": 10})).unwrap();
    (app.ui.status, app.ui.status_error) = (String::new(), false);
    let background = locks(&app);
    let steps = app.session.active().unwrap().history.past_len();
    key(&mut app, Key::Slash, Modifiers::COMMAND);
    assert!(!app.dialog_open());
    assert!(app.ui.status_error && app.ui.status.contains("Lock Layers"), "{}", app.ui.status);
    assert_eq!(locks(&app), background);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
    assert!(crate::menus::is_enabled(&app, "layer.lockLayers"));
    key(&mut app, Key::Slash, SHIFTED);
    crate::dialogs::testing::show(&mut app);
    let dialog = crate::new_layer_ui::testing::top(&app);
    let fields = crate::new_layer_ui::testing::fields(&app, dialog);
    for name in ["transparency", "position", "artboard"] {
        assert_eq!(fields.bool(name), Some(true), "{name}");
    }
    app.framework.dialogs.close_by_id(dialog);
    key(&mut app, Key::Escape, Modifiers::NONE);
    assert_eq!(locks(&app), background);

    // On a US keyboard the press arrives as `?`.
    app.run("layer.new.layer", json!({})).unwrap();
    let before = locks(&app);
    key(&mut app, Key::Questionmark, SHIFTED);
    let dialog = app.framework.dialogs.open_dialogs().pop().expect("a dialog opened");
    assert!(crate::layers_panel_ui::owns(dialog.key.as_deref().unwrap_or_default()), "the Lock Layers dialog");
    assert_eq!(locks(&app), before, "nothing is locked until OK");
}

#[test]
fn background_menu_opens_the_dialog_without_toggling_the_lock() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 20, "height": 10})).unwrap();
    let before = locks(&app);
    let background = app.session.active().unwrap().active_layer.unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "layer.lockLayers", json!({})).unwrap();
    assert_eq!(locks(&app), before);
    let dialog = app.framework.dialogs.open_dialogs().pop().unwrap();
    assert!(crate::layers_panel_ui::owns(dialog.key.as_deref().unwrap_or_default()));
    app.framework.dialogs.close_by_id(dialog.id);
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.select", json!({"layer": background.0, "mode": "add"})).unwrap();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
    assert!(crate::menus::is_enabled(&app, "layer.lockLayers"));
    let st = app.session.active().unwrap();
    let steps = st.history.past_len();
    let layers = st.doc.layers.clone();
    crate::menus::invoke(&mut app, &ctx, "layer.lockLayers", json!({})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(st.history.past_len(), steps);
    assert!(st.doc.layers == layers);
    let dialog = app.framework.dialogs.open_dialogs().pop().unwrap();
    assert!(crate::layers_panel_ui::owns(dialog.key.as_deref().unwrap_or_default()));
    app.framework.dialogs.close_by_id(dialog.id);
    key(&mut app, Key::Escape, Modifiers::NONE);
    key(&mut app, Key::Slash, Modifiers::COMMAND);
    assert!(!app.dialog_open());
    let st = app.session.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 1);
    assert!(st.doc.layers.iter().all(|l| l.locks.all));
}

/// A key given to another command in Edit › Keyboard Shortcuts after frames ran takes the key from the dialog's row at
/// once, and freeing it gives the key back, without a restart.
#[test]
fn the_dialog_follows_the_key_being_given_to_another_command_and_freed() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 20, "height": 10})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    // The dialogs the key opened, after closing what was open before.
    let opened = |app: &mut PhotocraftApp| {
        key(app, Key::Questionmark, SHIFTED);
        let keys: Vec<String> = app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.key.clone()).collect();
        for id in app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).collect::<Vec<_>>() {
            app.framework.dialogs.close_by_id(id);
        }
        key(app, Key::Escape, Modifiers::NONE);
        keys
    };
    // Frames ran with the default key, so the catalog rows are held.
    let at_default = opened(&mut app);
    assert!(at_default.iter().any(|key| crate::layers_panel_ui::owns(key)), "the default key opens the Lock Layers dialog: {at_default:?}");

    app.run("edit.keyboardShortcuts", json!({"set": {"image.duplicate": "Cmd+Shift+/"}})).unwrap();
    let documents = app.session.documents().len();
    let taken = opened(&mut app);
    assert!(!taken.iter().any(|key| crate::layers_panel_ui::owns(key)), "the key leaves the Lock Layers dialog closed: {taken:?}");
    assert!(
        !taken.is_empty() || app.session.documents().len() > documents,
        "the key runs the user's command: {taken:?} {} {}",
        app.ui.status,
        app.ui.status_error
    );

    app.run("edit.keyboardShortcuts", json!({"set": {"image.duplicate": null}})).unwrap();
    let freed = opened(&mut app);
    assert!(freed.iter().any(|key| crate::layers_panel_ui::owns(key)), "the key opens the Lock Layers dialog again: {freed:?}");
}

/// A press and release of `typed` at the physical key `physical`, with Ctrl+Shift held, through full app frames.
fn shifted_press(h: &mut egui_kittest::Harness<'_, Box<PhotocraftApp>>, typed: Key, physical: Key) {
    h.event(egui::Event::ModifiersChanged(SHIFTED));
    for pressed in [true, false] {
        h.event(egui::Event::Key { key: typed, physical_key: Some(physical), pressed, repeat: false, modifiers: SHIFTED });
    }
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

/// On a layout that types / with Shift (German: Shift+7) the main keyboard's Ctrl+/ arrives with Shift held, at the
/// physical key of 7. It toggles Lock All as Ctrl+/ does, and opens no dialog; the key where / is on a US keyboard still
/// opens the dialog.
#[test]
fn slash_typed_with_shift_on_another_key_keeps_ctrl_slash_behaviour() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    crate::canvas::testing::not_a_mac(app.ctx());
    app.run("file.new", json!({"width": 20, "height": 10})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let mut h = crate::shortcut_dispatch::tests::app_harness(app);
    assert!(!locks(h.state()).all);

    shifted_press(&mut h, Key::Slash, Key::Num7);
    assert!(!h.state().dialog_open(), "Ctrl+/ on the main keyboard opens no dialog");
    assert!(locks(h.state()).all, "Ctrl+/ toggles Lock All");
    shifted_press(&mut h, Key::Slash, Key::Num7);
    assert!(!locks(h.state()).all, "and toggles it back");

    shifted_press(&mut h, Key::Questionmark, Key::Slash);
    assert!(h.state().dialog_open(), "Ctrl+Shift+/ at the key of / opens the dialog");
    assert!(!locks(h.state()).all, "nothing is locked until OK");
}
