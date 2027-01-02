//! #33560: a selection tool's ⌘-drag on an Indexed Color or Bitmap Background moves it, as the Move tool
//! does, with Auto-Select on or off. With it on, the stand-in picks the layer under the pointer without Auto-Select's
//! skipping of locked layers, and the pick took the Background for a locked hit: the drag started a layer marquee that
//! dropped the layer selection on release. An RGB Background still stays put.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// An 80 x 60 document whose Background is black, converted by `modes` in turn, the Rectangular Marquee tool picked
/// with the Move tool's Auto-Select as given and the Background selected.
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
    app.ui.tool = Tool::RectMarquee;
    app.ui.tool_options.move_auto_select = auto_select;
    app.ui.extras.snap = false;
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.select", json!({"layer": background})).unwrap();
    app
}

/// A ⌘-drag 20 px to the left; the alerts it leaves open are closed.
fn cmd_drag_left(app: &mut PhotocraftApp) {
    use crate::canvas::{ToolEvent, tool_event};
    let mods = Modifiers::COMMAND;
    tool_event(app, ToolEvent::Down { x: 40.0, y: 30.0, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: 20.0, y: 30.0, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: 20.0, y: 30.0 }, mods);
    let ctx = app.ctx().clone();
    let ids: Vec<_> = app.framework.dialogs.stack().ids().collect();
    for id in ids {
        app.framework.dialogs.cancel_by_id(&ctx, id);
    }
}

/// The first channel of the Background at `(x, y)`: 0 black, 1 white.
fn background_at(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let bg = app.session.active().unwrap().doc.background().expect("still a Background");
    let photocraft_doc::LayerContent::Raster(s) = &bg.content else { panic!("the Background is a pixel layer") };
    s.pixel(x, y)[0]
}

fn selected(app: &PhotocraftApp) -> Vec<photocraft_doc::LayerId> {
    app.session.active().unwrap().selected_layers().to_vec()
}

#[test]
fn a_cmd_drag_moves_a_background_that_moves_freely() {
    let bitmap = [("image.mode.grayscale", json!({})), ("image.mode.bitmap", json!({"method": "threshold"}))];
    let documents = [("indexed", &[("image.mode.indexedColor", json!({}))][..]), ("bitmap", &bitmap[..])];
    for ((name, modes), auto_select) in documents.into_iter().flat_map(|d| [(d, true), (d, false)]) {
        let what = format!("{name}, Auto-Select {auto_select}");
        let mut app = black_background(modes, auto_select);
        let before = selected(&app);
        assert!(background_at(&app, 70, 30) < 0.5, "{what}: black before the drag");
        cmd_drag_left(&mut app);
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Move"), "{what}: the drag moved the layer");
        assert!(background_at(&app, 70, 30) > 0.5, "{what}: the uncovered strip is white");
        assert!(background_at(&app, 10, 30) < 0.5, "{what}: the rest stays black");
        assert_eq!(selected(&app), before, "{what}: the layer selection is kept");
        assert!(app.session.active().unwrap().doc.selection.is_none(), "{what}: no selection drawn");
    }
}

#[test]
fn an_rgb_background_stays_put() {
    for auto_select in [true, false] {
        let mut app = black_background(&[("image.mode.bits16", json!({}))], auto_select);
        let before = app.session.active().unwrap().history.past_len();
        cmd_drag_left(&mut app);
        assert_eq!(app.session.active().unwrap().history.past_len(), before, "Auto-Select {auto_select}: nothing recorded");
        assert!(background_at(&app, 70, 30) < 0.5, "Auto-Select {auto_select}: the Background stayed put");
    }
}
