//! #27482: Free Transform of a selected part of a layer mask shows the background colour behind it, as the commit
//! leaves it, and Lock position lets the part be transformed and dragged.

use super::*;

const DARK: [f32; 4] = [0.25, 0.25, 0.25, 1.0];

/// A document whose upper layer has a white mask with a black patch at (8, 8) to (16, 16), the patch selected and the
/// mask targeted, with a grey background colour.
fn app(adjustment: bool, locks: &serde_json::Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    if adjustment {
        app.session.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    } else {
        app.session.execute("layer.new.layer", json!({})).unwrap();
        app.session.execute("layer.layerMask.revealAll", json!({})).unwrap();
    }
    app.session
        .edit("patch", |doc, active| {
            let mask = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
            mask.surface.fill_rect(photocraft_geom::Rect::new(8, 8, 16, 16), &[0.0]);
            Ok(())
        })
        .unwrap();
    app.session.execute("select.rect", json!({"x": 8, "y": 8, "width": 8, "height": 8})).unwrap();
    app.session.execute("layer.setProps", json!({"locks": locks})).unwrap();
    app.ui.mask_target = true;
    app.sync_views();
    // A targeted mask has colours of its own, so the grey is set once it is targeted.
    app.run("tools.setColors", json!({"background": "#808080"})).unwrap();
    app
}

/// The active layer's mask in `doc` at (`x`, 12), 0 to 255.
fn level(doc: &Document, x: i32) -> f32 {
    let mask = doc.layers.last().unwrap().mask.as_ref().unwrap();
    (mask.surface.sample_channel(x, 12, 0) * 255.0).round()
}

fn committed(app: &PhotocraftApp) -> &Document {
    &app.session.active().unwrap().doc
}

/// Opens the box, moves it 24 px right and returns the document the canvas shows.
fn open_and_move(app: &mut PhotocraftApp) -> Arc<Document> {
    let ctx = app.ctx().clone();
    begin(app, &ctx).unwrap();
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved(craft::behavior::kurbo::Vec2::new(24.0, 0.0)));
    follow_edits(app);
    crate::canvas::display_doc(app, 0).0
}

#[test]
fn the_box_over_a_mask_part_shows_and_leaves_the_background_colour() {
    for adjustment in [true, false] {
        let mut app = app(adjustment, &json!({}));
        let shown = open_and_move(&mut app);
        assert_eq!((level(&shown, 12), level(&shown, 4)), (128.0, 255.0), "preview, adjustment: {adjustment}");
        commit(&mut app);
        assert!(!app.ui.status_error, "{}", app.ui.status);
        let doc = committed(&app);
        assert_eq!((level(doc, 12), level(doc, 36), level(doc, 4)), (128.0, 0.0, 255.0), "commit, adjustment: {adjustment}");
    }
}

#[test]
fn a_background_colour_picked_while_the_box_is_open_shows_at_once() {
    for adjustment in [true, false] {
        let mut app = app(adjustment, &json!({}));
        open_and_move(&mut app);
        app.session.tools.background = DARK;
        follow_edits(&mut app);
        let (shown, _) = crate::canvas::display_doc(&mut app, 0);
        assert_eq!(level(&shown, 12), 64.0, "preview, adjustment: {adjustment}");
        commit(&mut app);
        assert_eq!(level(committed(&app), 12), 64.0, "commit, adjustment: {adjustment}");
    }
}

#[test]
fn lock_position_lets_the_box_open_over_a_mask_part_and_lock_all_does_not() {
    for adjustment in [true, false] {
        for (locks, opens) in [(json!({"position": true}), true), (json!({"all": true}), false)] {
            let mut app = app(adjustment, &locks);
            let ctx = app.ctx().clone();
            assert_eq!(begin(&mut app, &ctx).is_ok(), opens, "adjustment: {adjustment}, {locks}");
        }
    }
    // Without a selection Lock position still refuses an adjustment layer's mask.
    let mut app = app(true, &json!({"position": true}));
    app.session.execute("select.deselect", json!({})).unwrap();
    let ctx = app.ctx().clone();
    assert!(begin(&mut app, &ctx).is_err());
}

#[test]
fn lock_position_refuses_no_drag_of_a_mask_part() {
    for (locks, refused) in [(json!({}), false), (json!({"position": true}), false), (json!({"all": true}), true)] {
        let mut app = app(false, &locks);
        assert_eq!(crate::move_lock::pixels_locked(&app), refused, "\u{2318}-drag of a selection tool, {locks}");
        assert_eq!(crate::move_lock::blocked(&app, false), refused, "Move tool, {locks}");
        app.ui.mask_target = false;
        let pixels_refused = locks != json!({});
        assert_eq!(crate::move_lock::pixels_locked(&app), pixels_refused, "the layer's pixels, {locks}");
    }
}
