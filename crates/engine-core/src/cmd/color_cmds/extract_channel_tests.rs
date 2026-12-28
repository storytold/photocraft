//! #29064: Image › Mode › Grayscale with one channel active keeps that channel as the whole grey document.

use super::*;
use crate::channel_cmds::{ChannelTarget, ChannelView, color_count};
use photocraft_geom::Rect;

const SIZE: (i32, i32) = (60, 40);

/// A different value in each colour channel on the left of a white Background, an even square on "Top", and "Alpha 1" with a white square.
fn session(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": SIZE.0, "height": SIZE.1, "mode": mode, "depth": 8, "background": "white"})).unwrap();
    fill(&mut s, [0, 0, 20, 40], [0.8, 0.35, 0.1, 0.2]);
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    fill(&mut s, [10, 0, 20, 20], [0.5; 4]);
    s.execute("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 20})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "selection"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s
}

/// Writes `color`, one value per colour channel, into the active layer.
fn fill(s: &mut Session, [x, y, w, h]: [i32; 4], color: [f32; 4]) {
    s.edit("Pixels", |doc, active| {
        let mut px = color[..color_count(doc)].to_vec();
        px.push(1.0);
        let layer = active.and_then(|id| doc.layer_mut(id)).unwrap();
        layer.surface_mut().unwrap().fill_rect(Rect::new(x, y, x + w, y + h), &px);
        Ok(())
    })
    .unwrap();
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

/// The grey of the lone Background; every pixel must be opaque.
fn grey(s: &Session) -> Vec<f32> {
    let px = doc(s).background().and_then(Layer::surface).unwrap().read_region(doc(s).bounds());
    assert!(px.as_chunks::<2>().0.iter().all(|p| p[1] == 1.0));
    px.as_chunks::<2>().0.iter().map(|p| p[0]).collect()
}

/// The only channel is the picture, shown and active.
fn assert_lone_grey(s: &Session) {
    let st = s.active().unwrap();
    assert_eq!((st.doc.mode, st.doc.layer_count(), st.doc.channels.len()), (ColorMode::Grayscale, 1, 0));
    assert_eq!(st.channel_view, ChannelView::default());
    assert!(st.active_layer.is_some_and(|id| st.doc.is_background(id)));
    assert_eq!(embedded_profile(&st.doc).unwrap().color_space, ColorSpace::Gray);
}

fn max_diff(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

#[test]
fn an_active_alpha_channel_becomes_the_grey_document_in_one_undoable_step() {
    for mode in ["rgb", "cmyk", "lab"] {
        let mut s = session(mode);
        let alpha = doc(&s).channels[0].surface.read_region(doc(&s).bounds());
        assert!(alpha.contains(&0.0) && alpha.contains(&1.0));
        s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
        let (before, steps) = (doc(&s).clone(), s.active().unwrap().history.past_len());
        let reply = s.execute("image.mode.grayscale", json!({})).unwrap();
        assert_eq!(reply["extracted"], "Alpha 1");
        // The same fields as a conversion of the picture.
        assert_eq!(reply["intent"], "relative", "{mode}");
        assert_eq!(reply["bpc"], true, "{mode}");
        assert!(reply["profile"].is_string(), "{mode}");
        assert_lone_grey(&s);
        assert_eq!(grey(&s), alpha, "{mode}");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(*doc(&s), before, "{mode}");
        // As in the reference application, undo makes the composite active, not the extracted channel.
        assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Composite);
        s.execute("edit.redo", json!({})).unwrap();
        assert_lone_grey(&s);
        assert_eq!(grey(&s), alpha);
    }
}

/// A colour channel is the flattened picture's, with its samples kept: no conversion through the profiles.
#[test]
fn an_active_colour_channel_keeps_the_samples_of_the_flattened_picture() {
    for (mode, channel, index) in [("rgb", "red", 0), ("rgb", "blue", 2), ("cmyk", "magenta", 1), ("lab", "lightness", 0)] {
        let mut s = session(mode);
        let mut flat = doc(&s).clone();
        flatten_for_conversion(&mut flat, &mut None, "test").unwrap();
        let surface = flat.background().and_then(Layer::surface).unwrap();
        let n = surface.channels();
        // CMYK stores ink, and the panel shows tone.
        let tone = |v: f32| if mode == "cmyk" { 1.0 - v } else { v };
        let expected: Vec<f32> = surface.read_region(flat.bounds()).chunks_exact(n).map(|p| tone(p[index])).collect();
        s.execute("channel.target", json!({"channel": channel})).unwrap();
        s.execute("image.mode.grayscale", json!({})).unwrap();
        assert_lone_grey(&s);
        assert!(max_diff(&grey(&s), &expected) < 0.5 / 255.0, "{mode} {channel}");
    }
}

/// A spot channel stores ink; the grey picture shows it as the panel does, ink dark.
#[test]
fn an_active_spot_channel_reads_as_tone() {
    let mut s = session("rgb");
    s.execute("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 20})).unwrap();
    s.execute("channel.newSpot", json!({"name": "Ink"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    let index = doc(&s).channels.iter().position(|c| c.spot.is_some()).unwrap();
    let ink = doc(&s).channels[index].surface.read_region(doc(&s).bounds());
    assert!(ink.contains(&1.0) && ink.contains(&0.0));
    s.execute("channel.target", json!({"channel": "Ink"})).unwrap();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    assert_lone_grey(&s);
    let tone: Vec<f32> = ink.iter().map(|v| 1.0 - v).collect();
    assert_eq!(grey(&s), tone);
}

/// 32-bit samples are linear: they stay as they are and the profile is linear too.
#[test]
fn a_32_bit_channel_gets_a_linear_grey_profile() {
    let mut s = session("rgb");
    s.execute("image.mode.bits32", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    let alpha = doc(&s).channels[0].surface.read_region(doc(&s).bounds());
    s.execute("image.mode.grayscale", json!({})).unwrap();
    assert_lone_grey(&s);
    assert_eq!(grey(&s), alpha);
    let profile = embedded_profile(doc(&s)).unwrap();
    assert!(is_linear_variant_of(&profile, &s.color().working(ColorMode::Grayscale)));
}

/// The composite, several colour channels and a layer mask convert the picture and keep the alpha channel.
#[test]
fn other_targets_convert_the_whole_picture() {
    let convert = |prepare: &dyn Fn(&mut Session)| {
        let mut s = session("rgb");
        prepare(&mut s);
        let reply = s.execute("image.mode.grayscale", json!({"flatten": true})).unwrap();
        assert!(reply.get("extracted").is_none());
        assert_eq!((doc(&s).mode, doc(&s).channels.len()), (ColorMode::Grayscale, 1));
        s
    };
    let composite = grey(&convert(&|_| {}));
    let several = convert(&|s| drop(s.execute("channel.target", json!({"colors": [0, 1]})).unwrap()));
    assert_eq!(grey(&several), composite);
    let mask = convert(&|s| {
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": "layerMask"})).unwrap();
        assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::LayerMask);
    });
    assert_eq!(grey(&mask), composite);
}

/// Conditional Mode Change runs the same command and says which channel it kept.
#[test]
fn conditional_mode_change_names_the_channel_it_kept() {
    let mut s = session("rgb");
    s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    let reply = s.execute("file.automate.conditionalModeChange", json!({"from": "rgb", "to": "grayscale"})).unwrap();
    assert_eq!(reply["extracted"], "Alpha 1");
    assert_lone_grey(&s);
}
