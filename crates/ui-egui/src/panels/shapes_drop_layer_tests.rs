//! #31955: a shape dropped on the canvas goes directly above the layer under the drop point, whatever layer is active.

use craft::keymap::Mods;
use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use super::{Act, PresetEvent, PresetKey, SHAPES, panel_act};
use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
    app.sync_views();
    app
}

fn made(reply: Value) -> LayerId {
    LayerId(reply["layer"].as_u64().unwrap())
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn order(app: &PhotocraftApp) -> Vec<LayerId> {
    app.session.active().unwrap().doc.layers.iter().map(|l| l.id).collect()
}

fn paint_corner(app: &mut PhotocraftApp, rect: Rect) -> LayerId {
    app.run("layer.new.layer", json!({})).unwrap();
    let id = active(app);
    app.session
        .edit("paint", |doc, _| {
            doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(rect, &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    id
}

fn place_at(app: &mut PhotocraftApp, at: [i32; 2]) -> LayerId {
    let steps = app.session.active().unwrap().history.past_len();
    let reply = app.run("shape.presets.place", json!({"preset": "Heart", "at": at})).unwrap();
    let id = made(reply);
    assert_eq!(active(app), id);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    id
}

#[test]
fn drop_on_shape_and_type_layers_places_above_hit_layer_with_pixel_active() {
    let mut app = app();
    let background = active(&app);
    let shape = made(app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000"})).unwrap());
    let text = made(app.run("type.create", json!({"text": "MMM", "x": 80, "y": 50, "size": 30})).unwrap());
    let pixels = paint_corner(&mut app, Rect::from_xywh(0, 90, 20, 20));
    assert_eq!(order(&app), [background, shape, text, pixels]);
    assert_eq!(active(&app), pixels);

    let above_shape = place_at(&mut app, [25, 25]);
    assert_eq!(order(&app), [background, shape, above_shape, text, pixels]);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(order(&app), [background, shape, text, pixels]);
    assert_eq!(active(&app), pixels);

    let above_text = place_at(&mut app, [95, 40]);
    assert_eq!(order(&app), [background, shape, text, above_text, pixels]);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(order(&app), [background, shape, text, pixels]);
    assert_eq!(active(&app), pixels);
}

#[test]
fn drop_on_background_and_locked_pixel_layers_places_directly_above_target() {
    let mut app = app();
    let background = active(&app);
    let locked = paint_corner(&mut app, Rect::from_xywh(10, 10, 30, 30));
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let top_pixels = paint_corner(&mut app, Rect::from_xywh(120, 80, 30, 30));
    assert_eq!(order(&app), [background, locked, top_pixels]);
    assert_eq!(active(&app), top_pixels);

    let above_bg = place_at(&mut app, [80, 60]);
    assert_eq!(order(&app), [background, above_bg, locked, top_pixels]);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(order(&app), [background, locked, top_pixels]);
    assert_eq!(active(&app), top_pixels);

    let above_locked = place_at(&mut app, [25, 25]);
    assert_eq!(order(&app), [background, locked, above_locked, top_pixels]);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(order(&app), [background, locked, top_pixels]);
    assert_eq!(active(&app), top_pixels);
}

#[test]
fn place_without_at_keeps_active_layer_placement_and_rejects_bad_at() {
    let mut app = app();
    let background = active(&app);
    let shape = made(app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000"})).unwrap());
    let top_pixels = paint_corner(&mut app, Rect::from_xywh(120, 80, 30, 30));
    assert_eq!(active(&app), top_pixels);

    let placed = made(app.run("shape.presets.place", json!({"preset": "Heart"})).unwrap());
    assert_eq!(order(&app), [background, shape, top_pixels, placed]);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(order(&app), [background, shape, top_pixels]);

    assert!(app.session.execute("shape.presets.place", json!({"preset": "Heart", "at": [10.5, 20]})).is_err());
    assert_eq!(order(&app), [background, shape, top_pixels]);
}

#[test]
fn panel_drop_uses_hit_layer_in_one_step() {
    let mut app = app();
    app.session.prefs.edit(|prefs| prefs.tools.overscroll = true);
    crate::canvas::testing::frame(&mut app);
    {
        let view = &mut app.ui.views[0];
        (view.zoom, view.center) = (1.0, [80.0, 60.0]);
        view.clear_pending();
    }
    crate::canvas::testing::frame(&mut app);

    let background = active(&app);
    let shape = made(app.run("shape.create", json!({"kind": "rect", "rect": [60, 40, 40, 40], "fill": "#ff0000"})).unwrap());
    let pixels = paint_corner(&mut app, Rect::from_xywh(0, 0, 20, 20));
    assert_eq!(order(&app), [background, shape, pixels]);
    assert_eq!(active(&app), pixels);

    let drop = super::canvas_drop_rect(&app).center();
    let Some(Act::Run(cmd, params)) = panel_act(&app, SHAPES, &PresetEvent::drop_at(PresetKey::Item("Heart".into()), drop, Mods::default())) else {
        panic!("canvas drop runs shape.presets.place");
    };
    assert_eq!(cmd, "shape.presets.place");
    assert_eq!(params["at"], json!([80, 60]));

    let steps = app.session.active().unwrap().history.past_len();
    let dropped = made(app.run(&cmd, params).unwrap());
    assert_eq!(order(&app), [background, shape, dropped, pixels]);
    assert_eq!(active(&app), dropped);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Make Shape from Path"));

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(order(&app), [background, shape, pixels]);
    assert_eq!(active(&app), pixels);
}

#[test]
fn drop_on_base_with_clipped_layer_above_keeps_active_placement() {
    let mut app = app();
    let base = paint_corner(&mut app, Rect::from_xywh(10, 10, 40, 40));
    let clipped = paint_corner(&mut app, Rect::from_xywh(10, 10, 10, 10));
    app.run("layer.createClippingMask", json!({})).unwrap();
    let top_active = paint_corner(&mut app, Rect::from_xywh(120, 80, 30, 30));
    assert_eq!(active(&app), top_active);

    // The drop hits the base outside the clipped layer's pixels; above the base the shape would be clipped.
    let placed = place_at(&mut app, [40, 40]);
    assert_eq!(order(&app).last().copied(), Some(placed));
    let doc = &app.session.active().unwrap().doc;
    assert!(!doc.layer(placed).unwrap().clipped);
    assert!(doc.layer(clipped).unwrap().clipped);
    assert!(order(&app).contains(&base));
}

#[test]
fn drop_under_an_adjustment_layer_keeps_active_placement() {
    let mut app = app();
    let background = active(&app);
    let shape = made(app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000"})).unwrap());
    let adjustment = made(app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap());
    let pixels = paint_corner(&mut app, Rect::from_xywh(120, 80, 30, 30));
    assert_eq!(order(&app), [background, shape, adjustment, pixels]);

    // The adjustment stops the hit search: neither above it nor above the shape, but above the active layer.
    let placed = place_at(&mut app, [25, 25]);
    assert_eq!(order(&app), [background, shape, adjustment, pixels, placed]);
}

#[test]
fn shape_create_rejects_a_malformed_or_unknown_above() {
    let mut app = app();
    let top = paint_corner(&mut app, Rect::from_xywh(10, 10, 40, 40));
    let before = order(&app);
    for above in [json!("5"), json!(1.5), json!(-1), json!(true), json!(999_999)] {
        assert!(app.session.execute("shape.create", json!({"kind": "rect", "rect": [0, 0, 10, 10], "above": above})).is_err(), "{above}");
        assert_eq!(order(&app), before);
    }
    let placed = made(app.session.execute("shape.create", json!({"kind": "rect", "rect": [0, 0, 10, 10], "above": top.0})).unwrap());
    assert_eq!(order(&app).last().copied(), Some(placed));
}

#[test]
fn drop_on_clipped_layer_or_locked_group_child_keeps_active_placement() {
    let mut app = app();
    let background = active(&app);
    let _base = paint_corner(&mut app, Rect::from_xywh(10, 10, 40, 40));
    let _clipped_low = paint_corner(&mut app, Rect::from_xywh(10, 10, 40, 40));
    app.run("layer.createClippingMask", json!({})).unwrap();
    let clipped_high = paint_corner(&mut app, Rect::from_xywh(30, 30, 20, 20));
    app.run("layer.createClippingMask", json!({})).unwrap();
    let top_active = paint_corner(&mut app, Rect::from_xywh(120, 80, 30, 30));

    // Create the locked group above background (below top_active) so top_active stays an unlocked root layer.
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    let _locked_child = paint_corner(&mut app, Rect::from_xywh(80, 10, 40, 40));
    app.run("layer.groupLayers", json!({})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();

    app.run("layer.select", json!({"layer": top_active.0})).unwrap();
    assert_eq!(active(&app), top_active);

    // Drop on the lower clipped layer keeps active-layer placement (unclipped above top_active).
    let on_clipped = place_at(&mut app, [15, 15]);
    assert_eq!(order(&app).last().copied(), Some(on_clipped));
    assert!(!app.session.active().unwrap().doc.layer(on_clipped).unwrap().clipped);
    assert!(app.session.active().unwrap().doc.layer(clipped_high).unwrap().clipped);
    app.run("edit.undo", json!({})).unwrap();

    // Drop on the child inside the locked group keeps active-layer placement and stays editable.
    app.run("layer.select", json!({"layer": top_active.0})).unwrap();
    let on_locked_group = place_at(&mut app, [95, 25]);
    assert_eq!(order(&app).last().copied(), Some(on_locked_group));
    assert!(!app.session.active().unwrap().doc.effective_locks(on_locked_group).all);
    app.run("shape.edit", json!({"fill": "#00ff00"})).unwrap();
}
