//! Free Transform keeps a clipping group clipped while the box is open (#6700), through the real
//! session: the clipping mask made by its command, the box opened on either layer and moved, and
//! the composite the canvas draws for the moving layer.

use std::sync::Arc;

use egui::ColorImage;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use craft::imaging::ui::transform_preview::StylePlan;

/// A 200 × 160 document: a 40 × 40 red base at (60, 60) and, clipped to it, a layer of blue over
/// `clip` (x, y, width, height). Returns the base's and the clipped layer's ids.
fn app(clip: [u32; 4]) -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160, "mode": "rgb", "depth": 8})).unwrap();
    let fill = |app: &mut PhotocraftApp, name: &str, [x, y, w, h]: [u32; 4], color: &str| {
        app.run("layer.new.layer", json!({ "name": name })).unwrap();
        app.run("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
        app.run("edit.fill", json!({ "color": color })).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        active(app)
    };
    let base = fill(&mut app, "base", [60, 60, 40, 40], "#ff0000");
    let clipped = fill(&mut app, "clipped", clip, "#0000ff");
    app.run("layer.createClippingMask", json!({})).unwrap();
    assert!(app.session.active().unwrap().doc.layer(clipped).unwrap().clipped, "the clipping mask is made");
    app.sync_views();
    (app, base, clipped)
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn begin_on(app: &mut PhotocraftApp, id: LayerId) {
    app.run("layer.select", json!({ "layer": id.0 })).unwrap();
    // A fill made from a selection can start with its mask targeted.
    app.run("channel.target.composite", json!({})).unwrap();
    let ctx = app.ctx().clone();
    crate::transform_tool::begin(app, &ctx).unwrap();
    assert!(app.ui.transform.as_ref().unwrap().target.is_none(), "the box moves the whole layer");
}

/// Move the box by `(dx, dy)`.
fn shift(app: &mut PhotocraftApp, dx: f64, dy: f64) {
    app.ui.transform.as_mut().unwrap().edit_box(|b| {
        for p in &mut b.quad {
            p.x += dx;
            p.y += dy;
        }
    });
}

/// What the box draws for the moving layer.
fn composite(app: &PhotocraftApp) -> (ColorImage, StylePlan) {
    crate::transform_tool::styled_composite(app, 1.0).expect("the moving layer is composited with its clipping group")
}

/// The composite at a document point, as unmultiplied `[r, g, b, a]` in 0..=1.
fn at(c: &(ColorImage, StylePlan), x: f64, y: f64) -> [f32; 4] {
    let (image, plan) = c;
    let px = (x * plan.scale).floor() as i32 - plan.shown.x0;
    let py = (y * plan.scale).floor() as i32 - plan.shown.y0;
    if px < 0 || py < 0 || px as usize >= image.size[0] || py as usize >= image.size[1] {
        return [0.0; 4];
    }
    image.pixels[py as usize * image.size[0] + px as usize].to_srgba_unmultiplied().map(|v| f32::from(v) / 255.0)
}

fn is_blue(p: [f32; 4]) -> bool {
    p[3] > 0.99 && p[2] > 0.95 && p[0] < 0.05
}

fn is_red(p: [f32; 4]) -> bool {
    p[3] > 0.99 && p[0] > 0.95 && p[2] < 0.05
}

/// The document under the box at a point, as unmultiplied `[r, g, b, a]`.
fn under(app: &PhotocraftApp, x: i32, y: i32) -> [f32; 4] {
    let doc = &app.transform_preview.as_ref().unwrap().doc;
    photocraft_compose::render(doc, photocraft_geom::Rect::new(x, y, x + 1, y + 1)).px[0]
}

/// Moving the clipping base: the clipped layer stays where it is and shows through the base where
/// the box has taken it, as the commit leaves it.
#[test]
fn a_moving_base_keeps_showing_the_layer_clipped_to_it() {
    // The clipped layer covers the canvas: only the base decides where it shows.
    let (mut app, base, _) = app([0, 0, 200, 160]);
    begin_on(&mut app, base);
    shift(&mut app, 50.0, 0.0);
    let c = composite(&app);
    assert!(is_blue(at(&c, 130.0, 80.0)), "inside the moved base: {:?}", at(&c, 130.0, 80.0));
    assert_eq!(at(&c, 70.0, 80.0)[3], 0.0, "where the base was, nothing is drawn over the box");
    // The clipped layer is drawn with the base, not also under the box, clipped to nothing.
    assert!(!is_blue(under(&app, 130, 80)), "{:?}", under(&app, 130, 80));
    crate::transform_tool::commit(&mut app);
    assert!(app.ui.transform.is_none(), "committed");
    let doc = &app.session.active().unwrap().doc;
    let done = |x, y| photocraft_compose::render(doc, photocraft_geom::Rect::new(x, y, x + 1, y + 1)).px[0];
    assert!(is_blue(done(130, 80)) && !is_blue(done(70, 80)), "the preview showed what the commit leaves");
}

/// View › Show Active Layer Only hides the layers clipped to the moving base, with the box opened or the view turned
/// on or off under it.
#[test]
fn a_moving_base_does_not_carry_the_clipped_layer_the_view_hides() {
    let (mut app, base, _) = app([0, 0, 200, 160]);
    app.run("layer.select", json!({ "layer": base.0 })).unwrap();
    app.run("view.showActiveLayerOnly", json!({"on": true})).unwrap();
    begin_on(&mut app, base);
    shift(&mut app, 50.0, 0.0);
    let c = composite(&app);
    assert!(is_red(at(&c, 130.0, 80.0)) && !is_blue(at(&c, 130.0, 80.0)), "the view hides the clipped layer: {:?}", at(&c, 130.0, 80.0));
    app.run("view.showActiveLayerOnly", json!({"on": false})).unwrap();
    assert!(is_blue(at(&composite(&app), 130.0, 80.0)), "the view is off: the clipped layer shows through the base again");
    app.run("view.showActiveLayerOnly", json!({"on": true})).unwrap();
    assert!(!is_blue(at(&composite(&app), 130.0, 80.0)), "the view is on again");
}

/// The clipped layer moves over the base's edge: only the part over the base shows.
#[test]
fn a_moving_clipped_layer_shows_only_through_its_base() {
    let (mut app, base, clipped) = app([20, 20, 30, 30]);
    begin_on(&mut app, clipped);
    // Now over 50..80 × 50..80: the base starts at 60.
    shift(&mut app, 30.0, 30.0);
    let c = composite(&app);
    assert!(is_blue(at(&c, 70.0, 70.0)), "over the base: {:?}", at(&c, 70.0, 70.0));
    assert_eq!(at(&c, 55.0, 70.0)[3], 0.0, "past the base's edge");
    assert_eq!(at(&c, 70.0, 55.0)[3], 0.0, "past the base's edge");
    // The base itself stays in the document under the box.
    assert!(is_red(under(&app, 90, 90)), "{:?}", under(&app, 90, 90));
    // Hiding the base while the box is open hides what is clipped to it.
    app.session
        .edit("hide", |doc, _| {
            doc.layer_mut(base).unwrap().visible = false;
            Ok(())
        })
        .unwrap();
    crate::transform_tool::follow_edits(&mut app);
    assert_eq!(at(&composite(&app), 70.0, 70.0)[3], 0.0, "the hidden base hides its clipped layer");
}

/// The colour the Navigator paints over its picture at the document point `(x, y)`: the texel of the top mesh drawn
/// there, read from the textures it uploaded, or clear.
fn navigator_at(shapes: &[egui::Shape], textures: &[(egui::TextureId, Arc<ColorImage>)], x: f32, y: f32) -> egui::Color32 {
    let p = egui::pos2(x, y);
    let mut shown = egui::Color32::TRANSPARENT;
    for shape in shapes {
        let egui::Shape::Mesh(mesh) = shape else { continue };
        let Some((_, image)) = textures.iter().rev().find(|(id, _)| *id == mesh.texture_id) else { continue };
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[triangle[i] as usize]);
            let area = |u: egui::Pos2, v: egui::Pos2, w: egui::Pos2| (v - u).x * (w - u).y - (v - u).y * (w - u).x;
            let whole = area(a.pos, b.pos, c.pos);
            let weights = [area(p, b.pos, c.pos) / whole, area(a.pos, p, c.pos) / whole, area(a.pos, b.pos, p) / whole];
            if weights.iter().any(|w| !(0.0..=1.0).contains(w)) {
                continue;
            }
            let uv = a.uv.to_vec2() * weights[0] + b.uv.to_vec2() * weights[1] + c.uv.to_vec2() * weights[2];
            let [width, height] = image.size;
            let tx = ((uv.x * width as f32) as usize).min(width - 1);
            let ty = ((uv.y * height as f32) as usize).min(height - 1);
            let texel = image.pixels[ty * width + tx];
            if texel.a() > 0 {
                shown = texel;
            }
        }
    }
    shown
}

/// #17186: the Navigator draws a clipping group clipped, as the canvas does: a moving clipped layer only through its
/// base, and a moving base with the layer clipped to it.
#[test]
fn the_navigator_keeps_the_clipping_group_clipped() {
    for moving_base in [false, true] {
        // The clipped layer covers the canvas: only the base decides where it shows.
        let (mut app, base, clipped) = app([0, 0, 200, 160]);
        begin_on(&mut app, if moving_base { base } else { clipped });
        shift(&mut app, if moving_base { 50.0 } else { 10.0 }, 0.0);
        let ctx = app.ctx().clone();
        // A view of one point per document pixel, at the origin.
        let view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 160.0));
        let shapes = crate::transform_tool::navigator_shapes(&app, &ctx, view);
        let mut delta = ctx.tex_manager().write().take_delta();
        let textures: Vec<_> = delta
            .set
            .iter()
            .flat_map(|(id, changes)| {
                changes.iter().map(move |change| {
                    let egui::ImageData::Color(image) = &change.image;
                    (*id, image.clone())
                })
            })
            .collect();
        delta.clear();
        let blue = egui::Color32::from_rgb(0, 0, 255);
        let (inside, outside) = if moving_base { (130.0, 70.0) } else { (80.0, 40.0) };
        assert_eq!(navigator_at(&shapes, &textures, inside, 80.0), blue, "through the base (moving base: {moving_base})");
        assert_eq!(navigator_at(&shapes, &textures, outside, 80.0).a(), 0, "nothing past the base (moving base: {moving_base})");
    }
}

/// A layer outside any clipping group still draws its bare pixels.
#[test]
fn a_layer_in_no_clipping_group_draws_its_pixels() {
    let (mut app, _, clipped) = app([20, 20, 30, 30]);
    app.run("layer.releaseClippingMask", json!({})).unwrap();
    assert!(!app.session.active().unwrap().doc.layer(clipped).unwrap().clipped);
    begin_on(&mut app, clipped);
    assert!(crate::transform_tool::styled_composite(&app, 1.0).is_none());
}

/// Releasing the clipping mask while the box is open shows the moving layer whole, as opening the
/// box after the release does; making it again clips it again.
#[test]
fn releasing_the_clipping_mask_under_the_box_shows_the_layer_whole() {
    let (mut app, _, clipped) = app([20, 20, 30, 30]);
    begin_on(&mut app, clipped);
    shift(&mut app, 30.0, 30.0);
    assert_eq!(at(&composite(&app), 55.0, 70.0)[3], 0.0, "clipped past the base's edge");
    app.run("layer.releaseClippingMask", json!({})).unwrap();
    assert!(app.ui.transform.is_some(), "the box stays open");
    crate::transform_tool::follow_edits(&mut app);
    // Nothing clips it now: no composite, so the box draws the layer's own texels, whole and opaque.
    assert!(crate::transform_tool::styled_composite(&app, 1.0).is_none(), "the released layer is no longer composited");
    let pv = app.transform_preview.as_ref().unwrap();
    assert!(pv.opacity > 0.99, "drawn at the layer's opacity: {}", pv.opacity);
    let (texels, _) = pv.textures.level_image(0).expect("the moving layer's texels");
    let whole = texels.pixels.iter().filter(|c| c.a() == 255 && c.b() == 255 && c.r() == 0 && c.g() == 0).count();
    assert!(whole >= 30 * 30, "the layer's texels are all there, not cut to its old base: {whole}");
    app.run("layer.createClippingMask", json!({})).unwrap();
    crate::transform_tool::follow_edits(&mut app);
    assert_eq!(at(&composite(&app), 55.0, 70.0)[3], 0.0, "clipped again");
}

/// A layer clipped while the box is open on it shows only through its base.
#[test]
fn clipping_the_layer_under_the_box_clips_its_preview() {
    let (mut app, _, clipped) = app([20, 20, 30, 30]);
    app.run("layer.releaseClippingMask", json!({})).unwrap();
    begin_on(&mut app, clipped);
    shift(&mut app, 30.0, 30.0);
    assert!(crate::transform_tool::styled_composite(&app, 1.0).is_none(), "no group yet: the bare pixels");
    app.run("layer.createClippingMask", json!({})).unwrap();
    assert!(app.ui.transform.is_some(), "the box stays open");
    crate::transform_tool::follow_edits(&mut app);
    let c = composite(&app);
    assert!(is_blue(at(&c, 70.0, 70.0)), "over the base: {:?}", at(&c, 70.0, 70.0));
    assert_eq!(at(&c, 55.0, 70.0)[3], 0.0, "past the base's edge");
}

/// A clipped adjustment layer keeps its mask while its base moves: it changes the base only where
/// the mask reveals it, as after the commit.
#[test]
fn a_masked_adjustment_clipped_to_a_moving_base_keeps_its_mask() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160, "mode": "rgb", "depth": 8})).unwrap();
    app.run("layer.new.layer", json!({ "name": "base" })).unwrap();
    app.run("select.rect", json!({"x": 60, "y": 60, "width": 40, "height": 40})).unwrap();
    app.run("edit.fill", json!({ "color": "#ff0000" })).unwrap();
    let base = active(&app);
    // The mask reveals the left of the canvas only: the base's left half.
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 80, "height": 160})).unwrap();
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    app.run("layer.createClippingMask", json!({})).unwrap();
    let invert = active(&app);
    let doc = &app.session.active().unwrap().doc;
    assert!(doc.layer(invert).unwrap().clipped && doc.layer(invert).unwrap().mask.is_some(), "a masked adjustment, clipped");
    app.sync_views();
    begin_on(&mut app, base);
    let c = composite(&app);
    let cyan = |p: [f32; 4]| p[3] > 0.99 && p[0] < 0.05 && p[1] > 0.95 && p[2] > 0.95;
    assert!(cyan(at(&c, 70.0, 80.0)), "inverted where the mask reveals: {:?}", at(&c, 70.0, 80.0));
    assert!(is_red(at(&c, 90.0, 80.0)), "untouched where the mask hides: {:?}", at(&c, 90.0, 80.0));
}

/// A layer clipped to an adjustment layer shows wherever the adjustment's masks let it, as after the
/// commit: an adjustment has no pixels of its own to cut it to.
#[test]
fn a_moving_layer_clipped_to_an_adjustment_stays_visible() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160, "mode": "rgb", "depth": 8})).unwrap();
    app.run("layer.new.layer", json!({ "name": "base" })).unwrap();
    app.run("select.rect", json!({"x": 60, "y": 60, "width": 40, "height": 40})).unwrap();
    app.run("edit.fill", json!({ "color": "#ff0000" })).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    app.run("layer.new.layer", json!({ "name": "clipped" })).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 20, "width": 30, "height": 30})).unwrap();
    app.run("edit.fill", json!({ "color": "#0000ff" })).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.createClippingMask", json!({})).unwrap();
    let clipped = active(&app);
    assert!(app.session.active().unwrap().doc.layer(clipped).unwrap().clipped, "the clipping mask is made");
    app.sync_views();
    begin_on(&mut app, clipped);
    shift(&mut app, 50.0, 50.0);
    let c = composite(&app);
    assert!(is_blue(at(&c, 85.0, 85.0)), "over the adjustment: {:?}", at(&c, 85.0, 85.0));
    crate::transform_tool::commit(&mut app);
    let doc = &app.session.active().unwrap().doc;
    let done = photocraft_compose::render(doc, photocraft_geom::Rect::new(85, 85, 86, 86)).px[0];
    assert!(is_blue(done), "the commit shows it too: {done:?}");
}

/// A flattened layer (here a fill layer) clipped while the box is open shows at its opacity once,
/// as opening the box after the clipping does.
#[test]
fn clipping_a_flattened_layer_under_the_box_keeps_its_opacity() {
    let (mut app, _, blue) = app([0, 0, 1, 1]);
    app.run("layer.delete", json!({ "layer": blue.0 })).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 20, "width": 30, "height": 30})).unwrap();
    app.run("layer.newFillLayer.solidColor", json!({"color": "#0000ff"})).unwrap();
    let fill = active(&app);
    app.session
        .edit("half", |doc, _| {
            doc.layer_mut(fill).unwrap().opacity = 0.5;
            Ok(())
        })
        .unwrap();
    begin_on(&mut app, fill);
    shift(&mut app, 30.0, 30.0);
    assert!(crate::transform_tool::styled_composite(&app, 1.0).is_none(), "no group yet");
    app.run("layer.createClippingMask", json!({})).unwrap();
    crate::transform_tool::follow_edits(&mut app);
    let after = at(&composite(&app), 70.0, 70.0)[3];
    crate::transform_tool::cancel(&mut app);
    begin_on(&mut app, fill);
    shift(&mut app, 30.0, 30.0);
    let fresh = at(&composite(&app), 70.0, 70.0)[3];
    assert!(fresh > 0.0 && (after - fresh).abs() < 0.03, "clipped under the box: {after}, opened clipped: {fresh}");
}

/// A masked adjustment's Blend If judges its result, as after the commit: an Invert over a white
/// base that shows only its dark results still turns the base black where the mask reveals it.
#[test]
fn a_clipped_adjustment_with_blend_if_shows_its_result() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160, "mode": "rgb", "depth": 8})).unwrap();
    app.run("layer.new.layer", json!({ "name": "base" })).unwrap();
    app.run("select.rect", json!({"x": 60, "y": 60, "width": 40, "height": 40})).unwrap();
    app.run("edit.fill", json!({ "color": "#ffffff" })).unwrap();
    let base = active(&app);
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 80, "height": 160})).unwrap();
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    app.run("layer.createClippingMask", json!({})).unwrap();
    let invert = active(&app);
    app.session
        .edit("blend if", |doc, _| {
            let dark = photocraft_doc::BlendRange { black: [0, 0], white: [127, 127] };
            doc.layer_mut(invert).unwrap().blend_if.set(0, [dark, photocraft_doc::BlendRange::FULL]);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    let doc = &app.session.active().unwrap().doc;
    let committed = photocraft_compose::render(doc, photocraft_geom::Rect::new(70, 80, 71, 81)).px[0];
    assert!(committed[0] < 0.05, "the document shows the inverted base: {committed:?}");
    begin_on(&mut app, base);
    let p = at(&composite(&app), 70.0, 80.0);
    assert!(p[3] > 0.99 && p[0] < 0.05 && p[1] < 0.05 && p[2] < 0.05, "inverted under the box too: {p:?}");
}

/// A layer hidden, clipped and shown again while the box is open on it shows its pixels.
#[test]
fn a_layer_clipped_while_hidden_under_the_box_shows_when_shown() {
    let (mut app, _, blue) = app([0, 0, 1, 1]);
    app.run("layer.delete", json!({ "layer": blue.0 })).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 20, "width": 30, "height": 30})).unwrap();
    app.run("layer.newFillLayer.solidColor", json!({"color": "#0000ff"})).unwrap();
    let fill = active(&app);
    begin_on(&mut app, fill);
    shift(&mut app, 30.0, 30.0);
    let visible = |app: &mut PhotocraftApp, on: bool| {
        app.session
            .edit("visibility", |doc, _| {
                doc.layer_mut(fill).unwrap().visible = on;
                Ok(())
            })
            .unwrap();
        crate::transform_tool::follow_edits(app);
    };
    visible(&mut app, false);
    app.run("layer.createClippingMask", json!({})).unwrap();
    crate::transform_tool::follow_edits(&mut app);
    visible(&mut app, true);
    assert!(is_blue(at(&composite(&app), 70.0, 70.0)), "{:?}", at(&composite(&app), 70.0, 70.0));
}

/// A mask turned off on a layer clipped to the moving base while the box is open shows that layer
/// where the mask hid it, as after the commit.
#[test]
fn a_mask_changed_on_a_still_clipped_layer_shows_under_the_box() {
    let (mut app, base, clipped) = app([0, 0, 200, 160]);
    app.session
        .edit("hide all", |doc, _| {
            doc.layer_mut(clipped).unwrap().mask = Some(photocraft_doc::LayerMask::hide_all());
            Ok(())
        })
        .unwrap();
    app.sync_views();
    begin_on(&mut app, base);
    assert!(is_red(at(&composite(&app), 80.0, 80.0)), "the mask hides the clipped layer: {:?}", at(&composite(&app), 80.0, 80.0));
    app.session
        .edit("mask off", |doc, _| {
            doc.layer_mut(clipped).unwrap().mask.as_mut().unwrap().enabled = false;
            Ok(())
        })
        .unwrap();
    crate::transform_tool::follow_edits(&mut app);
    assert!(is_blue(at(&composite(&app), 80.0, 80.0)), "the mask is off: {:?}", at(&composite(&app), 80.0, 80.0));
}

/// A base with no fill hides what is clipped to it, under the box as after the commit.
#[test]
fn a_base_with_no_fill_hides_the_moving_clipped_layer() {
    let (mut app, base, clipped) = app([20, 20, 30, 30]);
    app.session
        .edit("no fill", |doc, _| {
            doc.layer_mut(base).unwrap().fill_opacity = 0.0;
            Ok(())
        })
        .unwrap();
    app.sync_views();
    begin_on(&mut app, clipped);
    shift(&mut app, 30.0, 30.0);
    let shown = at(&composite(&app), 70.0, 70.0);
    crate::transform_tool::commit(&mut app);
    let doc = &app.session.active().unwrap().doc;
    let done = photocraft_compose::render(doc, photocraft_geom::Rect::new(70, 70, 71, 71)).px[0];
    assert!(!is_blue(done), "the commit hides it: {done:?}");
    assert_eq!(shown[3], 0.0, "the box hides it too: {shown:?}");
}

/// A layer in a group, clipped while the group is hidden and the box is open on it, shows its
/// pixels when the group is shown again.
#[test]
fn a_layer_clipped_while_its_group_is_hidden_shows_when_shown() {
    let (mut app, base, blue) = app([0, 0, 1, 1]);
    app.run("layer.delete", json!({ "layer": blue.0 })).unwrap();
    app.run("layer.select", json!({ "layer": base.0 })).unwrap();
    app.run("layer.groupLayers", json!({})).unwrap();
    app.run("layer.select", json!({ "layer": base.0 })).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 20, "width": 30, "height": 30})).unwrap();
    app.run("layer.newFillLayer.solidColor", json!({"color": "#0000ff"})).unwrap();
    let fill = active(&app);
    let doc = &app.session.active().unwrap().doc;
    let group = doc.path_of(fill).filter(|p| p.len() == 2).and_then(|p| doc.layer_at(&p[..1])).map(|g| g.id).expect("the fill layer is in the group");
    begin_on(&mut app, fill);
    shift(&mut app, 30.0, 30.0);
    let visible = |app: &mut PhotocraftApp, on: bool| {
        app.session
            .edit("visibility", |doc, _| {
                doc.layer_mut(group).unwrap().visible = on;
                Ok(())
            })
            .unwrap();
        crate::transform_tool::follow_edits(app);
    };
    visible(&mut app, false);
    app.run("layer.createClippingMask", json!({})).unwrap();
    crate::transform_tool::follow_edits(&mut app);
    visible(&mut app, true);
    assert!(is_blue(at(&composite(&app), 70.0, 70.0)), "{:?}", at(&composite(&app), 70.0, 70.0));
}

/// A layer with Blend If clipped to the moving base shows as much of it under the box as after
/// the commit: its Blend If is applied once.
#[test]
fn blend_if_on_a_layer_clipped_to_a_moving_base_applies_once() {
    let (mut app, base, clipped) = app([0, 0, 200, 160]);
    app.session
        .edit("blend if", |doc, _| {
            let part = photocraft_doc::BlendRange { black: [0, 0], white: [0, 55] };
            doc.layer_mut(clipped).unwrap().blend_if.set(0, [part, photocraft_doc::BlendRange::FULL]);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    let doc = &app.session.active().unwrap().doc;
    let committed = photocraft_compose::render(doc, photocraft_geom::Rect::new(80, 80, 81, 81)).px[0];
    assert!(committed[2] > 0.2 && committed[0] > 0.2, "the document shows blue partly over red: {committed:?}");
    begin_on(&mut app, base);
    let p = at(&composite(&app), 80.0, 80.0);
    assert!((p[2] - committed[2]).abs() < 0.05 && (p[0] - committed[0]).abs() < 0.05, "as much blue under the box: {p:?}, committed: {committed:?}");
}

/// A layer clipped to a still base in a group shows when the group's opacity is raised while the
/// box is open on it, as when the box is opened after.
#[test]
fn a_group_made_opaque_under_the_box_shows_the_moving_clipped_layer() {
    let (mut app, base, clipped) = app([20, 20, 30, 30]);
    app.run("layer.select", json!({ "layer": base.0 })).unwrap();
    app.run("layer.groupLayers", json!({})).unwrap();
    let doc = &app.session.active().unwrap().doc;
    let group = doc.path_of(base).filter(|p| p.len() == 2).and_then(|p| doc.layer_at(&p[..1])).map(|g| g.id).expect("the base is in a group");
    // The blue layer joins the group above the base, clipped to it.
    app.run("layer.select", json!({ "layer": clipped.0 })).unwrap();
    app.run("layer.delete", json!({ "layer": clipped.0 })).unwrap();
    app.run("layer.select", json!({ "layer": base.0 })).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 20, "width": 30, "height": 30})).unwrap();
    app.run("layer.new.layer", json!({ "name": "blue" })).unwrap();
    app.run("edit.fill", json!({ "color": "#0000ff" })).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.createClippingMask", json!({})).unwrap();
    let blue = active(&app);
    let opacity = |app: &mut PhotocraftApp, o: f32| {
        app.session
            .edit("opacity", |doc, _| {
                doc.layer_mut(group).unwrap().opacity = o;
                Ok(())
            })
            .unwrap();
        crate::transform_tool::follow_edits(app);
    };
    opacity(&mut app, 0.0);
    begin_on(&mut app, blue);
    shift(&mut app, 30.0, 30.0);
    opacity(&mut app, 1.0);
    assert!(is_blue(at(&composite(&app), 70.0, 70.0)), "{:?}", at(&composite(&app), 70.0, 70.0));
}

/// A moving base that is not a pixel layer (a fill layer with a mask) carries the layer clipped to
/// it to where the box takes it, with its mask applied once.
#[test]
fn a_moving_fill_layer_base_carries_its_clipped_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160, "mode": "rgb", "depth": 8})).unwrap();
    app.run("select.rect", json!({"x": 60, "y": 60, "width": 40, "height": 40})).unwrap();
    app.run("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
    let base = active(&app);
    app.run("layer.new.layer", json!({ "name": "clipped" })).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({ "color": "#0000ff" })).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.createClippingMask", json!({})).unwrap();
    app.sync_views();
    begin_on(&mut app, base);
    shift(&mut app, 50.0, 0.0);
    let c = composite(&app);
    assert!(is_blue(at(&c, 130.0, 80.0)), "inside the moved base: {:?}", at(&c, 130.0, 80.0));
    assert_eq!(at(&c, 70.0, 80.0)[3], 0.0, "where the base was, nothing is drawn over the box");
    crate::transform_tool::commit(&mut app);
    let doc = &app.session.active().unwrap().doc;
    let done = |x, y| photocraft_compose::render(doc, photocraft_geom::Rect::new(x, y, x + 1, y + 1)).px[0];
    assert!(is_blue(done(130, 80)) && !is_blue(done(70, 80)), "the preview showed what the commit leaves");
}

/// Gives `id` an unlinked mask that hides the document left of `x`: it stays where it is when the
/// layer moves (#4560).
fn hide_left_of(app: &mut PhotocraftApp, id: LayerId, x: i32) {
    app.session
        .edit("mask", |doc, _| {
            let mut mask = photocraft_doc::LayerMask::reveal_all();
            mask.linked = false;
            mask.surface.fill_rect(photocraft_geom::Rect::new(0, 0, x, 160), &[0.0]);
            doc.layer_mut(id).unwrap().mask = Some(mask);
            Ok(())
        })
        .unwrap();
}

/// A moving clipping base is clipped by its unlinked mask where the box has taken it, and so is
/// the layer clipped to it.
#[test]
fn a_moving_clipping_base_stays_clipped_by_its_unlinked_mask() {
    let (mut app, base, _) = app([0, 0, 200, 160]);
    hide_left_of(&mut app, base, 130);
    app.sync_views();
    begin_on(&mut app, base);
    shift(&mut app, 50.0, 0.0);
    let c = composite(&app);
    assert_eq!(at(&c, 120.0, 80.0)[3], 0.0, "the mask hides what is moved over it: {:?}", at(&c, 120.0, 80.0));
    assert!(is_blue(at(&c, 140.0, 80.0)), "and lets the rest through: {:?}", at(&c, 140.0, 80.0));
}

/// A moving clipped layer is clipped by its unlinked mask where the box has taken it.
#[test]
fn a_moving_clipped_layer_stays_clipped_by_its_unlinked_mask() {
    let (mut app, _, clipped) = app([20, 20, 30, 30]);
    hide_left_of(&mut app, clipped, 70);
    app.sync_views();
    begin_on(&mut app, clipped);
    shift(&mut app, 30.0, 30.0);
    let c = composite(&app);
    assert_eq!(at(&c, 65.0, 70.0)[3], 0.0, "the mask hides what is moved over it: {:?}", at(&c, 65.0, 70.0));
    assert!(is_blue(at(&c, 75.0, 70.0)), "and lets the rest through: {:?}", at(&c, 75.0, 70.0));
}

/// A smart object composited for its unlinked mask, under an Invert clipped to it while the box is
/// open: the group's composite inverts it once, as the box opened on the group does.
#[test]
fn an_adjustment_clipped_under_the_box_to_a_masked_layer_applies_once() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160, "mode": "rgb", "depth": 8})).unwrap();
    app.run("layer.new.layer", json!({ "name": "blue" })).unwrap();
    app.run("select.rect", json!({"x": 60, "y": 60, "width": 40, "height": 40})).unwrap();
    app.run("edit.fill", json!({ "color": "#0000ff" })).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let blue = active(&app);
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let invert = active(&app);
    app.run("layer.select", json!({ "layer": blue.0 })).unwrap();
    hide_left_of(&mut app, blue, 70);
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::transform_tool::begin(&mut app, &ctx).unwrap();
    assert!(crate::transform_tool::styled_composite(&app, 1.0).is_some(), "the box composites the layer for its unlinked mask");
    app.run("layer.createClippingMask", json!({ "layer": invert.0 })).unwrap();
    assert!(app.session.active().unwrap().doc.layer(invert).unwrap().clipped, "the Invert is clipped to the moving layer");
    assert!(app.ui.transform.is_some(), "the box stays open");
    crate::transform_tool::follow_edits(&mut app);
    let yellow = |p: [f32; 4]| p[3] > 0.99 && p[0] > 0.95 && p[1] > 0.95 && p[2] < 0.05;
    let c = composite(&app);
    assert!(yellow(at(&c, 90.0, 80.0)), "inverted once: {:?}", at(&c, 90.0, 80.0));
    assert_eq!(at(&c, 65.0, 80.0)[3], 0.0, "the mask still hides its part: {:?}", at(&c, 65.0, 80.0));
}
