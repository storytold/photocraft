use craft::keymap::CommandKind;
use craft::ui::runtime::commands::AppCatalog;

use super::*;
use crate::canvas::testing;
use crate::shortcut_dispatch::tests::{app_harness, tap};

/// A tool with a shortcut of its own leaves its letter (#4086) but stays in the history: the letter
/// falls back on the last tool it still picks, not on its group's first.
#[test]
fn a_tool_key_passes_over_a_remapped_tool_to_the_last_one_it_picks() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("prefs.set", json!({"path": "shortcuts.tools.select.polygonLasso", "value": "F6"})).unwrap();
    app.ui.remember_group_tool(Tool::MagneticLasso);
    app.ui.remember_group_tool(Tool::PolygonLasso);
    let mut h = app_harness(app);
    tap(&mut h, Key::L, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::MagneticLasso);
}

/// The Pen's unfinished points: the draft in `ui.pen`, as the tool host keeps it.
fn pen_knots(app: &PhotocraftApp) -> usize {
    app.ui.pen.as_ref().map_or(0, |pen| pen.draft.knots.len())
}

/// A document with the Pen tool selected and its points placed by clicks at `points`.
fn pen_app(points: &[[f64; 2]]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Pen;
    for at in points {
        testing::click(&mut app, *at, Modifiers::NONE);
    }
    app
}

#[test]
fn pen_command_z_and_backspace_retract_points_before_document_undo() {
    let mut app = pen_app(&[]);
    app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000"})).unwrap();
    // The rectangle's contextual task bar (#16755) would sit over the clicks below.
    app.ui.panels.context_task_bar = false;
    let history = app.session.active().unwrap().history.past_len();
    // Away from the rectangle's anchors, which the Pen would edit.
    for at in [[100.0, 100.0], [150.0, 100.0], [150.0, 150.0]] {
        testing::click(&mut app, at, Modifiers::NONE);
    }
    assert_eq!(pen_knots(&app), 3);

    // #12890: the clicks are History steps of their own, so ⌘Z takes back exactly one of them and stops there: the
    // rectangle's step, made before the path was started, is untouched.
    testing::key(&mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(pen_knots(&app), 2);
    assert_eq!(app.session.active().unwrap().history.past_len(), history + 2);
    testing::key(&mut app, Key::Backspace, Modifiers::NONE);
    assert_eq!(pen_knots(&app), 1);
    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    assert_eq!(pen_knots(&app), 0);
    assert_eq!(app.session.active().unwrap().history.past_len(), history + 2, "the draft's own deletions add no step");
    // The Work Path's steps go one at a time, and only then does regular Undo reach the rectangle.
    for want in [history + 1, history] {
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().history.past_len(), want);
    }
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().history.past_len(), history - 1);
    assert!(app.session.active().unwrap().doc.work_path.is_none(), "the Work Path went with its own steps");
}

#[test]
fn pen_custom_undo_binding_and_menu_retract_pending_points() {
    let mut app = pen_app(&[]);
    // A path operation, not the plain New Layer a click makes (#12890): with one, the anchors stay pending in the
    // draft until the finish, which is what this routing test is about.
    app.ui.tool_options.pen_path_op = "subtract".into();
    for at in [[10.0, 10.0], [50.0, 10.0]] {
        testing::click(&mut app, at, Modifiers::NONE);
    }
    // A library change older than the Pen points: Undo retracts the points first, then reaches the library.
    app.run("actions.reset", json!({"confirm": true, "mode": "append"})).unwrap();
    app.session.prefs.edit(|p| p.shortcuts.insert("edit.undo".into(), "Cmd+Shift+Y".into()));
    // Once rebound, the default key must no longer intercept pending points.
    testing::key(&mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(pen_knots(&app), 2);
    testing::key(&mut app, Key::Y, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(pen_knots(&app), 1);
    assert!(crate::menus::is_enabled(&app, "edit.undo"));
    let undo_label = |app: &PhotocraftApp| crate::menus::menu_rows(app).into_iter().find(|row| row.command.id == "edit.undo").unwrap().label;
    assert_ne!(undo_label(&app), "Undo Reset Actions");
    let ctx = testing::ctx(&app);
    crate::menus::invoke(&mut app, &ctx, "edit.undo", json!({})).unwrap();
    assert_eq!(pen_knots(&app), 0);
    assert_eq!(undo_label(&app), "Undo Reset Actions");
}

/// Every row of the catalog builds into the runtime's catalog (no repeated id, every row in the app scope), every tool is
/// a `Tool` row of its letter's group, and no two rows share a default key unless they are tools of one group, which
/// cycle (T-M12).
#[test]
fn the_catalog_builds() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let rows = crate::shortcut_dispatch::command_rows(&app);
    AppCatalog::new(rows.clone(), 0).unwrap_or_else(|e| panic!("the catalog refuses a row: {e:?}"));
    for t in Tool::ALL {
        let id = crate::tool_shortcuts::id(t);
        let row = rows.iter().find(|r| r.command.id == id).unwrap_or_else(|| panic!("{id} has no row"));
        assert_eq!(row.kind, CommandKind::Tool { group: crate::tool_shortcuts::default(t) }, "{id}");
    }
    let mut owners: std::collections::HashMap<String, (&str, &CommandKind)> = std::collections::HashMap::new();
    for row in &rows {
        for default in &row.defaults {
            if let Some((other, kind)) = owners.insert(default.to_string(), (&row.command.id, &row.kind)) {
                assert!(
                    matches!((kind, &row.kind), (CommandKind::Tool { .. }, CommandKind::Tool { .. })),
                    "{default} is the default of both {other} and {}",
                    row.command.id
                );
            }
        }
    }
}

#[test]
fn clipboard_events_become_pixel_shortcuts_outside_text() {
    let ctx = egui::Context::default();
    let raw = |mut events: Vec<egui::Event>, modifiers| {
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        egui::RawInput { events, ..Default::default() }
    };
    let keys = |r: &egui::RawInput| -> Vec<(Key, bool, bool)> {
        r.events
            .iter()
            .filter_map(|e| if let egui::Event::Key { key, pressed, modifiers, .. } = e { Some((*key, *pressed, modifiers.shift)) } else { None })
            .collect()
    };
    let cmd_shift = Modifiers::COMMAND | Modifiers::SHIFT;
    let mut r = raw(vec![egui::Event::Copy, egui::Event::Cut], cmd_shift);
    clipboard_keys(&ctx, false, &mut r);
    assert_eq!(keys(&r), vec![(Key::C, true, true), (Key::C, false, true), (Key::X, true, true), (Key::X, false, true)]);
    // A text paste becomes ⌘V; its key release then adds no second press.
    let up = egui::Event::Key { key: Key::V, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::COMMAND };
    let mut r = raw(vec![egui::Event::Paste("x".into()), up.clone()], Modifiers::COMMAND);
    clipboard_keys(&ctx, false, &mut r);
    assert_eq!(keys(&r), vec![(Key::V, true, false), (Key::V, false, false), (Key::V, false, false)]);
    // An image on the clipboard: egui-winit sends only the release. It still pastes.
    let mut r = raw(vec![up.clone()], Modifiers::COMMAND);
    clipboard_keys(&ctx, false, &mut r);
    assert_eq!(keys(&r), vec![(Key::V, true, false), (Key::V, false, false)]);
    // In a text field the events stay text clipboard events.
    let mut r = raw(vec![egui::Event::Paste("x".into())], Modifiers::COMMAND);
    clipboard_keys(&ctx, true, &mut r);
    assert!(matches!(r.events.as_slice(), [_, egui::Event::Paste(_)]));
}

/// #2638: on the web one ⌘V brings its key press and the browser's paste event; that is one paste.
#[test]
fn web_paste_key_and_paste_event_are_one_press() {
    let ctx = egui::Context::default();
    let key = |key, pressed| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::COMMAND };
    let mut r = egui::RawInput { events: vec![key(Key::V, true), egui::Event::Paste("x".into()), key(Key::X, true), egui::Event::Cut], ..Default::default() };
    clipboard_keys(&ctx, false, &mut r);
    let presses = |k| r.events.iter().filter(|e| matches!(e, egui::Event::Key { key, pressed: true, .. } if *key == k)).count();
    assert_eq!((presses(Key::V), presses(Key::X)), (1, 1));
    let mut r = egui::RawInput { events: vec![key(Key::V, false)], ..Default::default() };
    clipboard_keys(&ctx, false, &mut r);
    assert!(!r.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. })), "its release doesn't paste again");
}

/// egui-winit turns ⌘C / ⌘X / ⌘V into clipboard events and swallows the key's release, so the
/// press `clipboard_keys` makes of one needs its release too: without it the runtime holds the
/// letter down until the window loses focus, reads its next press as a repeat and runs no
/// shortcut for it (C picks no Crop tool after a copy, V no Move tool after a paste).
#[test]
fn a_clipboard_shortcut_leaves_its_letter_free() {
    let mut h = app_harness(PhotocraftApp::new(photocraft_engine::Session::new(), Default::default()));
    for (event, key, tool) in [(egui::Event::Copy, Key::C, Tool::Crop), (egui::Event::Paste("x".into()), Key::V, Tool::Move)] {
        h.state_mut().ui.tool = Tool::Brush;
        h.run_steps(2);
        h.event(egui::Event::ModifiersChanged(Modifiers::COMMAND));
        h.event(event);
        h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(3);
        tap(&mut h, key, Modifiers::NONE);
        assert_eq!(h.state().ui.tool, tool, "{key:?} after its clipboard shortcut");
    }
}

/// #21320: egui-winit ignores winit's repeat flag and sends a Copy, Cut or Paste event for every
/// auto-repeat while the shortcut is held, so a held Ctrl+V used to paste on every repeat. One
/// hold runs the command once: the repeats of the same key add no press, until a real key event
/// or a change of modifiers re-arms the next one.
#[test]
fn a_held_clipboard_shortcut_fires_once() {
    let ctx = egui::Context::default();
    let cmd = Modifiers::COMMAND;
    let paste = || egui::Event::Paste("x".into());
    let presses = |r: &egui::RawInput, k| r.events.iter().filter(|e| matches!(e, egui::Event::Key { key, pressed: true, .. } if *key == k)).count();
    // The hold: its first Paste fires, the auto-repeats that follow with no key event add nothing.
    let mut r = egui::RawInput { events: vec![egui::Event::ModifiersChanged(cmd), paste(), paste(), paste()], ..Default::default() };
    clipboard_keys(&ctx, false, &mut r);
    assert_eq!(presses(&r, Key::V), 1, "one paste per hold");
    // The next hold starts with its Ctrl press, a real key event: its first Paste fires again.
    let mut r = egui::RawInput {
        events: vec![egui::Event::Key { key: Key::ControlLeft, physical_key: None, pressed: true, repeat: false, modifiers: cmd }, paste()],
        ..Default::default()
    };
    clipboard_keys(&ctx, false, &mut r);
    assert_eq!(presses(&r, Key::V), 1, "a real key event re-arms the next hold");
    // Another clipboard key is no repeat of this one: ⌘C still fires after the held paste.
    let mut r = egui::RawInput { events: vec![egui::Event::Copy], ..Default::default() };
    clipboard_keys(&ctx, false, &mut r);
    assert_eq!(presses(&r, Key::C), 1, "another clipboard key is not a repeat");
}

/// #21320: on Windows and Linux the letter of a held ⌘V gives no key event, so tapping V again with
/// ⌘ still down is another Paste with nothing before it. Each tap pastes, at any pace a hand taps,
/// while the repeats of one hold, however long, never do.
#[test]
fn a_second_tap_after_a_pause_pastes_again() {
    let ctx = egui::Context::default();
    let frame = |time: f64, events: Vec<egui::Event>| {
        let mut r = egui::RawInput { events, time: Some(time), ..Default::default() };
        clipboard_keys(&ctx, false, &mut r);
        r.events.iter().filter(|e| matches!(e, egui::Event::Key { key: Key::V, pressed: true, .. })).count()
    };
    let paste = || vec![egui::Event::Paste("x".into())];
    frame(0.0, vec![egui::Event::ModifiersChanged(Modifiers::COMMAND)]);
    assert_eq!(frame(0.0, paste()), 1, "the first press fires at once");
    // The hold: an initial delay, then quick repeats, and the frames after its release.
    let repeats: usize = (0..200).map(|i| frame(0.5 + f64::from(i) * 0.03, paste())).sum();
    assert_eq!(repeats + frame(8.0, vec![]), 0, "a hold's repeats add nothing");
    // Taps with ⌘ never released, the last two closer than the initial delay of a hold.
    for time in [10.0, 10.3, 10.5] {
        assert_eq!(frame(time, paste()) + frame(time + 0.15, vec![]), 1, "the tap at {time} pastes once");
    }
    // ⌘ let go right after a tap: the tap still pastes.
    let tap = frame(11.0, paste()) + frame(11.02, vec![egui::Event::ModifiersChanged(Modifiers::NONE)]);
    assert_eq!(tap + frame(12.0, vec![]), 1, "releasing the modifier keeps the tap");
    // Steady taps with ⌘ held, one pace all through, each paste.
    frame(13.0, vec![egui::Event::ModifiersChanged(Modifiers::COMMAND)]);
    for i in 0..8 {
        let time = 14.0 + f64::from(i) * 0.3;
        assert_eq!(frame(time, paste()) + frame(time + 0.15, vec![]), 1, "the steady tap {i} pastes once");
    }
}

/// #21320: a system that repeats slower than ten times a second, or a frame that takes longer than
/// that, still makes one hold: the first repeats may run, but a steady slow rhythm does not go on
/// pasting, and one long frame does not add a paste.
#[test]
fn a_slow_or_stalled_hold_does_not_paste_on_every_repeat() {
    let ctx = egui::Context::default();
    let frame = |time: f64, events: Vec<egui::Event>| {
        let mut r = egui::RawInput { events, time: Some(time), ..Default::default() };
        clipboard_keys(&ctx, false, &mut r);
        r.events.iter().filter(|e| matches!(e, egui::Event::Key { key: Key::V, pressed: true, .. })).count()
    };
    let paste = || vec![egui::Event::Paste("x".into())];
    // A slow hold: 0.3 s between repeats, frames in between, after an initial delay.
    frame(0.0, vec![egui::Event::ModifiersChanged(Modifiers::COMMAND)]);
    let mut pastes = frame(0.0, paste());
    let mut time = 0.5;
    for _ in 0..30 {
        for step in 0..30 {
            pastes += frame(time + f64::from(step) * 0.01, if step == 0 { paste() } else { vec![] });
        }
        time += 0.3;
    }
    pastes += frame(time + 1.0, vec![]);
    assert!(pastes <= 3, "a slow hold's repeats stop pasting: {pastes}");
    // A normal hold whose frame after the first repeat takes longer than the repeat gap.
    frame(20.0, vec![egui::Event::ModifiersChanged(Modifiers::NONE)]);
    frame(20.0, vec![egui::Event::ModifiersChanged(Modifiers::COMMAND)]);
    let mut pastes = frame(20.0, paste());
    pastes += frame(20.5, paste());
    // The next frame took 0.2 s and holds the second repeat and the one after it.
    pastes += frame(20.7, paste()) + frame(20.73, paste());
    pastes += frame(22.0, vec![]);
    assert_eq!(pastes, 1, "one long frame adds no paste");
}

/// #21320: a key typed in a text field is a real key event like any other: it ends the hold the
/// last fire ran for, so a paste outside the field afterwards is a fresh press, not a repeat.
#[test]
fn a_key_typed_in_a_text_field_rearms_the_held_shortcut() {
    let ctx = egui::Context::default();
    let cmd = Modifiers::COMMAND;
    let paste = || egui::Event::Paste("x".into());
    let presses = |r: &egui::RawInput, k| r.events.iter().filter(|e| matches!(e, egui::Event::Key { key, pressed: true, .. } if *key == k)).count();
    // A paste outside the field runs; its auto-repeat adds nothing while the hold lasts.
    let mut r = egui::RawInput { events: vec![egui::Event::ModifiersChanged(cmd), paste(), paste()], ..Default::default() };
    clipboard_keys(&ctx, false, &mut r);
    assert_eq!(presses(&r, Key::V), 1, "one paste per hold");
    // The user types in a text field while ⌘ stays held.
    let mut r = egui::RawInput {
        events: vec![egui::Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: cmd }],
        ..Default::default()
    };
    clipboard_keys(&ctx, true, &mut r);
    // ⌘ never changed: the next paste outside the field is a fresh press, not the hold's repeat.
    let mut r = egui::RawInput { events: vec![paste()], ..Default::default() };
    clipboard_keys(&ctx, false, &mut r);
    assert_eq!(presses(&r, Key::V), 1, "a key typed in a text field re-arms the next paste");
}

/// #21320 end to end: holding Ctrl+V pastes one layer, not one per auto-repeat. The repeats of
/// the held shortcut arrive as more Paste events with no key event between them.
#[test]
fn a_held_paste_key_pastes_one_layer() {
    let mut h = app_harness(PhotocraftApp::new(photocraft_engine::Session::new(), Default::default()));
    h.state_mut().session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    h.state_mut().session.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 8})).unwrap();
    h.state_mut().session.execute("edit.copy", json!({})).unwrap();
    let (layers, history) = {
        let st = h.state().session.active().unwrap();
        (st.doc.layers.len(), st.history.past_len())
    };
    h.run_steps(2);
    // The hold: ⌘ down, then the paste event and the auto-repeats that follow it.
    h.event(egui::Event::ModifiersChanged(Modifiers::COMMAND));
    for _ in 0..6 {
        h.event(egui::Event::Paste(String::new()));
        h.run_steps(1);
    }
    h.run_steps(3);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.layers.len(), layers + 1, "one paste, not one per repeat");
    assert_eq!(st.history.past_len(), history + 1, "one undo step");
    // A second tap, ⌘ still down, some time later.
    h.run_steps(20);
    h.event(egui::Event::Paste(String::new()));
    h.run_steps(20);
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), layers + 2, "a second tap pastes again");
}
