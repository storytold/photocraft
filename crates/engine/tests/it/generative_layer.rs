//! Edit › Generative Fill's generative layer is its own kind of layer, like a smart object (#17243):
//! a transform moves every variation with it, and its pixels are painted only after Layer ›
//! Rasterize › Layer, which keeps the pixels showing and drops the other variations.

use std::sync::Arc;

use photocraft_doc::{Generative, LayerId};
use photocraft_engine::{EngineError, Session};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// Where the fill put the variations.
const AREA: Rect = Rect::new(20, 20, 60, 60);

/// A 100 × 80 document whose active layer is a generative layer with two variations over
/// [`AREA`]: red, showing, and blue. No command makes one without the AI service, so the edit
/// stands in for the fill landing.
fn generative_doc() -> (Session, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 100, "height": 80})).unwrap();
    let id = add_generative(&mut s, "a red ball");
    (s, id)
}

/// Adds a generative layer named `name` as [`generative_doc`] describes, and makes it active.
fn add_generative(s: &mut Session, name: &str) -> LayerId {
    let id = LayerId(s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap());
    s.edit("Generative Fill", |doc, _| {
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let format = l.surface().ok_or(EngineError::NoLayer(id))?.format();
        let variation = |colour: [f32; 4]| {
            let mut v = Surface::new(format);
            v.fill_rect(AREA, &colour);
            v
        };
        let variations = vec![variation(RED), variation(BLUE)];
        *l.surface_mut().ok_or(EngineError::NoLayer(id))? = variations[0].clone();
        l.generative = Some(Arc::new(Generative::new("a red ball", variations)));
        Ok(())
    })
    .unwrap();
    id
}

fn shown(s: &Session, id: LayerId) -> &Surface {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap()
}

/// Done when: after a 50 % scale, picking another variation shows that variation scaled the same way.
#[test]
fn another_variation_shows_the_transform_the_layer_had() {
    let (mut s, id) = generative_doc();
    s.execute("edit.transform", json!({"scaleX": 50, "scaleY": 50, "reference": "topLeft", "interpolation": "nearest"})).unwrap();
    let scaled = shown(&s, id).content_bounds();
    assert!(AREA.contains_rect(&scaled) && scaled.width() < AREA.width() && scaled.height() < AREA.height(), "the layer shrank: {scaled:?}");
    let inside = (scaled.x0 + 2, scaled.y0 + 2);
    assert_eq!(shown(&s, id).rgba(inside.0, inside.1), RED);

    s.execute("layer.generative.selectVariation", json!({"index": 1})).unwrap();
    assert_eq!(shown(&s, id).content_bounds(), scaled, "the blue variation is scaled as the red one was");
    assert_eq!(shown(&s, id).rgba(inside.0, inside.1), BLUE);
    // Showing the first again brings back the same scaled pixels.
    s.execute("layer.generative.selectVariation", json!({"index": 0})).unwrap();
    assert_eq!(shown(&s, id).content_bounds(), scaled);
    assert_eq!(shown(&s, id).rgba(inside.0, inside.1), RED);
}

/// A selection over part of the layer doesn't split it: like a smart object, a generative layer
/// moves whole, so its pixels and its variations stay one picture.
#[test]
fn a_selection_does_not_split_a_generative_layer() {
    let transform = json!({"scaleX": 50, "scaleY": 50, "reference": "topLeft", "interpolation": "nearest"});
    let (mut whole, id) = generative_doc();
    whole.execute("edit.transform", transform.clone()).unwrap();
    let (mut selected, same) = generative_doc();
    selected.execute("select.rect", json!({"x": 40, "y": 40, "width": 10, "height": 10, "mode": "replace"})).unwrap();
    selected.execute("edit.transform", transform).unwrap();
    assert_eq!(shown(&selected, same).content_bounds(), shown(&whole, id).content_bounds());
    selected.execute("layer.generative.selectVariation", json!({"index": 1})).unwrap();
    assert_eq!(shown(&selected, same).content_bounds(), shown(&whole, id).content_bounds());
}

/// Done when: painting on a generative layer asks to rasterize it first. The engine refuses the
/// stroke until Rasterize › Layer, which keeps the pixels showing; then the stroke paints.
#[test]
fn painting_waits_for_rasterize() {
    let (mut s, id) = generative_doc();
    let stroke = json!({"points": [[25, 25], [50, 50]], "size": 8, "hardness": 1.0, "color": "#00ff00"});
    let steps = s.active().unwrap().history.past_len();
    let refused = s.execute("paint.stroke", stroke.clone()).unwrap_err().to_string();
    assert!(refused.contains("rasterized"), "{refused}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "nothing was painted");
    assert_eq!(shown(&s, id).rgba(37, 37), RED);

    let r: Value = s.execute("layer.rasterize.layer", json!({})).unwrap();
    assert_eq!(r["layers"], json!([id.0]), "{r}");
    let l = s.active().unwrap().doc.layer(id).unwrap();
    assert!(l.generative.is_none(), "the variations are gone");
    assert_eq!(shown(&s, id).rgba(37, 37), RED, "the pixels showing stay");

    s.execute("paint.stroke", stroke).unwrap();
    let painted = shown(&s, id).rgba(37, 37);
    assert!(painted[1] > 0.9 && painted[0] < 0.1, "the stroke paints the rasterized layer: {painted:?}");
    // One undo takes the stroke back, the next the rasterize: the variations return.
    assert!(s.undo() && s.undo());
    assert!(s.active().unwrap().doc.layer(id).unwrap().generative.is_some());
}

/// The Magic Eraser and the Background Eraser wait for Rasterize as painting does (#28184).
#[test]
fn the_colour_aware_erasers_wait_for_rasterize() {
    let erasers = [("paint.magicEraser", json!({"x": 30, "y": 30})), ("paint.backgroundEraser", json!({"points": [[30, 30]], "size": 8, "hardness": 1.0}))];
    for (command, params) in erasers {
        let (mut s, id) = generative_doc();
        let steps = s.active().unwrap().history.past_len();
        let refused = s.execute(command, params.clone()).unwrap_err().to_string();
        assert!(refused.contains("rasterized"), "{command}: {refused}");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{command}: no History step");
        assert_eq!(shown(&s, id).rgba(30, 30), RED, "{command}: nothing was erased");

        s.execute("layer.rasterize.layer", json!({})).unwrap();
        s.execute(command, params).unwrap();
        assert_eq!(shown(&s, id).rgba(30, 30)[3], 0.0, "{command}: erases the rasterized layer");
    }
}

/// Refused at admission, the erasers leave a floating piece floating: no move, no selection change,
/// no History step (CodeRabbit on #28213). A locked layer still reports its lock first.
#[test]
fn the_erasers_refused_on_a_generative_layer_leave_the_piece_floating() {
    let erasers = [("paint.magicEraser", json!({"x": 30, "y": 30})), ("paint.backgroundEraser", json!({"points": [[30, 30]], "size": 8, "hardness": 1.0}))];
    for (command, params) in erasers {
        for locked in [false, true] {
            let (mut s, id) = generative_doc();
            if locked {
                s.edit("lock", |doc, _| {
                    doc.layer_mut(id).unwrap().locks.set("pixels", true);
                    Ok(())
                })
                .unwrap();
            }
            let plain = LayerId(s.execute("layer.new.layer", json!({"name": "plain"})).unwrap()["layer"].as_u64().unwrap());
            s.edit("paint", |doc, _| {
                doc.layer_mut(plain).unwrap().surface_mut().unwrap().fill_rect(AREA, &RED);
                Ok(())
            })
            .unwrap();
            s.execute("select.rect", json!({"x": 25, "y": 25, "width": 10, "height": 10})).unwrap();
            let steps = s.active().unwrap().history.past_len();
            s.execute("select.float", json!({"dx": 5, "dy": 0})).unwrap();
            let mut params = params.clone();
            params["layer"] = json!(id.0);
            let refused = s.execute(command, params).unwrap_err().to_string();
            let expected = if locked { "is locked" } else { "rasterized" };
            assert!(refused.contains(expected), "{command} (locked: {locked}): {refused}");
            let st = s.active().unwrap();
            assert_eq!(st.history.past_len(), steps, "{command}: the piece did not drop");
            assert_eq!(photocraft_engine::float_cmds::floating(st).map(|f| f.offset), Some((5, 0)), "{command}: the piece still floats");
            assert_eq!(st.doc.selection.as_ref().unwrap().content_bounds(), Rect::new(25, 25, 35, 35), "{command}: the selection did not move");
            assert_eq!(shown(&s, id).rgba(30, 30), RED, "{command}: nothing was moved or erased");
        }
    }
}

/// A filter would change only the variation showing, and picking another one would lose it: like
/// painting, it waits for Rasterize, which `rasterize: true` runs first.
#[test]
fn a_filter_waits_for_rasterize() {
    let (mut s, id) = generative_doc();
    let blur = json!({"radius": 6});
    let refused = s.execute("filter.blur.gaussianBlur", blur.clone()).unwrap_err().to_string();
    assert!(refused.contains("rasterized"), "{refused}");
    assert_eq!(shown(&s, id).content_bounds(), AREA, "nothing was blurred");
    assert!(s.active().unwrap().doc.layer(id).unwrap().generative.is_some());

    s.execute("filter.blur.gaussianBlur", json!({"radius": 6, "rasterize": true})).unwrap();
    assert!(s.active().unwrap().doc.layer(id).unwrap().generative.is_none(), "rasterized first");
    assert!(shown(&s, id).content_bounds().contains_rect(&AREA) && shown(&s, id).content_bounds() != AREA, "then blurred");
}

/// A filter judges the layer and target the call names, not only the active layer and the
/// Channels panel: blurring a generative layer's pixels by name, or while the panel targets an
/// alpha channel, waits for Rasterize (or rasterizes first with `"rasterize": true`), and a call
/// that names an alpha channel filters it without touching the generative layer.
#[test]
fn a_filter_judges_the_layer_and_target_it_names() {
    let (mut s, id) = generative_doc();
    let generative = || json!({"radius": 6, "layer": id.0});
    s.execute("layer.new.layer", json!({"name": "plain"})).unwrap();
    let refused = s.execute("filter.blur.gaussianBlur", generative()).unwrap_err().to_string();
    assert!(refused.contains("rasterized"), "named: {refused}");
    assert_eq!(shown(&s, id).content_bounds(), AREA, "nothing was blurred");

    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    s.execute("channel.new", json!({"fill": "white"})).unwrap();
    s.execute("channel.target", json!({"channel": 0})).unwrap();
    let pixels = json!({"radius": 6, "target": "pixels"});
    let refused = s.execute("filter.blur.gaussianBlur", pixels.clone()).unwrap_err().to_string();
    assert!(refused.contains("rasterized"), "pixels with a channel targeted: {refused}");
    assert_eq!(shown(&s, id).content_bounds(), AREA, "nothing was blurred");

    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 6, "target": {"channel": 0}, "rasterize": true})).unwrap();
    assert!(s.active().unwrap().doc.layer(id).unwrap().generative.is_some(), "an alpha channel is filtered without rasterizing");

    s.execute("channel.target", json!({"channel": 0})).unwrap();
    let mut first = pixels;
    first["rasterize"] = json!(true);
    s.execute("filter.blur.gaussianBlur", first).unwrap();
    assert!(s.active().unwrap().doc.layer(id).unwrap().generative.is_none(), "rasterized first");
    assert!(shown(&s, id).content_bounds() != AREA, "then blurred");
}

/// `layer` names the generative layer to change, by id or by name as every layer command takes
/// it, and the active layer is left as it was. A name that matches no layer is an error, never
/// the active layer.
#[test]
fn select_variation_changes_the_layer_it_names() {
    let (mut s, first) = generative_doc();
    let second = add_generative(&mut s, "a blue ball");
    assert_eq!(s.active().unwrap().active_layer, Some(second));
    s.execute("layer.generative.selectVariation", json!({"layer": {"name": "a red ball"}, "index": 1})).unwrap();
    assert_eq!(shown(&s, first).rgba(30, 30), BLUE, "the named layer shows its second variation");
    assert_eq!(shown(&s, second).rgba(30, 30), RED, "the active layer is unchanged");
    assert!(s.execute("layer.generative.selectVariation", json!({"layer": {"name": "no such layer"}, "index": 1})).is_err());
    assert_eq!(shown(&s, second).rgba(30, 30), RED, "a name that matches nothing changes nothing");
    s.execute("layer.generative.selectVariation", json!({"layer": second.0, "index": 1})).unwrap();
    assert_eq!(shown(&s, second).rgba(30, 30), BLUE);
}

/// A crop that only moves the canvas keeps a generative layer's variations in step, but a
/// Content-Aware fill of the area a crop adds is a pixel edit: on a generative layer it waits
/// for Rasterize, as painting does, instead of reaching only the variation showing.
#[test]
fn content_aware_crop_waits_for_rasterize() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 100, "height": 80, "background": "transparent"})).unwrap();
    let id = add_generative(&mut s, "a red ball");
    let grow = json!({"x": 0, "y": 0, "width": 130, "height": 80, "contentAware": true});
    let steps = s.active().unwrap().history.past_len();
    let refused = s.execute("image.crop", grow).unwrap_err().to_string();
    assert!(refused.contains("rasterized"), "{refused}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "nothing was cropped");

    s.execute("image.crop", json!({"x": 10, "y": 10, "width": 80, "height": 60})).unwrap();
    s.execute("layer.generative.selectVariation", json!({"index": 1})).unwrap();
    assert_eq!(shown(&s, id).content_bounds(), AREA.translate(-10, -10), "the variations moved with the crop");
}

/// A generative layer that became the Background (the bottom layer, its transparency and
/// position locked) is the fill's target, so the Content-Aware crop fill waits for Rasterize
/// there too. An ordinary Background still takes the fill while a generative layer is active.
#[test]
fn content_aware_crop_waits_for_rasterize_on_a_generative_background() {
    let grow = json!({"x": 0, "y": 0, "width": 104, "height": 80, "contentAware": true});
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 100, "height": 80, "background": "transparent"})).unwrap();
    let first = s.active().unwrap().doc.layers.first().unwrap().id;
    let id = add_generative(&mut s, "a red ball");
    s.execute("layer.delete", json!({"layer": first.0})).unwrap();
    s.execute("layer.setProps", json!({"layer": id.0, "locks": {"transparency": true, "position": true}})).unwrap();
    assert_eq!(s.active().unwrap().doc.background().map(|l| l.id), Some(id), "the generative layer is the Background");
    let steps = s.active().unwrap().history.past_len();
    let refused = s.execute("image.crop", grow.clone()).unwrap_err().to_string();
    assert!(refused.contains("rasterized"), "{refused}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "nothing was cropped");

    // A white Background below an active generative layer takes the fill as before.
    let (mut s, id) = generative_doc();
    assert_eq!(s.active().unwrap().active_layer, Some(id));
    s.execute("image.crop", grow).unwrap();
    assert_eq!(s.active().unwrap().doc.size.width, 104);
}

/// Showing another variation changes the layer's pixels, so Lock All (the layer's own, or its
/// group's) refuses it as it refuses painting.
#[test]
fn a_locked_generative_layer_keeps_its_variation() {
    for group in [false, true] {
        let (mut s, id) = generative_doc();
        let locked = if group { s.execute("layer.new.groupFromLayers", json!({})).unwrap()["layer"].as_u64().unwrap() } else { id.0 };
        s.execute("layer.setProps", json!({"layer": locked, "locked": true})).unwrap();
        let steps = s.active().unwrap().history.past_len();
        let refused = s.execute("layer.generative.selectVariation", json!({"layer": id.0, "index": 1})).unwrap_err().to_string();
        assert!(refused.contains("locked"), "group {group}: {refused}");
        assert_eq!(shown(&s, id).rgba(30, 30), RED, "group {group}: the layer still shows its first variation");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "group {group}");
    }
}

/// A document whose only layer is a generative layer that became the Background (its
/// transparency and position locked), showing its red variation.
fn generative_background() -> (Session, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 100, "height": 80, "background": "transparent"})).unwrap();
    let first = s.active().unwrap().doc.layers.first().unwrap().id;
    let id = add_generative(&mut s, "a red ball");
    s.execute("layer.delete", json!({"layer": first.0})).unwrap();
    s.execute("layer.setProps", json!({"layer": id.0, "locks": {"transparency": true, "position": true}})).unwrap();
    assert_eq!(s.active().unwrap().doc.background().map(|l| l.id), Some(id), "the generative layer is the Background");
    (s, id)
}

/// What a crop or Canvas Size does to a generative Background's pixels (the extension colour
/// over the area it adds, the cut to the canvas) it does to every variation, so picking another
/// variation doesn't bring back clear pixels or pixels cut off.
#[test]
fn a_generative_background_extends_and_cuts_every_variation() {
    let black = [0.0, 0.0, 0.0, 1.0];
    // An extending crop: 30 px added on the left.
    let (mut s, id) = generative_background();
    s.execute("image.crop", json!({"x": -30, "y": 0, "width": 130, "height": 80})).unwrap();
    let added = shown(&s, id).rgba(5, 40);
    assert_eq!(added[3], 1.0, "the crop filled the added area: {added:?}");
    s.execute("layer.generative.selectVariation", json!({"index": 1})).unwrap();
    assert_eq!(shown(&s, id).rgba(5, 40), added, "the blue variation was extended too");
    assert_eq!(shown(&s, id).rgba(60, 40), BLUE);

    // An opaque Canvas Size: 30 px added on the right, in black.
    let (mut s, id) = generative_background();
    s.execute("image.canvasSize", json!({"width": 130, "height": 80, "anchor": "left", "extensionColor": "black"})).unwrap();
    s.execute("layer.generative.selectVariation", json!({"index": 1})).unwrap();
    assert_eq!(shown(&s, id).rgba(120, 40), black, "the blue variation was extended too");

    // A shrink cuts the Background to the canvas, every variation with it: growing again fills
    // the area with the extension colour, whichever variation is showing.
    let (mut s, id) = generative_background();
    s.execute("image.canvasSize", json!({"width": 50, "height": 80, "anchor": "left"})).unwrap();
    s.execute("layer.generative.selectVariation", json!({"index": 1})).unwrap();
    s.execute("image.canvasSize", json!({"width": 100, "height": 80, "anchor": "left", "extensionColor": "black"})).unwrap();
    assert_eq!(shown(&s, id).rgba(55, 30), black, "the blue cut off by the shrink stays cut off");
    assert_eq!(shown(&s, id).rgba(45, 30), BLUE);
}

/// A Perspective Crop warps every variation as it warps the pixels showing: cropped to the area
/// the variations hold, picking the other one shows it filling the new canvas, as the first does.
/// On a generative Background the warp stays opaque, in every variation.
#[test]
fn a_perspective_crop_warps_every_variation() {
    let crop = json!({"corners": [[20, 20], [60, 20], [60, 60], [20, 60]], "width": 80, "height": 80, "interpolation": "nearest"});
    let (mut s, id) = generative_doc();
    s.execute("image.perspectiveCrop", crop.clone()).unwrap();
    assert_eq!(shown(&s, id).content_bounds(), Rect::new(0, 0, 80, 80));
    assert_eq!(shown(&s, id).rgba(40, 40), RED);
    s.execute("layer.generative.selectVariation", json!({"index": 1})).unwrap();
    assert_eq!(shown(&s, id).content_bounds(), Rect::new(0, 0, 80, 80), "the blue variation is cropped as the red one was");
    assert_eq!(shown(&s, id).rgba(40, 40), BLUE);
    s.execute("layer.generative.selectVariation", json!({"index": 0})).unwrap();
    assert_eq!(shown(&s, id).rgba(40, 40), RED);

    // A crop that reaches past the Background: the area it adds is opaque in every variation.
    let (mut s, id) = generative_background();
    let wide = json!({"corners": [[-20, 0], [80, 0], [80, 80], [-20, 80]], "width": 100, "height": 80, "interpolation": "nearest"});
    s.execute("image.perspectiveCrop", wide).unwrap();
    let added = shown(&s, id).rgba(2, 40);
    assert_eq!(added[3], 1.0, "the crop filled the Background: {added:?}");
    s.execute("layer.generative.selectVariation", json!({"index": 1})).unwrap();
    assert_eq!(shown(&s, id).rgba(2, 40), added);
    assert_eq!(shown(&s, id).rgba(40, 40), BLUE);
}
