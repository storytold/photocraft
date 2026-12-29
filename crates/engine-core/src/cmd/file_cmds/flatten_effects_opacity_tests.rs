//! Flatten All Layer Effects bakes opacity, while Flatten All Masks leaves it live (#30009).

use photocraft_color::BlendMode;
use photocraft_doc::Layer;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

fn active(s: &Session) -> &Layer {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn styled(fill: bool, blend: BlendMode, opacity: f32, fill_opacity: f32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24, "background": "white"})).unwrap();
    if fill {
        s.execute("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
    } else {
        s.execute("layer.new.layer", json!({})).unwrap();
        crate::tests::fill_active(&mut s, Some(Rect::new(6, 6, 18, 18)), "#ff0000");
    }
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#0000ff"})).unwrap();
    s.edit("Blending", |doc, id| {
        let l = doc.layer_mut(id.unwrap()).unwrap();
        l.blend = blend;
        l.opacity = opacity;
        l.fill_opacity = fill_opacity;
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn normal_pixel_and_fill_layers_keep_their_appearance_with_opacity_in_the_pixels() {
    for fill in [false, true] {
        let mut s = styled(fill, BlendMode::Normal, 0.3, 1.0);
        let before = photocraft_compose::flatten(&s.active().unwrap().doc);
        s.execute("file.scripts.flattenAllLayerEffects", json!({})).unwrap();
        let layer = active(&s);
        assert_eq!(layer.opacity, 1.0);
        let alpha = layer.surface().unwrap().pixel(12, 12)[3];
        assert!((alpha - 0.3).abs() <= 1.0 / 255.0, "fill layer {fill}, alpha {alpha}");
        let after = photocraft_compose::flatten(&s.active().unwrap().doc);
        for (p, q) in before.px.iter().zip(after.px.iter()) {
            assert!((0..4).all(|c| (p[c] - q[c]).abs() <= 1.0 / 255.0 + f32::EPSILON), "fill layer {fill}, {p:?} became {q:?}");
        }
    }
}

#[test]
fn flattening_a_multiply_layer_bakes_the_fill_and_stroke_and_undo_restores_the_style() {
    let mut s = styled(false, BlendMode::Multiply, 0.7, 0.5);
    let old = active(&s).clone();
    s.execute("file.scripts.flattenAllLayerEffects", json!({})).unwrap();
    let layer = active(&s);
    assert_eq!((layer.blend, layer.opacity, layer.fill_opacity), (BlendMode::Normal, 1.0, 1.0));
    assert!(layer.effects.items.is_empty());
    let pixels = layer.surface().unwrap();
    for (x, alpha) in [(12, old.opacity * old.fill_opacity), (4, old.opacity)] {
        let pixel = pixels.pixel(x, 12);
        assert!((pixel[3] - alpha).abs() <= 1.0 / 255.0, "column {x}, {pixel:?}");
    }
    assert!(s.undo());
    assert_eq!(active(&s), &old);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("file.scripts.flattenAllMasks", json!({})).unwrap();
    let masked = active(&s);
    assert!(masked.mask.is_none());
    assert_eq!((masked.blend, masked.opacity, masked.fill_opacity), (old.blend, old.opacity, old.fill_opacity));
    assert_eq!(masked.surface().unwrap().pixel(12, 12)[3], old.surface().unwrap().pixel(12, 12)[3]);
}

fn composite(s: &Session) -> Vec<[f32; 4]> {
    let doc = &s.active().unwrap().doc;
    photocraft_compose::render(doc, doc.bounds()).px.clone()
}

fn same_picture(before: &[[f32; 4]], after: &[[f32; 4]], what: &str) {
    assert_eq!(before.len(), after.len(), "{what}");
    for (p, q) in before.iter().zip(after) {
        assert!((0..4).all(|c| (p[c] - q[c]).abs() <= 1.0 / 255.0 + f32::EPSILON), "{what}: {p:?} became {q:?}");
    }
}

/// A document with a 30% opaque, stroked video layer of two painted frames, showing frame 1.
fn styled_video_session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24, "background": "white"})).unwrap();
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    s.execute("layer.videoLayers.insertBlankFrame", json!({})).unwrap();
    s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(6, 6, 18, 18)), "#ff0000");
    s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(4, 4, 14, 14)), "#00ff00");
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#0000ff"})).unwrap();
    s.edit("Blending", |doc, id| {
        doc.layer_mut(id.unwrap()).unwrap().opacity = 0.3;
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn a_styled_video_layer_looks_the_same_on_every_frame_after_flattening_and_undo_restores_it() {
    let mut s = styled_video_session();
    let old = active(&s).clone();
    let frames = [0, 1, 0, 1];
    let before: Vec<_> = frames
        .iter()
        .map(|&f| {
            s.execute("timeline.setFrame", json!({"frame": f})).unwrap();
            composite(&s)
        })
        .collect();
    assert_ne!(before[0], before[1]);

    s.execute("file.scripts.flattenAllLayerEffects", json!({})).unwrap();
    assert_eq!((active(&s).opacity, active(&s).blend), (1.0, BlendMode::Normal));
    assert!(active(&s).effects.items.is_empty());
    // Playing back across the frames shows each as it looked, not at full opacity.
    for (&f, shown) in frames.iter().zip(&before) {
        s.execute("timeline.setFrame", json!({"frame": f})).unwrap();
        same_picture(shown, &composite(&s), &format!("frame {f}"));
    }

    assert!(s.undo());
    assert_eq!(active(&s), &old);
    for (&f, shown) in frames.iter().zip(&before) {
        s.execute("timeline.setFrame", json!({"frame": f})).unwrap();
        same_picture(shown, &composite(&s), &format!("undone, frame {f}"));
    }
}

#[test]
fn a_styled_video_layer_showing_its_original_footage_looks_the_same_after_flattening_and_undo() {
    let mut s = styled_video_session();
    // The layer's footage: a copy of the painted frames, shown instead of the altered ones.
    s.edit("Original footage", |doc, id| {
        crate::video_cmds::store(doc);
        let v = doc.layer_mut(id.unwrap()).unwrap().video.as_mut().unwrap();
        v.original_frames = Some(v.frames.clone());
        v.show_altered = false;
        crate::video_cmds::sync(doc);
        Ok(())
    })
    .unwrap();
    let old = active(&s).clone();
    let frames = [0, 1, 0, 1];
    let before: Vec<_> = frames
        .iter()
        .map(|&f| {
            s.execute("timeline.setFrame", json!({"frame": f})).unwrap();
            composite(&s)
        })
        .collect();
    assert_ne!(before[0], before[1]);

    s.execute("file.scripts.flattenAllLayerEffects", json!({})).unwrap();
    let layer = active(&s);
    assert_eq!((layer.opacity, layer.blend), (1.0, BlendMode::Normal));
    assert!(!layer.video.as_ref().unwrap().show_altered);
    // The original footage holds the opacity too: it is what shows with the altered video hidden.
    for (&f, shown) in frames.iter().zip(&before) {
        s.execute("timeline.setFrame", json!({"frame": f})).unwrap();
        same_picture(shown, &composite(&s), &format!("original footage, frame {f}"));
    }

    assert!(s.undo());
    assert_eq!(active(&s), &old);
    for (&f, shown) in frames.iter().zip(&before) {
        s.execute("timeline.setFrame", json!({"frame": f})).unwrap();
        same_picture(shown, &composite(&s), &format!("undone, original footage, frame {f}"));
    }
}

#[test]
fn a_partly_opaque_knockout_layer_is_left_as_it_is_and_reported_skipped() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    crate::tests::fill_active(&mut s, None, "#00ff00");
    s.execute("layer.new.layer", json!({})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(6, 6, 18, 18)), "#ff0000");
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#0000ff"})).unwrap();
    s.edit("Blending", |doc, id| {
        let l = doc.layer_mut(id.unwrap()).unwrap();
        l.opacity = 0.5;
        l.advanced.knockout = photocraft_doc::Knockout::Deep;
        Ok(())
    })
    .unwrap();
    let (old, before) = (active(&s).clone(), composite(&s));
    let result = s.execute("file.scripts.flattenAllLayerEffects", json!({})).unwrap();
    assert_eq!((result["flattened"].as_u64(), result["skipped"].as_u64()), (Some(0), Some(1)));
    assert_eq!(active(&s), &old);
    same_picture(&before, &composite(&s), "knockout layer");

    // At full opacity and Normal there is nothing to reset: it flattens as before.
    s.edit("Blending", |doc, id| {
        doc.layer_mut(id.unwrap()).unwrap().opacity = 1.0;
        Ok(())
    })
    .unwrap();
    let result = s.execute("file.scripts.flattenAllLayerEffects", json!({})).unwrap();
    assert_eq!((result["flattened"].as_u64(), result["skipped"].as_u64()), (Some(1), Some(0)));
}

#[test]
fn an_effects_render_past_the_compositor_limit_is_refused_and_changes_nothing() {
    // The canvas is exactly at the limit; the bake area with its 256 px margin is not.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32768, "height": 32768, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(6, 6, 18, 18)), "#ff0000");
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#0000ff"})).unwrap();
    let (old, steps) = (active(&s).clone(), s.active().unwrap().history.past_len());
    let err = s.execute("file.scripts.flattenAllLayerEffects", json!({})).unwrap_err().to_string();
    assert!(err.contains("cannot be flattened"), "{err}");
    assert_eq!(active(&s), &old);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}
