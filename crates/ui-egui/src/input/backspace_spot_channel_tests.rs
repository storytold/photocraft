//! #28474: Backspace and Delete with a channel targeted over the Background and a selection open Fill, not Clear.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::delete_key_background_fill_tests::remember_another_fill;
use crate::input::shortcut_dispatch::delete_key_command;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};

/// A flat document, converted by `modes` in turn, with a selection and the spot channel "Ink" targeted.
fn spot_targeted(modes: &[&str]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    for mode in modes {
        app.run(mode, json!({})).unwrap();
    }
    app.run("channel.newSpot", json!({"name": "Ink", "fromSelection": false})).unwrap();
    app.run("channel.target", json!({"channel": "Ink"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app
}

/// The Contents of the open Fill dialog, `None` while it is closed.
fn fill_contents(app: &PhotocraftApp) -> Option<String> {
    let dialog = app.framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(crate::fill_ui::COMMAND))?;
    app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog.id)?.fields().text("contents").map(str::to_string)
}

#[test]
fn the_keys_on_a_spot_channel_open_fill_and_cancel_changes_nothing() {
    let mut h = app_harness(spot_targeted(&[]));
    let state = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        (st.history.entries(), st.doc.channels[0].surface.sample_channel(15, 15, 0))
    };
    let before = state(h.state());
    for key in [Key::Backspace, Key::Delete] {
        tap(&mut h, key, Modifiers::NONE);
        // Content-Aware, which the key picks on the Background's pixels, can't fill a spot channel.
        assert_eq!(fill_contents(h.state()).as_deref(), Some("foreground"), "{key:?}");
        tap(&mut h, Key::Escape, Modifiers::NONE);
        assert_eq!(fill_contents(h.state()), None, "{key:?}");
        assert_eq!(state(h.state()), before, "{key:?}");
    }
}

/// With a channel targeted the key's Fill starts on the last used Contents, as Edit › Fill does.
#[test]
fn the_keys_fill_on_a_colour_channel_keeps_the_remembered_contents() {
    let mut app = spot_targeted(&[]);
    app.run("channel.target", json!({"channel": "Red"})).unwrap();
    remember_another_fill(&app);
    let mut h = app_harness(app);
    tap(&mut h, Key::Backspace, Modifiers::NONE);
    assert_eq!(fill_contents(h.state()).as_deref(), Some("pattern"));
}

/// The targets and documents that open Fill over the Background, and those that clear without a dialog.
#[test]
fn the_background_decides_between_fill_and_clear_for_a_channel() {
    let command = |app: &PhotocraftApp| delete_key_command(app, "edit.clear".into());

    let mut app = spot_targeted(&[]);
    app.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    for channel in ["Alpha 1", "Red"] {
        app.run("channel.target", json!({"channel": channel})).unwrap();
        assert_eq!(command(&app), crate::fill_ui::COMMAND, "{channel}");
    }
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("channel.target", json!({"channel": "Ink"})).unwrap();
    assert_eq!(command(&app), "edit.clear");
    // The Background active with a second layer selected.
    let background = app.session.active().unwrap().doc.layers[0].id;
    app.run("layer.select", json!({"layer": background.0, "mode": "add"})).unwrap();
    for channel in ["Ink", "Red"] {
        app.run("channel.target", json!({"channel": channel})).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!((st.active_layer, st.selected_layers().len()), (Some(background), 2));
        assert_eq!(command(&app), "edit.clear", "{channel}");
    }

    for modes in [&["image.mode.indexedColor"][..], &["image.mode.grayscale", "image.mode.duotone"]] {
        let app = spot_targeted(modes);
        let st = app.session.active().unwrap();
        assert!(st.active_layer.is_some_and(|id| st.doc.is_background(id)), "{modes:?}");
        assert_eq!(command(&app), "edit.clear", "{modes:?}");
    }
    let mut inks = spot_targeted(&["image.mode.multichannel"]);
    for ink in ["Ink", "Cyan"] {
        inks.run("channel.target", json!({"channel": ink})).unwrap();
        assert_eq!(command(&inks), "edit.clear", "{ink}");
    }
}
