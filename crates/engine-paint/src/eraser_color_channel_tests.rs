//! #17705: a single RGB8 component takes the Eraser background's existing flat mask gray.
//! Synthetic command/live fixtures; the executable paint entry point lives in engine-paint.

use photocraft_doc::{Document, LayerId};
use photocraft_geom::Rect;
use photocraft_paint::BrushSettings;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use super::{LiveStroke, LiveStrokeExt, stroke_target};
use crate::Session;

fn scene(depth: u32, measured: bool) -> Session {
    let mut s = crate::session();
    let (width, height) = if measured { (800, 600) } else { (64, 40) };
    s.execute("file.new", json!({"width":width,"height":height,"mode":"rgb","depth":depth,"background":"white"})).unwrap();
    s.execute("layer.new.layer", json!({"name":"Top"})).unwrap();
    s.execute("edit.fill", json!({"contents":"color","color":"#ff0000"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.tools.background = [0.0, 200.0 / 255.0, 0.0, 1.0];
    s.tools.foreground = [0.0, 200.0 / 255.0, 0.0, 1.0];
    s
}

fn layer(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn surface(doc: &Document, id: LayerId) -> &Surface {
    doc.layer(id).unwrap().surface().unwrap()
}

fn rgba8(surface: &Surface, x: i32, y: i32) -> [u8; 4] {
    surface.rgba(x, y).map(|v| (v * 255.0).round() as u8)
}

fn params(x: i32, y: i32) -> Value {
    json!({"points":[[x,y]],"size":13,"hardness":1.0,"opacity":1.0,"flow":1.0,"erase":true,"seed":5})
}

fn apply(s: &mut Session, p: Value, live: bool, label: &str) {
    let id = layer(s);
    let steps = s.active().unwrap().history.past_len();
    let before = surface(&s.active().unwrap().doc, id).clone();
    let preview = live.then(|| {
        let stroke = LiveStroke::begin_with(s, "paint.stroke", &p).unwrap();
        let preview = surface(&stroke.doc, id).clone();
        s.offer_live_stroke(stroke).unwrap();
        preview
    });
    let result = s.execute("paint.stroke", p).unwrap();
    if let Some(preview) = preview {
        assert_eq!(result["fromLive"], true, "commit consumes the live pixels");
        assert!(surface(&s.active().unwrap().doc, id) == &preview, "live and committed channel samples agree");
    }
    let after = surface(&s.active().unwrap().doc, id).clone();
    assert!(before != after, "the stroke changes the selected samples");
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some(label));
    assert!(s.undo());
    assert!(surface(&s.active().unwrap().doc, id) == &before, "Undo restores all original channel bytes");
    assert!(s.redo());
    assert!(surface(&s.active().unwrap().doc, id) == &after, "Redo restores all painted channel bytes");
}

#[test]
fn single_rgb8_channel_writes_118_live_and_committed() {
    for (channel, k) in [("red", 0), ("green", 1), ("blue", 2)] {
        for live in [false, true] {
            let mut s = scene(8, true);
            let id = layer(&s);
            s.execute("channel.target", json!({"channel":channel})).unwrap();
            apply(&mut s, params(450, 300), live, "Eraser");
            let doc = &s.active().unwrap().doc;
            let pixels = surface(doc, id);
            let mut expected = [255, 0, 0, 255];
            expected[k] = 118;
            for y in 299..=301 {
                for x in 449..=451 {
                    assert_eq!(rgba8(pixels, x, y), expected, "{channel}, live={live}, ({x},{y}): flat background gray");
                }
            }
            assert_eq!(rgba8(pixels, 700, 500), [255, 0, 0, 255], "outside the dab");
            assert_eq!(doc.layer(id).unwrap().mask.as_ref().unwrap().surface.sample_channel(450, 300, 0), 1.0, "mask unchanged");
        }
    }
}

#[test]
fn explicit_single_component_targets_use_the_same_gray() {
    for k in 0..3 {
        for target in [json!({"color":k}), json!({"colors":[k]})] {
            let mut s = scene(8, false);
            s.execute("channel.target", json!({"channel":"composite"})).unwrap();
            let id = layer(&s);
            let mut p = params(20, 20);
            p["target"] = target;
            apply(&mut s, p, true, "Eraser");
            let mut expected = [255, 0, 0, 255];
            expected[k] = 118;
            assert_eq!(rgba8(surface(&s.active().unwrap().doc, id), 20, 20), expected);
        }
    }
}

#[test]
fn nonselected_channels_and_partial_alpha_keep_their_exact_bytes() {
    for k in 0..3 {
        let mut s = scene(8, false);
        let id = layer(&s);
        s.edit("Fixture partial alpha", |doc, _| {
            doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 64, 40), &[37.0 / 255.0, 83.0 / 255.0, 193.0 / 255.0, 91.0 / 255.0]);
            Ok(())
        })
        .unwrap();
        let original = rgba8(surface(&s.active().unwrap().doc, id), 20, 20);
        let mut p = params(20, 20);
        p["target"] = json!({"colors":[k]});
        apply(&mut s, p, true, "Eraser");
        let mut expected = original;
        expected[k] = 118;
        assert_eq!(rgba8(surface(&s.active().unwrap().doc, id), 20, 20), expected);
    }
}

#[test]
fn composite_still_erases_to_transparency() {
    for live in [false, true] {
        let mut s = scene(8, false);
        let id = layer(&s);
        s.execute("channel.target", json!({"channel":"composite"})).unwrap();
        apply(&mut s, params(20, 20), live, "Eraser");
        assert_eq!(rgba8(surface(&s.active().unwrap().doc, id), 20, 20)[3], 0);
        assert_eq!(rgba8(surface(&s.active().unwrap().doc, id), 50, 20), [255, 0, 0, 255]);
    }
}

#[test]
fn two_components_keep_the_background_components() {
    for live in [false, true] {
        let mut s = scene(8, false);
        let id = layer(&s);
        s.execute("channel.target", json!({"colors":[0,1]})).unwrap();
        apply(&mut s, params(20, 20), live, "Eraser");
        assert_eq!(rgba8(surface(&s.active().unwrap().doc, id), 20, 20), [0, 200, 0, 255]);
    }
}

#[test]
fn unmeasured_depths_keep_the_background_component() {
    for depth in [16, 32] {
        let mut s = scene(depth, false);
        let id = layer(&s);
        s.execute("channel.target", json!({"channel":"red"})).unwrap();
        apply(&mut s, params(20, 20), true, "Eraser");
        assert_eq!(rgba8(surface(&s.active().unwrap().doc, id), 20, 20), [0, 0, 0, 255]);
    }
}

#[test]
fn two_component_brush_and_single_component_clear_keep_their_behavior() {
    for clear in [false, true] {
        let mut s = scene(8, false);
        let id = layer(&s);
        if clear {
            s.execute("channel.target", json!({"channel":"red"})).unwrap();
        } else {
            // #17643 separately corrects ordinary Brush on one channel; use its unmeasured two-channel route.
            s.execute("channel.target", json!({"colors":[0,1]})).unwrap();
        }
        let mut p = params(20, 20);
        p["erase"] = json!(false);
        if clear {
            p["mode"] = json!("clear");
        }
        apply(&mut s, p, true, "Brush Tool");
        let expected = if clear { [0, 0, 0, 255] } else { [0, 200, 0, 255] };
        assert_eq!(rgba8(surface(&s.active().unwrap().doc, id), 20, 20), expected);
    }
}

#[test]
fn unmeasured_mask_alpha_and_non_rgb_targets_keep_the_original_background() {
    // #19633 separately changes RGB8/16 masks; protect only the unmeasured float targets here.
    let mut s = scene(32, false);
    s.execute("channel.new", json!({"name":"Alpha 1"})).unwrap();
    for target in [json!("mask"), json!({"channel":0})] {
        let p = json!({"erase":true,"target":target});
        let brush = BrushSettings { erase: true, ..BrushSettings::default() };
        let (_, actual, _) = stroke_target(&s, &p, brush, false).unwrap();
        assert_eq!(actual.color, crate::color_cmds::swatch_in_doc(&s, s.tools.background), "float mask/channel targets retain their existing conversion");
    }
    for mode in ["cmyk", "lab"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width":32,"height":32,"mode":mode,"depth":8})).unwrap();
        s.tools.background = [0.0, 200.0 / 255.0, 0.0, 1.0];
        let p = json!({"erase":true,"target":{"color":0}});
        let brush = BrushSettings { erase: true, ..BrushSettings::default() };
        let (_, actual, _) = stroke_target(&s, &p, brush, false).unwrap();
        assert_eq!(actual.color, crate::color_cmds::swatch_in_doc(&s, s.tools.background), "{mode}: unchanged conversion");
    }
}
