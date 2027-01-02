//! #28597: Ctrl+Backspace pressed several times in a row is one step for Undo inside an open type edit.

use egui::{Event, Key, Modifiers};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{self, raw_frame};
use crate::tools::type_tool::commit_tests::edit_active;
use crate::tools::type_tool::host::type_text;

const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };

/// What happens between two presses, with its name.
type Between = (&'static str, fn(&mut PhotocraftApp));

/// The text open for editing; `None` once the edit ended.
fn text(app: &PhotocraftApp) -> Option<String> {
    super::current_text(app, LayerId(app.ui.text_edit.as_ref()?.layer))
}

fn press(app: &mut PhotocraftApp, modifiers: Modifiers, key: Key) {
    testing::key(app, key, modifiers);
}

fn caret(app: &mut PhotocraftApp, at: usize) {
    if let Some(edit) = app.ui.text_edit.as_mut() {
        (edit.anchor, edit.caret) = (at, at);
    }
}

/// An open edit of a layer with the text "ABCDEFGHIJ".
fn editing() -> Result<Box<PhotocraftApp>, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 640, "height": 360}))?;
    app.sync_views();
    app.run("type.create", json!({"text": "ABCDEFGHIJ", "x": 50, "y": 100, "size": 48}))?;
    edit_active(&mut app);
    Ok(app)
}

#[test]
fn repeated_control_backspace_is_one_undo_step() {
    let mut app = editing().unwrap();
    caret(&mut app, 1);
    let states = |app: &PhotocraftApp| app.session.active().unwrap().history.entries().len();
    let before = states(&app);

    // The edit's first change: the history's Undo takes the run back.
    for _ in 0..3 {
        press(&mut app, CTRL, Key::Backspace);
    }
    assert_eq!(text(&app).as_deref(), Some("AEFGHIJ"));
    press(&mut app, CTRL, Key::Z);
    assert_eq!(text(&app).as_deref(), Some("ABCDEFGHIJ"));

    // After another change: a step of the edit.
    caret(&mut app, 1);
    type_text(&mut app, "x");
    testing::frame(&mut app);
    for _ in 0..3 {
        press(&mut app, CTRL, Key::Backspace);
    }
    assert_eq!(text(&app).as_deref(), Some("AxEFGHIJ"));
    press(&mut app, CTRL, Key::Z);
    assert_eq!(text(&app).as_deref(), Some("AxBCDEFGHIJ"));
    press(&mut app, CTRL | Modifiers::SHIFT, Key::Z);
    assert_eq!(text(&app).as_deref(), Some("AxEFGHIJ"));

    // Presses with a pause, a caret move there and back, or another deletion between them stay steps of their own.
    let between: [Between; 3] = [
        ("a pause", |app| app.canvas_tools.frames.as_mut().expect("the frames of the keys before").advance(2.0)),
        ("a caret move", |app| {
            press(app, Modifiers::NONE, Key::ArrowRight);
            press(app, Modifiers::NONE, Key::ArrowLeft);
        }),
        ("a plain Delete", |app| press(app, Modifiers::NONE, Key::Delete)),
    ];
    for (what, between) in between {
        caret(&mut app, 0);
        testing::frame(&mut app);
        press(&mut app, CTRL, Key::Backspace);
        between(&mut app);
        let left = text(&app);
        assert!(left.is_some());
        press(&mut app, CTRL, Key::Backspace);
        assert_ne!(text(&app), left);
        press(&mut app, CTRL, Key::Z);
        assert_eq!(text(&app), left, "{what}");
    }

    super::super::commit(&mut app);
    assert_eq!(states(&app), before + 1, "the edit is one history state");
}

#[test]
fn presses_in_one_frame_join_unless_a_key_came_between() {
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
        // An edit of "xABCDEFGHIJ" with its caret after the x, and typing as its first change.
        let mut app = editing().unwrap();
        caret(&mut app, 0);
        type_text(&mut app, "x");
        testing::frame(&mut app);
        caret(&mut app, 1);
        testing::frame(&mut app);
        for frame in frames {
            let keys = frame
                .iter()
                .flat_map(|&(modifiers, key)| [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }));
            raw_frame(&mut app, keys.collect());
        }
        testing::frame(&mut app);
        assert_ne!(text(&app).as_deref(), Some("xABCDEFGHIJ"), "{what}");
        press(&mut app, CTRL, Key::Z);
        assert_eq!(text(&app).as_deref(), Some(undone), "{what}");
    }
}
