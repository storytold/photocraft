//! #18196: Ctrl+Alt++ / Ctrl+Alt+- step zoom like Zoom In / Zoom Out but invert Resize Windows to
//! Fit for that one zoom. The preference itself does not change.

use craft::keymap::CommandRef;
use craft::ui::canvas::ViewCommands;
use egui::{Event, InputState, Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_windows::invert_resize_for_ctrl_alt_zoom;
use crate::input::shortcut_dispatch::{command_rows, overrides};

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

fn input_with(events: Vec<Event>) -> InputState {
    let mut input = InputState::default();
    input.events = events;
    input
}

#[test]
fn only_ctrl_alt_with_the_zoom_keys_asks_to_invert() {
    let cmd_alt = Modifiers { command: true, alt: true, ..Modifiers::NONE };
    for key_code in [Key::Equals, Key::Plus, Key::Minus] {
        assert!(invert_resize_for_ctrl_alt_zoom(&input_with(vec![key(key_code, cmd_alt)])), "{key_code:?}");
    }
    // Plain Zoom In / Zoom Out, Alt alone, and a non-zoom Ctrl+Alt key leave the preference alone.
    assert!(!invert_resize_for_ctrl_alt_zoom(&input_with(vec![key(Key::Equals, Modifiers::COMMAND)])));
    assert!(!invert_resize_for_ctrl_alt_zoom(&input_with(vec![key(Key::Minus, Modifiers::COMMAND)])));
    assert!(!invert_resize_for_ctrl_alt_zoom(&input_with(vec![key(Key::Equals, Modifiers::ALT)])));
    assert!(!invert_resize_for_ctrl_alt_zoom(&input_with(vec![key(Key::A, cmd_alt)])));
    // A wheel zoom with Ctrl+Alt held is not these keys.
    assert!(!invert_resize_for_ctrl_alt_zoom(&input_with(vec![Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, 1.0),
        phase: egui::TouchPhase::Move,
        modifiers: cmd_alt,
    }])));
}

#[test]
fn ctrl_alt_zoom_bindings_reach_zoom_in_and_zoom_out() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let rows = command_rows(&app);
    let bound = overrides(&app, &rows);
    let zoom_in = bound.get(&CommandRef::from(ViewCommands::ZoomIn).key()).expect("Zoom In overrides");
    let zoom_out = bound.get(&CommandRef::from(ViewCommands::ZoomOut).key()).expect("Zoom Out overrides");
    for key in ["Cmd+Alt+=", "Cmd+Alt++"] {
        assert!(zoom_in.iter().any(|bound| bound == key), "Zoom In missing {key}: {zoom_in:?}");
    }
    assert!(zoom_out.iter().any(|bound| bound == "Cmd+Alt+-"), "Zoom Out missing Cmd+Alt+-: {zoom_out:?}");
}

/// Presses `modifiers` + `=` in an app with a floating 400x300 document and Resize Windows to Fit set to
/// `preference`; returns the stored preference and the zoom afterwards. The harness has no OS window, so the
/// window's wrap itself cannot be observed here; the key route and the preference can.
fn press_zoom_in(preference: bool, modifiers: Modifiers) -> (bool, f32) {
    let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.session.prefs.edit(|p| p.general.zoom_resizes_windows = preference);
        app.run("file.new", json!({"width": 400, "height": 300, "name": "floating"})).unwrap();
        app.sync_views();
        app
    });
    harness.run_steps(6);
    let ctx = harness.ctx.clone();
    let document = serde_json::to_value(harness.state().session.documents()[0].doc.id).unwrap();
    crate::menus::invoke(harness.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": document})).unwrap();
    harness.run_steps(6);
    harness.key_press_modifiers(modifiers, Key::Equals);
    harness.run_steps(10);
    (harness.state().session.prefs().general.zoom_resizes_windows, harness.state().ui.views[0].zoom)
}

#[test]
fn ctrl_alt_zoom_in_on_a_floating_window_zooms_and_leaves_the_preference() {
    let ctrl_alt = Modifiers { command: true, alt: true, ..Modifiers::NONE };
    for preference in [true, false] {
        let (stored, zoom) = press_zoom_in(preference, ctrl_alt);
        assert!(zoom > 1.0, "Ctrl+Alt+= zooms in with the preference {preference}");
        assert_eq!(stored, preference, "Ctrl+Alt+= must not write the stored preference");
    }
}

/// Resize Windows to Fit, stored off, as the floating window applied it to the zoom of the last of the `=` presses,
/// one per entry of `presses`, a pass apart.
fn wraps_after(presses: &[Modifiers], animated: bool) -> (Option<bool>, f32) {
    let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.session.prefs.edit(|p| {
            p.general.zoom_resizes_windows = false;
            p.general.animated_zoom = animated;
        });
        app.run("file.new", json!({"width": 400, "height": 300, "name": "floating"})).unwrap();
        app.sync_views();
        app
    });
    harness.run_steps(6);
    let ctx = harness.ctx.clone();
    let document = serde_json::to_value(harness.state().session.documents()[0].doc.id).unwrap();
    crate::menus::invoke(harness.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": document})).unwrap();
    harness.run_steps(6);
    let window = harness.state().ui.document_windows.floating[0].0.id;
    for &modifiers in presses {
        let release = Event::Key { key: Key::Equals, physical_key: None, pressed: false, repeat: false, modifiers };
        harness.input_mut().events.extend([key(Key::Equals, modifiers), release]);
        harness.run_steps(1);
    }
    harness.run_steps(11);
    (crate::canvas::document_windows::wrap_decision(&ctx, window), harness.state().ui.views[0].zoom)
}

/// The inversion is in place in the pass whose zoom lands, which with Animated Zoom off is the pass
/// of the key itself, and does not outlast that zoom (#21641).
#[test]
fn a_ctrl_alt_zoom_key_inverts_the_wrap_of_the_zoom_it_makes_and_a_plain_one_does_not() {
    let ctrl_alt = Modifiers { command: true, alt: true, ..Modifiers::NONE };
    for animated in [false, true] {
        let (wraps, zoom) = wraps_after(&[ctrl_alt], animated);
        assert!(zoom > 1.0, "Ctrl+Alt+= zooms in");
        assert_eq!(wraps, Some(true), "Ctrl+Alt+=, Animated Zoom {animated}");
        let (wraps, zoom) = wraps_after(&[Modifiers::COMMAND], animated);
        assert!(zoom > 1.0, "Ctrl+= zooms in");
        assert_eq!(wraps, Some(false), "Ctrl+=, Animated Zoom {animated}");
        // The inversion is for one zoom: the plain key that follows does not inherit it.
        let (wraps, _) = wraps_after(&[ctrl_alt, Modifiers::COMMAND], animated);
        assert_eq!(wraps, Some(false), "Ctrl+Alt+= then Ctrl+=, Animated Zoom {animated}");
    }
}

/// A user who clears Zoom In or Zoom Out has no zoom key left: the Ctrl+Alt variant goes with it.
#[test]
fn clearing_zoom_in_or_out_removes_its_ctrl_alt_variant() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.prefs.edit(|p| {
        p.shortcuts.insert("view.zoomIn".into(), String::new());
        p.shortcuts.insert("view.zoomOut".into(), String::new());
    });
    let rows = command_rows(&app);
    let bound = overrides(&app, &rows);
    for (command, variants) in [(ViewCommands::ZoomIn, ["Cmd+Alt+=", "Cmd+Alt++"].as_slice()), (ViewCommands::ZoomOut, ["Cmd+Alt+-"].as_slice())] {
        let keys = bound.get(&CommandRef::from(command).key()).expect("overrides");
        for variant in variants {
            assert!(!keys.iter().any(|bound| bound == variant), "{variant} survived a cleared command: {keys:?}");
        }
    }
}

/// #21635: a Ctrl+Alt zoom chord the user gave another command in Keyboard Shortcuts is that command's alone, and a
/// zoom command moved to another key loses the variant of the key it no longer has.
#[test]
fn a_ctrl_alt_zoom_variant_gives_way_to_another_command_and_follows_its_key() {
    let bound_after = |edit: &dyn Fn(&mut photocraft_engine::prefs::Preferences)| {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.session.prefs.edit(|p| edit(p));
        let rows = command_rows(&app);
        let bound = overrides(&app, &rows);
        let keys = |command| bound.get(&CommandRef::from(command).key()).map(<[String]>::to_vec).expect("overrides");
        (keys(ViewCommands::ZoomIn), keys(ViewCommands::ZoomOut))
    };
    let has = |keys: &[String], key: &str| keys.iter().any(|bound| bound == key);

    // Another command holds Ctrl+Alt+= (main key) and Ctrl+Alt+- (alternate): Zoom In keeps Ctrl+Alt++ only.
    let (zoom_in, zoom_out) = bound_after(&|p| {
        p.shortcuts.insert("image.adjustments.invert".into(), "Cmd+Alt+=".into());
        p.alternate_shortcuts.insert("image.duplicate".into(), vec!["Cmd+Alt+-".into()]);
    });
    assert!(!has(&zoom_in, "Cmd+Alt+=") && has(&zoom_in, "Cmd+Alt++"), "{zoom_in:?}");
    assert!(!has(&zoom_out, "Cmd+Alt+-"), "{zoom_out:?}");

    // Zoom In and Zoom Out moved to other keys: no Ctrl+Alt variant of the keys they left.
    let (zoom_in, zoom_out) = bound_after(&|p| {
        p.shortcuts.insert("view.zoomIn".into(), "Cmd+Shift+I".into());
        p.alternate_shortcuts.insert("view.zoomIn".into(), Vec::new());
        p.shortcuts.insert("view.zoomOut".into(), "Cmd+Shift+O".into());
    });
    for key in ["Cmd+Alt+=", "Cmd+Alt++"] {
        assert!(!has(&zoom_in, key), "{key} outlived the key it varies: {zoom_in:?}");
    }
    assert!(!has(&zoom_out, "Cmd+Alt+-"), "{zoom_out:?}");
}

/// The zoom eases in over several passes and the window fits the zoom it lands on, so the inverted
/// preference must outlive the pass of the press until that landing, and no longer.
#[test]
fn the_inverted_preference_lasts_until_the_zoom_lands() {
    use crate::canvas::document_windows::InvertedZoom;
    let pressed = InvertedZoom { from: 1.0, frame: 10 };
    // The press's own pass and the next may not have run the key yet: the old zoom keeps it.
    assert!(!pressed.ends(10, 1.0));
    assert!(!pressed.ends(11, 1.0));
    // The pass that lands the new zoom ends it.
    assert!(pressed.ends(30, 2.0));
    // A key at the zoom limit changes nothing: a later pass still at the old zoom ends it, so the next
    // plain zoom follows the preference again.
    assert!(pressed.ends(12, 1.0));
}

/// `modifiers` + `=` pressed with Resize Windows to Fit off, in a native floating window when `in_floating`, else in
/// the main window, on the simulated window system of the Fit Screen tests. Returns the zoom and the floating window's
/// size before and after.
fn zoom_in_native(modifiers: Modifiers, in_floating: bool) -> ((f32, egui::Vec2), (f32, egui::Vec2)) {
    use super::zoom_fit_fill_floating_window_tests::{floating, pass, pass_with, send_to_floating, window_rect};
    let (mut app, ctx, windows) = floating(false);
    let before = (app.ui.views[0].zoom, window_rect(&app, &windows).size());
    let press = vec![Event::ModifiersChanged(modifiers), key(Key::Equals, modifiers)];
    if in_floating {
        send_to_floating(press);
        pass(&mut app, &ctx, &windows);
    } else {
        pass_with(&mut app, &ctx, &windows, press);
    }
    for _ in 0..10 {
        pass(&mut app, &ctx, &windows);
    }
    (before, (app.ui.views[0].zoom, window_rect(&app, &windows).size()))
}

/// The Ctrl+Alt zoom key is read from the input of the window it was pressed in (#21636). Pressed in a native floating
/// window, it fits that window to the new zoom although the preference is off, where a plain zoom key leaves the window
/// as it is; pressed in the main window, it leaves the floating window as it is.
#[test]
fn a_ctrl_alt_zoom_key_in_a_native_floating_window_fits_it_and_one_in_the_main_window_does_not() {
    let ctrl_alt = Modifiers { command: true, alt: true, ..Modifiers::NONE };
    let ((zoom, size), (zoomed, kept)) = zoom_in_native(Modifiers::COMMAND, true);
    assert!(zoomed > zoom, "Ctrl+= in the floating window zooms in: {zoom} -> {zoomed}");
    assert_eq!(kept, size, "a plain zoom key follows the preference, which is off");
    let ((zoom, size), (zoomed, fitted)) = zoom_in_native(ctrl_alt, true);
    assert!(zoomed > zoom, "Ctrl+Alt+= in the floating window zooms in: {zoom} -> {zoomed}");
    assert_ne!(fitted, size, "the floating window fits the zoom its own Ctrl+Alt+= made, with the preference off");
    let ((zoom, size), (zoomed, kept)) = zoom_in_native(ctrl_alt, false);
    assert!(zoomed > zoom, "Ctrl+Alt+= in the main window zooms the active document in: {zoom} -> {zoomed}");
    assert_eq!(kept, size, "a key pressed in the main window flips nothing in the floating window");
}
