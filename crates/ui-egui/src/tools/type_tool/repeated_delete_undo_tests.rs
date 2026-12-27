//! #28597: Ctrl+Backspace pressed several times in a row is one step for Undo inside an open type edit.

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::tools::type_tool::host::type_text;

type H = Harness<'static, Box<PhotocraftApp>>;
/// What happens between two presses, with its name.
type Between = (&'static str, fn(&mut H));

/// The text open for editing; `None` once the edit ended.
fn text(h: &H) -> Option<String> {
    super::current_text(h.state(), LayerId(h.state().ui.text_edit.as_ref()?.layer))
}

fn press(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(2);
}

#[test]
fn repeated_control_backspace_is_one_undo_step() {
    const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 640, "height": 360})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    // Short steps: the presses follow each other well within the pause that ends a run.
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_context(ctx.clone()).with_step_dt(0.02).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(4);
    h.state_mut().run("type.create", json!({"text": "ABCDEFGHIJ", "x": 50, "y": 100, "size": 48})).unwrap();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(2);
    let edit = h.state_mut().ui.text_edit.as_mut().unwrap();
    (edit.anchor, edit.caret) = (1, 1);
    let states = |h: &H| h.state().session.active().unwrap().history.entries().len();
    let before = states(&h);

    // The edit's first change: the history's Undo takes the run back.
    for _ in 0..3 {
        press(&mut h, CTRL, Key::Backspace);
    }
    assert_eq!(text(&h).as_deref(), Some("AEFGHIJ"));
    press(&mut h, CTRL, Key::Z);
    assert_eq!(text(&h).as_deref(), Some("ABCDEFGHIJ"));

    // After another change: a step of the edit.
    let edit = h.state_mut().ui.text_edit.as_mut().unwrap();
    (edit.anchor, edit.caret) = (1, 1);
    type_text(h.state_mut(), "x");
    h.run_steps(2);
    for _ in 0..3 {
        press(&mut h, CTRL, Key::Backspace);
    }
    assert_eq!(text(&h).as_deref(), Some("AxEFGHIJ"));
    press(&mut h, CTRL, Key::Z);
    assert_eq!(text(&h).as_deref(), Some("AxBCDEFGHIJ"));
    press(&mut h, CTRL | Modifiers::SHIFT, Key::Z);
    assert_eq!(text(&h).as_deref(), Some("AxEFGHIJ"));

    // Presses with a pause, a caret move there and back, or another deletion between them stay steps of their own.
    let between: [Between; 3] = [
        ("a pause", |h| h.run_steps(100)),
        ("a caret move", |h| {
            press(h, Modifiers::NONE, Key::ArrowRight);
            press(h, Modifiers::NONE, Key::ArrowLeft);
        }),
        ("a plain Delete", |h| press(h, Modifiers::NONE, Key::Delete)),
    ];
    for (what, between) in between {
        let edit = h.state_mut().ui.text_edit.as_mut().unwrap();
        (edit.anchor, edit.caret) = (0, 0);
        h.run_steps(1);
        press(&mut h, CTRL, Key::Backspace);
        between(&mut h);
        let left = text(&h);
        assert!(left.is_some());
        press(&mut h, CTRL, Key::Backspace);
        assert_ne!(text(&h), left);
        press(&mut h, CTRL, Key::Z);
        assert_eq!(text(&h), left, "{what}");
    }

    super::super::commit(h.state_mut());
    h.run_steps(2);
    assert_eq!(states(&h), before + 1, "the edit is one history state");
}

#[test]
fn presses_in_one_frame_join_unless_a_key_came_between() {
    // An edit of "xABCDEFGHIJ" with its caret after the x, and typing as its first change.
    let open_after_typing = || -> H {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 640, "height": 360})).unwrap();
        app.sync_views();
        let ctx = app.ctx().clone();
        let mut h =
            Harness::builder().with_size(vec2(1440.0, 900.0)).with_context(ctx.clone()).with_step_dt(0.02).with_max_steps(64).build_eframe(move |_cc| app);
        h.run_steps(4);
        h.state_mut().run("type.create", json!({"text": "ABCDEFGHIJ", "x": 50, "y": 100, "size": 48})).unwrap();
        crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
        h.run_steps(2);
        let edit = h.state_mut().ui.text_edit.as_mut().unwrap();
        (edit.anchor, edit.caret) = (0, 0);
        type_text(h.state_mut(), "x");
        h.run_steps(2);
        let edit = h.state_mut().ui.text_edit.as_mut().unwrap();
        (edit.anchor, edit.caret) = (1, 1);
        h.run_steps(1);
        h
    };
    const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    const NONE: Modifiers = Modifiers::NONE;
    const DEL: (Modifiers, Key) = (CTRL, Key::Backspace);
    const RIGHT: (Modifiers, Key) = (NONE, Key::ArrowRight);
    const LEFT: (Modifiers, Key) = (NONE, Key::ArrowLeft);
    // What reaches the editor in each frame, and what one Undo brings back after them.
    type Frames = &'static [&'static [(Modifiers, Key)]];
    let cases: [(&str, Frames, &str); 5] = [
        ("presses in one frame", &[&[DEL, DEL]], "xABCDEFGHIJ"),
        ("a caret move in the frame", &[&[DEL, RIGHT, LEFT, DEL]], "xBCDEFGHIJ"),
        ("a caret move before the press", &[&[DEL], &[RIGHT, LEFT, DEL]], "xBCDEFGHIJ"),
        ("a caret move after the press", &[&[DEL, RIGHT, LEFT], &[DEL]], "xBCDEFGHIJ"),
        ("presses around a move", &[&[DEL, DEL, RIGHT, LEFT, DEL]], "xCDEFGHIJ"),
    ];
    for (what, frames, undone) in cases {
        let mut h = open_after_typing();
        for frame in frames {
            for &(modifiers, key) in *frame {
                h.key_press_modifiers(modifiers, key);
            }
            h.run_steps(1);
        }
        h.run_steps(1);
        assert_ne!(text(&h).as_deref(), Some("xABCDEFGHIJ"), "{what}");
        press(&mut h, CTRL, Key::Z);
        assert_eq!(text(&h).as_deref(), Some(undone), "{what}");
    }
}
