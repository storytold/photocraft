//! #18127, #34063: a command key pressed while the Lasso's mouse button is still held is ignored, as measured in the
//! reference application: the drag goes on, the release makes the same selection as without the key with one "Lasso"
//! step, and no layer is deleted. With no gesture in progress the delete keys keep their usual route. Driven through the
//! real canvas and the app's key route.

use craft::keymap::Mods;
use craft::ui::runtime::windows::{Released, WindowHost};
use egui::{Key, Modifiers, ViewportId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// 800 x 600 on white, an opaque pixel layer "Red" active, no selection, the Lasso.
fn app() -> Box<PhotocraftApp> {
    app_with(false)
}

/// [`app`], in a run started with or without the legacy undo keys.
fn app_with(legacy_undo: bool) -> Box<PhotocraftApp> {
    let mut session = photocraft_engine::Session::new();
    session.prefs.edit(|p| p.use_legacy_undo_shortcuts = legacy_undo);
    session.prefs.launch();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.ui.tool = Tool::Lasso;
    app
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

fn steps(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries().iter().map(ToString::to_string).collect()
}

/// The selection's bounds and its value on a coarse grid over the document.
fn selection(app: &PhotocraftApp) -> Option<(Rect, Vec<u8>)> {
    let st = app.session.active()?;
    let sel = st.doc.selection.as_ref()?;
    let grid = (0..600).step_by(10).flat_map(|y| (0..800).step_by(10).map(move |x| (x, y)));
    Some((sel.content_bounds(), grid.map(|(x, y)| (sel.pixel(x, y)[0] * 255.0).round() as u8).collect()))
}

/// Press at 100,100, drag to 300,100, `key` with the button held (none: no key), drag to 200,300 and release.
fn lasso(app: &mut PhotocraftApp, key: Option<(Key, Modifiers)>) {
    testing::press(app, [100.0, 100.0], Modifiers::NONE);
    testing::move_to(app, [200.0, 100.0], Modifiers::NONE);
    testing::move_to(app, [300.0, 100.0], Modifiers::NONE);
    if let Some((key, mods)) = key {
        testing::key(app, key, mods);
    }
    testing::move_to(app, [250.0, 200.0], Modifiers::NONE);
    testing::move_to(app, [200.0, 300.0], Modifiers::NONE);
    testing::release(app, [200.0, 300.0], Modifiers::NONE);
}

#[test]
fn a_command_key_during_a_held_lasso_drag_changes_nothing() {
    let mut plain = app();
    let before = steps(&plain);
    lasso(&mut plain, None);
    let expected = selection(&plain).expect("the drag selects");
    assert!(!expected.0.is_empty(), "the outline encloses pixels");
    assert_eq!(steps(&plain)[before.len()..], ["Lasso"], "without a key: one Lasso step");
    // The command keys and the tool letter: #34063.
    for key in [
        (Key::Backspace, Modifiers::NONE),
        (Key::Delete, Modifiers::NONE),
        (Key::Z, Modifiers::COMMAND),
        (Key::B, Modifiers::NONE),
        (Key::Backspace, Modifiers::ALT),
        (Key::A, Modifiers::COMMAND),
        (Key::J, Modifiers::COMMAND),
    ] {
        let mut app = app();
        let (before, count) = (steps(&app), layers(&app));
        lasso(&mut app, Some(key));
        assert_eq!(app.ui.tool, Tool::Lasso, "{key:?}: the tool stays");
        assert_eq!(layers(&app), count, "{key:?}: the layer is still there");
        assert_eq!(steps(&app)[..before.len()], before[..], "{key:?}: the earlier steps stay");
        assert_eq!(steps(&app)[before.len()..], ["Lasso"], "{key:?}: one Lasso step and nothing else");
        assert_eq!(selection(&app).as_ref(), Some(&expected), "{key:?}: the same selection as without the key");
    }
}

/// Presses and lets go of Undo's key and Cmd or Ctrl while Alt stays down; `testing::key` lets go of Alt too.
fn undo_key_with_alt_held(app: &mut PhotocraftApp) {
    let host = WindowHost::of(app.ctx());
    let z = craft::keymap::Key::Z;
    host.inject_key(ViewportId::ROOT, z, Mods { cmd: true, alt: true, ..Mods::NONE }, true);
    host.inject_release(ViewportId::ROOT, None, Released::Key(z));
    testing::modifiers(app, Modifiers::ALT);
    // The command the key fired runs in the next frame's key route.
    testing::frame(app);
}

/// Between straight segments, with Alt held and the button up, Undo's key takes nothing back (#34063). The legacy undo
/// keys give the same chord to Step Backward.
#[test]
fn undo_between_straight_segments_changes_nothing() {
    let segments = |legacy_undo: bool, undo: bool| {
        let mut app = app_with(legacy_undo);
        let before = steps(&app);
        testing::press(&mut app, [100.0, 100.0], Modifiers::NONE);
        testing::move_to(&mut app, [300.0, 100.0], Modifiers::NONE);
        testing::move_to(&mut app, [300.0, 100.0], Modifiers::ALT);
        testing::release(&mut app, [300.0, 100.0], Modifiers::ALT);
        // Not `testing::click`, which lets go of Alt after it.
        testing::press(&mut app, [300.0, 300.0], Modifiers::ALT);
        testing::release(&mut app, [300.0, 300.0], Modifiers::ALT);
        assert_eq!(steps(&app), before, "the outline is still open");
        if undo {
            undo_key_with_alt_held(&mut app);
            assert_eq!(steps(&app), before, "legacy keys {legacy_undo}: the key changes no step");
        }
        testing::modifiers(&mut app, Modifiers::NONE);
        assert_eq!(steps(&app)[..before.len()], before[..], "legacy keys {legacy_undo}: the earlier steps stay");
        assert_eq!(steps(&app)[before.len()..], ["Lasso"], "letting go of Alt closes the outline into one step");
        selection(&app).expect("the outline selects")
    };
    let expected = segments(false, false);
    for legacy_undo in [false, true] {
        assert_eq!(segments(legacy_undo, true), expected, "legacy keys {legacy_undo}: the same selection as without the key");
    }
}

#[test]
fn a_delete_key_with_no_lasso_gesture_keeps_its_route() {
    for key in [Key::Backspace, Key::Delete] {
        let mut app = app();
        let count = layers(&app);
        testing::key(&mut app, key, Modifiers::NONE);
        assert_eq!(layers(&app), count - 1, "{key:?}: no selection and no gesture: the active layer is deleted");
        assert_eq!(steps(&app).last().map(String::as_str), Some("Delete Layer"), "{key:?}");
    }
}
