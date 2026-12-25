//! #19857, #25482: with Auto-Select on or off, a Move-tool drag on an Indexed Color or Bitmap Background moves it in one
//! "Move" step, and the canvas it uncovers is white. RGB keeps refusing the Background with the lock alert.

use egui::Modifiers;
use serde_json::json;

use super::MESSAGE;
use crate::PhotocraftApp;
use crate::state::Tool;

/// An 80 x 60 document whose Background is black, converted by `modes` in turn, the Move tool picked.
fn black_background(modes: &[(&str, serde_json::Value)], auto_select: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
    app.session
        .edit("black", |doc, _| {
            let bounds = doc.bounds();
            let photocraft_doc::LayerContent::Raster(s) = &mut doc.background_mut().unwrap().content else { panic!("the Background is a pixel layer") };
            let mut black = vec![0.0; s.channels()];
            if s.format().alpha {
                *black.last_mut().unwrap() = 1.0;
            }
            s.fill_rect(bounds, &black);
            Ok(())
        })
        .unwrap();
    for (mode, params) in modes {
        app.run(mode, params.clone()).unwrap();
    }
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = auto_select;
    app.ui.extras.snap = false;
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.select", json!({"layer": background})).unwrap();
    app
}

/// A Move-tool drag 20 px to the left: the messages of the alerts it leaves open, which are then closed.
fn drag_left(app: &mut PhotocraftApp) -> Vec<String> {
    drag_left_with(app, Modifiers::NONE)
}

fn drag_left_with(app: &mut PhotocraftApp, mods: Modifiers) -> Vec<String> {
    use craft::ui::dialog::StackDialog;

    use crate::canvas::{ToolEvent, tool_event};
    tool_event(app, ToolEvent::Down { x: 40.0, y: 30.0, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: 20.0, y: 30.0, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: 20.0, y: 30.0 }, mods);
    let ctx = app.ctx().clone();
    let dialogs = &mut app.framework.dialogs;
    let ids: Vec<_> = dialogs.stack().ids().collect();
    let alert = |id| dialogs.get_by_id::<craft::ui::dialog::HostedAlert>(id)?.json_fields()?.get("message")?.as_str().map(String::from);
    let messages = ids.iter().copied().filter_map(alert).collect();
    for id in ids {
        dialogs.cancel_by_id(&ctx, id);
    }
    messages
}

/// The first channel of the Background at `(x, y)`: 0 black, 1 white.
fn background_at(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let bg = app.session.active().unwrap().doc.background().expect("still a Background");
    let photocraft_doc::LayerContent::Raster(s) = &bg.content else { panic!("the Background is a pixel layer") };
    s.pixel(x, y)[0]
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// The drag moved the Background in one "Move" step and left a white strip on the right edge.
fn assert_moved_with_white_strip(app: &mut PhotocraftApp, what: &str) {
    let before = steps(app);
    assert!(background_at(app, 70, 30) < 0.5, "{what}: black before the move");
    assert!(drag_left(app).is_empty(), "{what}: no lock alert");
    assert_eq!(steps(app), before + 1, "{what}: one history step");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Move"), "{what}");
    assert!(background_at(app, 70, 30) > 0.5, "{what}: the uncovered strip is white");
    assert!(background_at(app, 10, 30) < 0.5, "{what}: the rest stays black");
}

#[test]
fn an_indexed_background_moves_and_leaves_white() {
    for auto_select in [false, true] {
        let mut app = black_background(&[("image.mode.indexedColor", json!({}))], auto_select);
        assert_moved_with_white_strip(&mut app, &format!("indexed, Auto-Select {auto_select}"));
    }
}

#[test]
fn a_bitmap_background_moves_and_leaves_white() {
    for auto_select in [false, true] {
        let mut app = black_background(&[("image.mode.grayscale", json!({})), ("image.mode.bitmap", json!({"method": "threshold"}))], auto_select);
        assert_moved_with_white_strip(&mut app, &format!("bitmap, Auto-Select {auto_select}"));
    }
}

#[test]
fn an_rgb_background_is_still_refused() {
    // At 16 bits: an 8- and 32-bit RGB lone Background is offered a conversion on release instead (the Move drag's
    // convert prompt, move_background_convert_dialog_tests, later than this test).
    let mut app = black_background(&[("image.mode.bits16", json!({}))], false);
    let before = steps(&app);
    assert_eq!(drag_left(&mut app), [MESSAGE]);
    assert_eq!(steps(&app), before, "nothing moved");
    assert!(background_at(&app, 70, 30) < 0.5, "the Background stayed put");
}

/// #27888: these documents take no copy of a layer, so an ⌥-drag is refused; it must not move the original instead.
#[test]
fn a_copying_drag_is_refused_and_leaves_the_background_in_place() {
    let bitmap = [("image.mode.grayscale", json!({})), ("image.mode.bitmap", json!({"method": "threshold"}))];
    for modes in [&[("image.mode.indexedColor", json!({}))][..], &bitmap[..]] {
        let mut app = black_background(modes, false);
        let before = steps(&app);
        assert_eq!(drag_left_with(&mut app, Modifiers::ALT), [MESSAGE], "{modes:?}");
        assert_eq!(steps(&app), before, "{modes:?}: nothing recorded");
        assert_eq!(app.session.active().unwrap().doc.layers.len(), 1, "{modes:?}: no copy");
        assert!(background_at(&app, 70, 30) < 0.5, "{modes:?}: the Background stayed put");
    }
}
