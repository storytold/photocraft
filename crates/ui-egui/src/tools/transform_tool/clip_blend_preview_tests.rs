//! #27073: a clipping group being transformed shows its real blend modes. Each case compares what the
//! open box shows with the document after the commit.

use photocraft_color::BlendMode;
use photocraft_doc::{Adjustment, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use super::in_place_preview_tests::{add, compare, document, edit, pixels};
use super::several_preview_stack_order_tests::{document_at, move_box, open_box, preview_points};
use crate::PhotocraftApp;
use crate::tools::transform_tool::follow_edits;

const MODES: [BlendMode; 3] = [BlendMode::Multiply, BlendMode::Screen, BlendMode::Difference];

/// Which layer of the clipping group the box moves.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Moving {
    Base,
    Clipped,
}

/// A base over a part of the document's orange square, and a layer clipped to it that reaches past it.
fn base_and_clipped() -> [Layer; 2] {
    let base = pixels("base", Rect::new(20, 30, 100, 110), [0.5, 0.7, 0.9, 1.0]);
    let mut clipped = pixels("clipped", Rect::new(50, 20, 80, 80), [0.8, 0.3, 0.4, 1.0]);
    clipped.clipped = true;
    [base, clipped]
}

/// Adds `layers` as one group in `blend`, or on their own, and selects the one named for `moving`.
fn with_layers(layers: Vec<Layer>, moving: Moving, group: Option<BlendMode>) -> (Box<PhotocraftApp>, LayerId) {
    let name = if moving == Moving::Base { "base" } else { "clipped" };
    let id = layers.iter().find(|l| l.name == name).unwrap().id;
    let mut app = document();
    match group {
        Some(blend) => {
            let mut g = Layer::group("group", layers);
            g.blend = blend;
            add(&mut app, g);
        }
        None => {
            for l in layers {
                add(&mut app, l);
            }
        }
    }
    app.session.execute("layer.select", json!({ "layer": id.0 })).unwrap();
    (app, id)
}

fn previews_as_committed(layers: Vec<Layer>, moving: Moving, group: Option<BlendMode>, zoom: f32) {
    let (mut app, _) = with_layers(layers, moving, group);
    open_box(&mut app);
    move_box(&mut app, 32.0, 20.0);
    compare(&mut app, zoom);
}

#[test]
fn a_blended_clipped_layer_previews_as_committed() {
    for blend in MODES {
        for zoom in [1.0, 0.5] {
            let [base, mut clipped] = base_and_clipped();
            clipped.blend = blend;
            previews_as_committed(vec![base, clipped], Moving::Clipped, None, zoom);
        }
    }
}

/// The base's mode shows whichever of the two moves: the clipped layer is part of what it blends.
#[test]
fn a_blended_base_previews_as_committed() {
    for blend in MODES {
        for moving in [Moving::Base, Moving::Clipped] {
            let [mut base, clipped] = base_and_clipped();
            base.blend = blend;
            previews_as_committed(vec![base, clipped], moving, None, 1.0);
        }
    }
}

fn overlay() -> photocraft_doc::Effect {
    photocraft_doc::Effect::ColorOverlay { common: photocraft_doc::FxCommon::new(BlendMode::Normal, 0.5), color: photocraft_color::Color::rgb(0.9, 0.6, 0.1) }
}

#[test]
fn opacity_effects_and_groups_keep_the_blend() {
    for moving in [Moving::Base, Moving::Clipped] {
        for group in [None, Some(BlendMode::Normal), Some(BlendMode::PassThrough)] {
            for styled in [false, true] {
                let mut layers = base_and_clipped();
                let l = &mut layers[usize::from(moving == Moving::Clipped)];
                (l.blend, l.opacity) = (BlendMode::Multiply, 0.6);
                if styled {
                    l.effects.items = vec![overlay()];
                    l.effects.enabled = true;
                }
                previews_as_committed(layers.into(), moving, group, 1.0);
            }
        }
    }
}

/// An adjustment over the group applies to the blended result once, and a clipped layer above the moving
/// one blends with it.
#[test]
fn layers_above_the_moving_one_apply_to_the_blend() {
    let [base, mut clipped] = base_and_clipped();
    clipped.blend = BlendMode::Multiply;
    let mut shade = pixels("shade", Rect::new(0, 60, 200, 100), [0.6, 0.6, 0.9, 1.0]);
    (shade.blend, shade.clipped) = (BlendMode::Screen, true);
    let invert = Layer::new("invert", LayerContent::Adjustment(Adjustment::Invert));
    previews_as_committed(vec![base, clipped, shade, invert], Moving::Clipped, None, 1.0);
}

/// Clipped layers that blend one by one meet the layers under the group, not only the moving base.
#[test]
fn layers_clipped_to_a_moving_base_that_blend_one_by_one_preview_as_committed() {
    let [mut base, mut clipped] = base_and_clipped();
    base.advanced.blend_clipped = false;
    base.opacity = 0.5;
    clipped.blend = BlendMode::Multiply;
    previews_as_committed(vec![base, clipped], Moving::Base, None, 1.0);
}

/// The selected part of a clipped layer blends too, with the part that stays.
#[test]
fn a_selected_part_of_a_blended_clipped_layer_previews_as_committed() {
    let [base, mut clipped] = base_and_clipped();
    clipped.blend = BlendMode::Multiply;
    let (mut app, _) = with_layers(vec![base, clipped], Moving::Clipped, None);
    app.session.execute("select.rect", json!({"x": 40, "y": 10, "width": 50, "height": 40})).unwrap();
    open_box(&mut app);
    move_box(&mut app, 12.0, 60.0);
    compare(&mut app, 1.0);
}

/// A mode set while the box is open shows from then on, and so does Normal set again.
#[test]
fn a_blend_mode_set_in_the_group_under_the_box_shows() {
    for moving in [Moving::Base, Moving::Clipped] {
        for back in [false, true] {
            let (mut app, id) = with_layers(base_and_clipped().into(), moving, None);
            open_box(&mut app);
            move_box(&mut app, 32.0, 20.0);
            edit(&mut app, id, |l| l.blend = BlendMode::Difference);
            follow_edits(&mut app);
            if back {
                edit(&mut app, id, |l| l.blend = BlendMode::Normal);
                follow_edits(&mut app);
            }
            compare(&mut app, 1.0);
        }
    }
}

/// Over nothing, a see-through base can't take a changed colour without a little more alpha: the moving layer
/// shows its blended colour all the same, instead of only after the commit.
#[test]
fn a_blended_layer_clipped_to_a_see_through_base_over_nothing_shows() {
    let [mut base, mut clipped] = base_and_clipped();
    base.opacity = 0.5;
    clipped.blend = BlendMode::Multiply;
    let (mut app, _) = with_layers(vec![base, clipped], Moving::Clipped, None);
    app.session
        .edit("clear", |doc, _| {
            doc.layers.iter_mut().filter(|l| !l.clipped && l.name != "base").for_each(|l| l.visible = false);
            Ok(())
        })
        .unwrap();
    open_box(&mut app);
    // From 50..80 to 65..95 across: (90, 60) is newly covered, (30, 60) stays bare base.
    move_box(&mut app, 15.0, 0.0);
    let points = [(90, 60), (30, 60)];
    let shown = preview_points(&app, 1.0, &points);
    super::super::commit(&mut app);
    let [moved, bare] = points.map(|(x, y)| document_at(&app, x, y));
    assert_eq!(shown[1], bare, "the base alone is as committed");
    let off = |a: [u8; 4], b: [u8; 4]| (0..3).map(|i| u32::from(a[i].abs_diff(b[i]))).sum::<u32>();
    assert!(off(shown[0], moved) * 2 < off(bare, moved), "closer to the committed {moved:?} than to the bare base {bare:?}: {:?}", shown[0]);
}

/// The clipping group in a group at half opacity, its `moving` layer a smart object in `blend`.
fn smart_object_in_a_half_opaque_group(moving: Moving, blend: BlendMode) -> (Box<PhotocraftApp>, LayerId) {
    let (mut app, _) = with_layers(base_and_clipped().into(), moving, Some(BlendMode::PassThrough));
    let group = app.session.active().unwrap().doc.layers.last().unwrap().id;
    edit(&mut app, group, |l| l.opacity = 0.5);
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    edit(&mut app, id, |l| l.blend = blend);
    (app, id)
}

/// A flattened layer's texels leave the opacity of the groups around it to the composite, also when the mode is
/// set while the box is open.
#[test]
fn a_smart_object_in_a_half_opaque_group_takes_its_opacity_once() {
    for moving in [Moving::Base, Moving::Clipped] {
        for late in [false, true] {
            let first = if late { BlendMode::Normal } else { BlendMode::Multiply };
            let (mut app, id) = smart_object_in_a_half_opaque_group(moving, first);
            open_box(&mut app);
            move_box(&mut app, 32.0, 20.0);
            if late {
                edit(&mut app, id, |l| l.blend = BlendMode::Multiply);
                follow_edits(&mut app);
            }
            compare(&mut app, 1.0);
        }
    }
}

/// So do the texels Warp reads for a stored warp.
#[test]
fn a_stored_warp_in_a_half_opaque_group_takes_its_opacity_once() {
    let (mut app, _) = smart_object_in_a_half_opaque_group(Moving::Clipped, BlendMode::Multiply);
    app.session.execute("layer.smartObjects.warp", json!({"style": "cylinder", "values": [50, 80, 80, 50, 0.5, 0.5, 0.85], "rect": [50, 20, 80, 80]})).unwrap();
    open_box(&mut app);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.transform.warp", json!({})).unwrap();
    let (texels, _) = app.transform_preview.as_ref().unwrap().textures.level_image(0).expect("the texels");
    assert_eq!(texels.pixels.iter().map(|p| p.a()).max(), Some(255));
}
