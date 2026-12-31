//! A tiled smart object's copies follow the box over the whole canvas while it is dragged, as the commit draws them.

use photocraft_color::BlendMode;
use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use super::in_place_preview_tests::{add, compare, document, pixels};
use super::several_preview_stack_order_tests::{document_at, move_box, open_box, preview_points};
use crate::PhotocraftApp;
use crate::tools::transform_tool::styled_composite;

/// A 40 × 40 blue object with a red band across, mirrored down, under a layer in `above`.
fn tiled(above: BlendMode) -> Box<PhotocraftApp> {
    let mut app = document();
    let id = add(&mut app, pixels("object", Rect::new(60, 50, 100, 90), [0.3, 0.4, 1.0, 1.0]));
    let band = add(&mut app, pixels("band", Rect::new(60, 50, 100, 62), [1.0, 0.3, 0.3, 1.0]));
    app.session.execute("layer.select", json!({ "layers": [id.0, band.0] })).unwrap();
    let id = LayerId(app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap());
    app.session.execute("layer.smartObjects.setTiling", json!({"down": "mirror"})).unwrap();
    let mut over = pixels("over", Rect::new(20, 20, 60, 140), [0.5, 0.9, 0.4, 1.0]);
    over.blend = above;
    add(&mut app, over);
    app.session.execute("layer.select", json!({ "layer": id.0 })).unwrap();
    app
}

/// Copies fill the canvas around the box of a group that holds the object, and of the object with another layer.
#[test]
fn copies_follow_the_box_of_a_group_and_of_several_layers() {
    for grouped in [true, false] {
        for turned in [false, true] {
            for zoom in [1.0, 0.5] {
                let mut app = tiled(BlendMode::Normal);
                let id = app.session.active().unwrap().active_layer.unwrap();
                // Inside the object, so the box over both stays on it.
                let dot = add(&mut app, pixels("dot", Rect::new(70, 66, 86, 82), [0.2, 0.9, 0.3, 1.0]));
                app.session.execute("layer.select", json!({ "layers": [id.0, dot.0] })).unwrap();
                if grouped {
                    app.session.execute("layer.groupLayers", json!({})).unwrap();
                }
                open_box(&mut app);
                let t = app.ui.transform.as_mut().unwrap();
                assert!(t.session.rect().width() <= 41.0, "the box is on the object, not on its copies");
                if turned {
                    t.edit_box(|b| *b = b.turned_about_pivot(0.4));
                }
                move_box(&mut app, 33.0, 21.0);
                assert!(styled_composite(&app, zoom).is_some(), "composited in its place");
                compare(&mut app, zoom);
            }
        }
    }
}

/// With contents that can't be read any more nothing moves, as the commit is refused; the copies don't vanish either.
#[test]
fn an_unreadable_object_and_what_moves_with_it_stay_where_they_are() {
    let mut app = tiled(BlendMode::Normal);
    let id = app.session.active().unwrap().active_layer.unwrap();
    let dot = add(&mut app, pixels("dot", Rect::new(70, 66, 86, 82), [0.2, 0.9, 0.3, 1.0]));
    super::in_place_preview_tests::edit(&mut app, id, |l| {
        let photocraft_doc::LayerContent::Smart(sm) = &mut l.content else { panic!("not a smart object") };
        sm.source = photocraft_doc::SmartSource::Linked { path: "/no/such/file.png".into() };
    });
    app.session.execute("layer.select", json!({ "layers": [id.0, dot.0] })).unwrap();
    open_box(&mut app);
    move_box(&mut app, 33.0, 21.0);
    // Inside areas of one colour of the first tile, its copies, the dot and the layer above.
    let points = [(64, 56), (64, 70), (78, 74), (144, 56), (144, 74), (184, 120), (30, 100)];
    for ((x, y), shown) in points.into_iter().zip(preview_points(&app, 1.0, &points)) {
        let there = document_at(&app, x, y);
        assert!(shown.iter().zip(there).all(|(a, b)| a.abs_diff(b) <= 2), "at {x},{y}: {shown:?} for {there:?}");
    }
}

#[test]
fn the_copies_follow_the_box_as_the_commit_draws_them() {
    for above in [BlendMode::Normal, BlendMode::Multiply] {
        for turned in [false, true] {
            for zoom in [1.0, 0.5] {
                let mut app = tiled(above);
                open_box(&mut app);
                let t = app.ui.transform.as_mut().unwrap();
                assert!(t.session.rect().width() <= 40.0, "the box is on the object, not on its copies");
                if turned {
                    t.edit_box(|b| *b = b.turned_about_pivot(0.4));
                }
                move_box(&mut app, 33.0, 21.0);
                assert!(styled_composite(&app, zoom).is_some(), "composited in its place");
                compare(&mut app, zoom);
            }
        }
    }
}
