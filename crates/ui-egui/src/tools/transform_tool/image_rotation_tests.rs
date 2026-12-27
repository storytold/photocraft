//! #30410: with a Free Transform box open, Image > Image Rotation changes neither the canvas nor the history, and the
//! box keeps its pending change. They used to turn the canvas under the box, which then stayed where it was.

use serde_json::json;

use super::*;

const ITEMS: [&str; 5] = [
    "image.imageRotation.flipCanvasHorizontal",
    "image.imageRotation.flipCanvasVertical",
    "image.imageRotation.180",
    "image.imageRotation.90cw",
    "image.imageRotation.90ccw",
];

/// A 64 x 40 document with a red square, and a Free Transform box moved 8 px right and 4 px down.
fn moved_box() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 40})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, a| {
            doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(8, 8, 24, 24), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved(craft::behavior::kurbo::Vec2::new(8.0, 4.0)));
    app
}

fn size_and_steps(app: &PhotocraftApp) -> ((u32, u32), usize) {
    let st = app.session.active().unwrap();
    ((st.doc.size.width, st.doc.size.height), st.history.past_len())
}

#[test]
fn the_image_rotation_items_do_nothing_under_a_pending_box() {
    let mut app = moved_box();
    let ctx = app.ctx().clone();
    let before = size_and_steps(&app);
    let box_before = serde_json::to_value(&app.ui.transform).unwrap();
    for id in ITEMS {
        assert!(crate::menus::is_enabled(&app, id), "{id} stays enabled");
        let r = crate::menus::invoke(&mut app, &ctx, id, json!({}));
        assert!(r.is_err(), "{id} is refused under the box");
        assert_eq!(size_and_steps(&app), before, "{id} changes neither the canvas nor the history");
        assert!(app.ui.transform.is_some(), "{id}: the box stays open");
        assert_eq!(serde_json::to_value(&app.ui.transform).unwrap(), box_before, "{id}: the box keeps its pending change");
    }
}

#[test]
fn the_image_rotation_items_work_again_once_the_box_closes() {
    let mut app = moved_box();
    let ctx = app.ctx().clone();
    cancel(&mut app);
    let (size, steps) = size_and_steps(&app);
    crate::menus::invoke(&mut app, &ctx, "image.imageRotation.90cw", json!({})).unwrap();
    assert_eq!(size_and_steps(&app), ((size.1, size.0), steps + 1));
}

/// While the box's commit still runs, a click is refused with the commit's own message too, not run on the canvas.
#[test]
fn the_image_rotation_items_are_box_commands_while_the_commit_runs() {
    for id in ITEMS {
        assert!(super::commit::box_command(id), "{id}");
    }
}
