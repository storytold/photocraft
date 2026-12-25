//! Free Transform previews a layer's blend mode against the layers under it (#11588): black on a
//! Screen layer stays invisible while the box is open, as after the commit, instead of showing black.

use egui::ColorImage;
use photocraft_color::BlendMode;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use craft::imaging::ui::transform_preview::StylePlan;

/// A 200 × 160 document on a grey background with a layer holding a 40 × 20 block at (60, 60):
/// black on its left half, red on its right, in `blend` mode.
fn app(blend: BlendMode) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160, "mode": "rgb", "depth": 8})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    app.run("layer.new.layer", json!({"name": "blended"})).unwrap();
    app.run("select.rect", json!({"x": 60, "y": 60, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    app.run("select.rect", json!({"x": 80, "y": 60, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let id = active(&app);
    app.session
        .edit("blend", |doc, _| {
            doc.layer_mut(id).unwrap().blend = blend;
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn begin(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::transform_tool::begin(app, &ctx).unwrap();
}

/// The document as rendered at a point, unmultiplied, in 0..=1.
fn rendered(app: &PhotocraftApp, x: i32, y: i32) -> [f32; 4] {
    let doc = &app.session.active().unwrap().doc;
    photocraft_compose::render(doc, photocraft_geom::Rect::new(x, y, x + 1, y + 1)).px[0]
}

/// The document under the box (the canvas while it is open) at a point, unmultiplied.
fn under(app: &PhotocraftApp, x: i32, y: i32) -> [f32; 4] {
    let doc = &app.transform_preview.as_ref().unwrap().doc;
    photocraft_compose::render(doc, photocraft_geom::Rect::new(x, y, x + 1, y + 1)).px[0]
}

/// What the canvas shows at a document point while the box is open: the box's composite drawn
/// with Normal blending over the document under the box.
fn shown(app: &PhotocraftApp, c: &(ColorImage, StylePlan), x: i32, y: i32) -> [f32; 3] {
    let (image, plan) = c;
    let under = under(app, x, y);
    let px = (f64::from(x) * plan.scale).floor() as i32 - plan.shown.x0;
    let py = (f64::from(y) * plan.scale).floor() as i32 - plan.shown.y0;
    let top = if px < 0 || py < 0 || px as usize >= image.size[0] || py as usize >= image.size[1] {
        [0.0; 4]
    } else {
        image.pixels[py as usize * image.size[0] + px as usize].to_array().map(|v| f32::from(v) / 255.0)
    };
    // `top` is premultiplied.
    [0, 1, 2].map(|i| top[i] + under[i] * under[3] * (1.0 - top[3]))
}

fn near(a: [f32; 3], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.03)
}

/// Move the open box 30 px to the right, so the block also lands where nothing of it was, and
/// commit it: the canvas shows at each point what the open box showed there at `zoom`. Returns
/// what it showed at (100, 70) (moved black), (120, 70) (moved red), (60, 70) (where the black
/// was) and (90, 70) (where the red was, now under the moved black).
fn previews_as_committed(app: &mut PhotocraftApp, zoom: f32) -> Vec<[f32; 3]> {
    app.ui.transform.as_mut().unwrap().edit_box(|b| b.quad = [(90.0, 60.0), (130.0, 60.0), (130.0, 80.0), (90.0, 80.0)].map(Into::into));
    let c = crate::transform_tool::styled_composite(app, zoom).expect("the blended layer is composited over the layers under it");
    let points = [(100, 70), (120, 70), (60, 70), (90, 70)];
    let preview: Vec<[f32; 3]> = points.iter().map(|&(x, y)| shown(app, &c, x, y)).collect();
    crate::transform_tool::commit(app);
    assert!(app.ui.transform.is_none(), "committed");
    for (&(x, y), p) in points.iter().zip(&preview) {
        let committed = rendered(app, x, y);
        assert!(near(*p, committed), "({x}, {y}) at zoom {zoom}: preview {p:?}, committed {committed:?}");
    }
    preview
}

/// Moved and committed, the canvas shows what the open box showed: black on Screen leaves the grey
/// as it was, and red brightens it, instead of the box drawing them as they are. Zoomed out, the
/// layers under the box are sampled down to the preview's pixels and still match (the background
/// is blue from x = 110, where the red lands, so a backdrop sampled at the wrong place shows).
#[test]
fn a_screen_layer_previews_as_the_commit_draws_it() {
    for zoom in [1.0, 0.5] {
        let mut app = app(BlendMode::Screen);
        let id = active(&app);
        let background = app.session.active().unwrap().doc.layers[0].id;
        app.run("layer.select", json!({"layer": background.0})).unwrap();
        app.run("select.rect", json!({"x": 110, "y": 0, "width": 90, "height": 160})).unwrap();
        app.run("edit.fill", json!({"color": "#404080"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.run("layer.select", json!({"layer": id.0})).unwrap();
        begin(&mut app);
        let preview = previews_as_committed(&mut app, zoom);
        let background = rendered(&app, 10, 10);
        for (at, p) in [("the moved black", preview[0]), ("where the red was", preview[3])] {
            assert!(near(p, background), "{at} shows the grey under it at zoom {zoom}: {p:?}");
        }
        assert!(preview[1][0] > background[0] + 0.2, "red on Screen brightens the grey at zoom {zoom}: {:?}", preview[1]);
    }
}

/// An inside stroke that blends over the layer's own pixels (Overprint) or with what is under the layer (Multiply
/// without it) reads the layers under a Normal layer too: the box shows its band as the commit draws it.
#[test]
fn an_inside_stroke_with_overprint_previews_as_the_commit_draws_it() {
    use photocraft_doc::{Effect, FxCommon, FxPaint, StrokeFx, StrokePosition};
    for (blend, opacity, overprint) in [(BlendMode::Normal, 0.5, true), (BlendMode::Multiply, 1.0, false), (BlendMode::Multiply, 1.0, true)] {
        let mut app = app(BlendMode::Normal);
        let id = active(&app);
        let stroke = Effect::Stroke(StrokeFx {
            common: FxCommon::new(blend, opacity),
            size: 6.0,
            position: StrokePosition::Inside,
            paint: FxPaint::Color(photocraft_color::Color::rgb(0.0, 1.0, 1.0)),
            overprint,
            fill: Default::default(),
        });
        app.session
            .edit("stroke", move |doc, _| {
                doc.layer_mut(id).unwrap().effects.items = vec![stroke];
                Ok(())
            })
            .unwrap();
        begin(&mut app);
        app.ui.transform.as_mut().unwrap().edit_box(|b| b.quad = [(90.0, 60.0), (130.0, 60.0), (130.0, 80.0), (90.0, 80.0)].map(Into::into));
        let c = crate::transform_tool::styled_composite(&app, 1.0).expect("the stroked layer is composited");
        // The band over the moved black and red, the pixels inside it, and where the block was.
        let points = [(100, 62), (120, 62), (100, 70), (120, 70), (70, 70)];
        let preview = points.map(|(x, y)| shown(&app, &c, x, y));
        crate::transform_tool::commit(&mut app);
        assert!(app.ui.transform.is_none(), "committed");
        for (&(x, y), p) in points.iter().zip(&preview) {
            let committed = rendered(&app, x, y);
            assert!(near(*p, committed), "({x}, {y}), {blend:?}, Overprint {overprint}: preview {p:?}, committed {committed:?}");
        }
    }
}

/// A blend mode set while the box is open is previewed from then on, as when the box opens on it.
#[test]
fn a_blend_mode_set_under_the_box_is_previewed() {
    let mut app = app(BlendMode::Normal);
    let id = active(&app);
    begin(&mut app);
    assert!(crate::transform_tool::styled_composite(&app, 1.0).is_none(), "Normal: the bare pixels");
    app.run("layer.setProps", json!({"layer": id.0, "blend": "screen"})).unwrap();
    assert!(app.ui.transform.is_some(), "the box stays open");
    crate::transform_tool::follow_edits(&mut app);
    let preview = previews_as_committed(&mut app, 1.0);
    assert!(near(preview[0], rendered(&app, 10, 10)), "black on Screen shows the grey under it: {:?}", preview[0]);
}

/// Puts the active layer in a Pass Through group. `tweak` changes the group.
fn in_pass_through(app: &mut PhotocraftApp, tweak: impl FnOnce(&mut photocraft_doc::Layer) + Send + 'static) {
    let id = active(app);
    app.session
        .edit("group", move |doc, _| {
            let i = doc.layers.iter().position(|l| l.id == id).unwrap();
            let layer = doc.layers.remove(i);
            let mut group = photocraft_doc::Layer::group("group", vec![layer]);
            group.blend = BlendMode::PassThrough;
            tweak(&mut group);
            doc.layers.push(group);
            Ok(())
        })
        .unwrap();
    app.sync_views();
}

/// A Pass Through group lets the mode reach the layers under it, unless the compositor renders the
/// group apart from them (below 100% Fill) or mixes its result back with them (below 100%
/// Opacity): the box then keeps the bare pixels.
#[test]
fn a_pass_through_group_that_renders_apart_or_mixes_keeps_the_bare_pixels() {
    let plain: fn(&mut photocraft_doc::Layer) = |_| {};
    let half_fill: fn(&mut photocraft_doc::Layer) = |g| g.fill_opacity = 0.5;
    let half_opacity: fn(&mut photocraft_doc::Layer) = |g| g.opacity = 0.5;
    for (what, tweak, blended) in [("at full Fill and Opacity", plain, true), ("at 50% Fill", half_fill, false), ("at 50% Opacity", half_opacity, false)] {
        let mut app = app(BlendMode::Screen);
        in_pass_through(&mut app, tweak);
        begin(&mut app);
        assert_eq!(crate::transform_tool::styled_composite(&app, 1.0).is_some(), blended, "a Pass Through group {what}");
    }
}

/// Under an adjustment layer the render of the layers below is adjusted already, so the box keeps
/// the bare pixels, which take the adjustment.
#[test]
fn a_blended_layer_under_an_adjustment_keeps_its_adjusted_bare_pixels() {
    let mut app = app(BlendMode::Screen);
    let id = active(&app);
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    begin(&mut app);
    assert!(crate::transform_tool::styled_composite(&app, 1.0).is_none());
    let (texels, _) = app.transform_preview.as_ref().unwrap().textures.level_image(0).expect("the moving pixels");
    // The red half of the block, inverted.
    assert_eq!(texels.pixels[10 * texels.size[0] + 30], egui::Color32::from_rgb(0, 255, 255));
}

/// Puts the active layer in a Normal group, over a lighter layer filling the document. `tweak`
/// changes the group.
fn group_over_light(app: &mut PhotocraftApp, tweak: impl FnOnce(&mut photocraft_doc::Layer) + Send + 'static) {
    let id = active(app);
    app.session
        .edit("group", move |doc, _| {
            let i = doc.layers.iter().position(|l| l.id == id).unwrap();
            let layer = doc.layers.remove(i);
            let mut light = photocraft_doc::Layer::raster("light", photocraft_color::PixelFormat::RGBA8);
            light.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 200, 160), &[0.9, 0.9, 0.9, 1.0]);
            let mut group = photocraft_doc::Layer::group("group", vec![light, layer]);
            group.blend = BlendMode::Normal;
            tweak(&mut group);
            doc.layers.push(group);
            Ok(())
        })
        .unwrap();
    app.sync_views();
}

/// Inside a Normal group the mode meets only the group's own layers, which composite apart from the
/// document: with none under the moving layer, the box draws the bare pixels, as before.
#[test]
fn a_blend_mode_inside_an_isolated_group_keeps_the_bare_pixels() {
    let mut app = app(BlendMode::Screen);
    let id = active(&app);
    app.session
        .edit("group", |doc, _| {
            let i = doc.layers.iter().position(|l| l.id == id).unwrap();
            let layer = doc.layers.remove(i);
            let mut group = photocraft_doc::Layer::group("group", vec![layer]);
            group.blend = BlendMode::Normal;
            doc.layers.push(group);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    begin(&mut app);
    assert!(crate::transform_tool::styled_composite(&app, 1.0).is_none());
}

/// Inside a Normal group the mode meets the group's own layers, not the document: the box shows
/// what the commit draws, black leaving the layer under it in the group as it was.
#[test]
fn a_blend_mode_inside_a_normal_group_previews_against_the_group_beneath_it() {
    let mut app = app(BlendMode::Screen);
    group_over_light(&mut app, |_| {});
    begin(&mut app);
    previews_as_committed(&mut app, 1.0);
}

/// A group that doesn't join what is under it as plain pixels (here, half opaque) composites the
/// layers apart from the canvas, which the box can't draw over: it keeps the bare pixels.
#[test]
fn a_blend_mode_inside_a_translucent_group_keeps_the_bare_pixels() {
    let mut app = app(BlendMode::Screen);
    group_over_light(&mut app, |g| g.opacity = 0.5);
    begin(&mut app);
    assert!(crate::transform_tool::styled_composite(&app, 1.0).is_none());
}

/// A layer above the moving one that blends with it (here Multiply, over all of the document) and
/// the moving layer's own mode both show while the box is open, as after the commit (#27067).
#[test]
fn a_blend_mode_under_a_blended_layer_previews_as_committed() {
    let mut app = app(BlendMode::Screen);
    let id = active(&app);
    app.run("layer.new.layer", json!({"name": "above"})).unwrap();
    let above = active(&app);
    app.session
        .edit("blend", |doc, _| {
            let l = doc.layer_mut(above).unwrap();
            l.blend = BlendMode::Multiply;
            l.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 200, 160), &[0.5, 1.0, 0.5, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    app.sync_views();
    begin(&mut app);
    previews_as_committed(&mut app, 1.0);
}

/// Channels left out of blending, Blend If and a knockout are applied by the compositor around the
/// blend, which the composite over the layers under the box leaves out: a Multiply layer with
/// any of them keeps the bare pixels, and a plain Multiply layer is still composited.
#[test]
fn a_blended_layer_with_channel_or_blend_if_controls_keeps_the_bare_pixels() {
    let plain: fn(&mut photocraft_doc::Layer) = |_| {};
    let no_red: fn(&mut photocraft_doc::Layer) = |l| l.excluded_channels = 1;
    let blend_if: fn(&mut photocraft_doc::Layer) = |l| {
        let mut ranges = [photocraft_doc::BlendRange::FULL; 2];
        ranges[0].black = [200, 200];
        l.blend_if.ranges = vec![ranges, [photocraft_doc::BlendRange::FULL; 2], [photocraft_doc::BlendRange::FULL; 2], [photocraft_doc::BlendRange::FULL; 2]];
    };
    let knockout: fn(&mut photocraft_doc::Layer) = |l| l.advanced.knockout = photocraft_doc::Knockout::Deep;
    for (what, tweak, blended) in
        [("plain", plain, true), ("with red left out", no_red, false), ("with Blend If", blend_if, false), ("with a knockout", knockout, false)]
    {
        let mut app = app(BlendMode::Multiply);
        let id = active(&app);
        app.session
            .edit("controls", move |doc, _| {
                tweak(doc.layer_mut(id).unwrap());
                Ok(())
            })
            .unwrap();
        app.sync_views();
        begin(&mut app);
        assert_eq!(crate::transform_tool::styled_composite(&app, 1.0).is_some(), blended, "a Multiply layer {what}");
    }
}

/// Darker Color in an 8-bit RGB document compares whole-level luminosities, as the commit does in
/// every band of the composite: a green block whose luminosity rounds to the dark red's under it
/// leaves the red, where a float comparison would pick the green.
#[test]
fn darker_color_compares_whole_levels_in_an_8_bit_document() {
    let mut app = app(BlendMode::DarkerColor);
    let id = active(&app);
    let background = app.session.active().unwrap().doc.layers[0].id;
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#800000"})).unwrap();
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    app.run("select.rect", json!({"x": 60, "y": 60, "width": 40, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#004100"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    begin(&mut app);
    let preview = previews_as_committed(&mut app, 1.0);
    assert!(preview[0][0] > 0.4 && preview[0][1] < 0.1, "the dark red stays under the green: {:?}", preview[0]);
}

/// Effects switched off as a whole are not drawn, as in the commit, even though each effect is
/// still on: a Screen layer with a green Color Overlay under that switch previews without it.
#[test]
fn effects_switched_off_are_not_previewed_over_the_layers_under_the_box() {
    let mut app = app(BlendMode::Screen);
    let id = active(&app);
    app.session
        .edit("effects", move |doc, _| {
            let l = doc.layer_mut(id).unwrap();
            l.effects.items = vec![photocraft_doc::Effect::ColorOverlay {
                common: photocraft_doc::FxCommon::new(BlendMode::Normal, 1.0),
                color: photocraft_color::Color::rgb(0.0, 1.0, 0.0),
            }];
            l.effects.enabled = false;
            Ok(())
        })
        .unwrap();
    app.sync_views();
    begin(&mut app);
    let preview = previews_as_committed(&mut app, 1.0);
    assert!(near(preview[0], rendered(&app, 10, 10)), "black on Screen leaves the grey, no green: {:?}", preview[0]);
}

/// Below 100% Fill, Color Burn changes its blend instead of its coverage, as the commit draws a
/// layer without a style: half-Fill black burns the grey under it to black, not to a half mix.
#[test]
fn color_burn_below_full_fill_previews_the_blend_the_commit_draws() {
    let mut app = app(BlendMode::ColorBurn);
    let id = active(&app);
    app.session
        .edit("fill", move |doc, _| {
            doc.layer_mut(id).unwrap().fill_opacity = 0.5;
            Ok(())
        })
        .unwrap();
    app.sync_views();
    begin(&mut app);
    let preview = previews_as_committed(&mut app, 1.0);
    assert!(preview[0].iter().all(|c| *c < 0.1), "half-Fill black burns the grey to black: {:?}", preview[0]);
}

/// With Transparency Shapes Layer off, Color Burn takes a pixel's own transparency as Fill, at full
/// Fill too: half-transparent grey burns the grey under it less than a half mix of the full burn.
#[test]
fn color_burn_with_transparency_shapes_off_previews_the_blend_the_commit_draws() {
    let mut app = app(BlendMode::ColorBurn);
    let id = active(&app);
    app.session
        .edit("shapes", move |doc, _| {
            let l = doc.layer_mut(id).unwrap();
            l.advanced.transparency_shapes = false;
            l.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(60, 60, 100, 80), &[0.5, 0.5, 0.5, 0.5]);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    begin(&mut app);
    previews_as_committed(&mut app, 1.0);
}

/// Dissolve selects whole pixels by noise in document coordinates and doesn't mix with the layers
/// under it: the box keeps the bare pixels.
#[test]
fn a_dissolve_layer_keeps_the_bare_pixels() {
    let mut app = app(BlendMode::Dissolve);
    begin(&mut app);
    assert!(crate::transform_tool::styled_composite(&app, 1.0).is_none());
}
