//! #31125, #31070: while Puppet Warp or Perspective Warp is open, Undo and Redo step the session,
//! never the document history behind it.

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_doc::Document;
use serde_json::{Value, json};

use craft::ui::runtime::commands::CommandState;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A painted layer with one undoable and one redoable step around it, in the whole app.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(10, 10, 190, 110), &[0.2, 0.6, 0.9, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_context(ctx).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(4);
    h
}

/// The document history: its undo depth and the document it shows.
fn history(h: &H) -> (usize, Document) {
    let st = h.state().session.active().unwrap();
    (st.history.past_len(), (*st.doc).clone())
}

fn press(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(2);
}

fn enabled(h: &H, id: &str) -> bool {
    crate::menus::is_enabled(h.state(), id)
}

/// The command as the menu and the control channel run it: `{}` opens the session, `{"ui": ..}` drives it.
fn ui_call(h: &mut H, command: &str, params: Value) {
    let ctx = h.ctx.clone();
    crate::distort_ui::menu(h.state_mut(), &ctx, command, &params).unwrap().unwrap();
    h.run_steps(2);
}

#[test]
fn undo_and_redo_step_an_open_pin_warp_not_the_document() {
    let mut h = harness();
    ui_call(&mut h, "edit.puppetWarp", json!({}));
    let before = history(&h);
    assert_eq!((enabled(&h, "edit.undo"), enabled(&h, "edit.redo")), (false, false), "nothing to step in a new session");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    press(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert_eq!(history(&h), before, "the keys never move the document");

    let edit = add_pin(&h);
    crate::puppet_ui::session_apply(h.state_mut(), edit).unwrap();
    h.run_steps(2);
    assert_eq!(pins(&h), 1);
    assert!(enabled(&h, "edit.undo"));

    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(pins(&h), 0, "Undo takes back the pin");
    assert!(enabled(&h, "edit.redo"));
    press(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert_eq!(pins(&h), 1, "Redo brings it back");

    // Edit > Undo and the control channel run the command itself.
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(pins(&h), 0);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.state_mut().run("edit.redo", json!({})).unwrap();
    assert_eq!(pins(&h), 1);
    // The History aliases of Undo and Redo are the same action.
    assert!(enabled(&h, "history.undo"));
    h.state_mut().run("history.undo", json!({})).unwrap();
    assert_eq!(pins(&h), 0);
    h.state_mut().run("history.redo", json!({})).unwrap();
    assert_eq!(pins(&h), 1);
    assert_eq!(history(&h), before, "the document never moved");

    ui_call(&mut h, "edit.puppetWarp", json!({"ui": {"cancel": true}}));
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(history(&h).0, before.0 - 1, "after the session Undo works on the document again");
}

fn add_pin(h: &H) -> craft::imaging::ui::warp::pin::PinEdit {
    use craft::behavior::kurbo::Point;
    use craft::imaging::ui::warp::pin::{Pin, PinEdit};
    let before = h.state().distort.puppet.as_ref().unwrap().warp.pins().to_vec();
    let mut after = before.clone();
    // With no pins the mesh is at rest, so the pin's rest point is where it shows.
    let at = Point::new(100.0, 60.0);
    after.push(Pin::new(at, at));
    PinEdit::replace(&before, after, "Add Pin")
}

fn pins(h: &H) -> usize {
    h.state().distort.puppet.as_ref().unwrap().warp.pins().len()
}

fn add_plane() -> craft::imaging::ui::warp::perspective::PerspectiveEdit {
    use craft::behavior::kurbo::Point;
    use craft::imaging::ui::warp::perspective::{PerspectiveEdit, Plane};
    let quad = [Point::new(20.0, 20.0), Point::new(100.0, 20.0), Point::new(100.0, 100.0), Point::new(20.0, 100.0)];
    PerspectiveEdit::replace(&[], vec![Plane::new(quad, quad)], "Add Plane")
}

#[test]
fn undo_and_redo_step_an_open_perspective_warp_not_the_document() {
    let mut h = harness();
    ui_call(&mut h, "edit.perspectiveWarp", json!({}));
    let before = history(&h);
    assert_eq!((enabled(&h, "edit.undo"), enabled(&h, "edit.redo")), (false, false), "nothing to step in a new session");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    press(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert_eq!(history(&h), before, "the keys never move the document");

    let planes = |h: &H| h.state().distort.perspective.as_ref().unwrap().warp.planes().len();
    let s = h.state_mut().distort.perspective.as_mut().unwrap();
    s.warp.apply(add_plane());
    h.run_steps(2);
    assert_eq!(planes(&h), 1);
    assert!(enabled(&h, "edit.undo"));

    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(planes(&h), 0, "Undo takes back the plane");
    press(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert_eq!(planes(&h), 1, "Redo brings it back");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(planes(&h), 0);
    h.state_mut().run("edit.redo", json!({})).unwrap();
    assert_eq!(planes(&h), 1);
    // The History aliases of Undo and Redo are the same action.
    assert!(enabled(&h, "history.undo"));
    h.state_mut().run("history.undo", json!({})).unwrap();
    assert_eq!(planes(&h), 0);
    h.state_mut().run("history.redo", json!({})).unwrap();
    assert_eq!(planes(&h), 1);
    assert_eq!(history(&h), before, "the document never moved");

    ui_call(&mut h, "edit.perspectiveWarp", json!({"ui": {"cancel": true}}));
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(history(&h).0, before.0 - 1, "after the session Undo works on the document again");
}

/// A Curvature Pen path still being drawn waits under the warp: Undo is the session's.
#[test]
fn an_unfinished_pen_path_does_not_take_undo_from_an_open_warp() {
    use crate::canvas::{ToolEvent, tool_event};
    let mut h = harness();
    h.state_mut().ui.tool = crate::Tool::CurvaturePen;
    for (x, y) in [(20.0, 20.0), (80.0, 40.0), (140.0, 20.0)] {
        tool_event(h.state_mut(), ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
        tool_event(h.state_mut(), ToolEvent::Up { x, y }, Modifiers::NONE);
    }
    let anchors = |h: &H| h.state().ui.pen.as_ref().map_or(0, |pen| pen.draft.knots.len());
    assert_eq!(anchors(&h), 3);
    ui_call(&mut h, "edit.puppetWarp", json!({}));
    assert_eq!((enabled(&h, "edit.undo"), enabled(&h, "edit.redo")), (false, false), "nothing to step in a new session");

    let edit = add_pin(&h);
    crate::puppet_ui::session_apply(h.state_mut(), edit).unwrap();
    h.run_steps(2);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!((pins(&h), anchors(&h)), (0, 3), "Undo takes back the pin, not an anchor");
}

#[test]
fn toggle_last_state_and_history_steps_are_refused_while_a_warp_is_open() {
    const MOVES: [&str; 6] =
        ["edit.toggleLastState", "history.stepBackward", "history.stepForward", "history.selectState", "history.selectSnapshot", "history.deleteState"];
    for command in ["edit.puppetWarp", "edit.perspectiveWarp"] {
        let mut h = harness();
        ui_call(&mut h, command, json!({}));
        let before = history(&h);
        for id in MOVES {
            assert!(!enabled(&h, id), "{id} is off while {command} is open");
            let error = h.state_mut().run(id, json!({"state": 0})).unwrap_err();
            assert!(error.to_string().contains("Commit or cancel the warp first"), "{id}: {error}");
        }
        assert_eq!(history(&h), before, "the document never moved under {command}");

        // The History panel's menu and trash offer only what runs.
        let panel_on = |h: &H, id: &str| {
            let states = crate::panels::history_menu_ui::command_states(h.state());
            states.iter().find(|(c, _)| c.id == id).is_some_and(|(_, state)| *state == CommandState::new().enabled(true))
        };
        for id in ["history.stepForward", "history.stepBackward", "history.deleteState"] {
            assert!(!panel_on(&h, id), "the panel's {id} is off while {command} is open");
        }
        let key = crate::panels::history::current_key(h.state()).unwrap();
        assert!(!crate::panels::history::can_delete(h.state(), &key), "the trash skips the current state while {command} is open");

        ui_call(&mut h, command, json!({"ui": {"cancel": true}}));
        assert!(enabled(&h, "history.stepBackward"), "History steps work again after {command} is cancelled");
        assert!(panel_on(&h, "history.stepBackward"), "the panel's Step Backward is back after {command} is cancelled");
        assert!(crate::panels::history::can_delete(h.state(), &key), "the trash works again after {command} is cancelled");
    }
}
