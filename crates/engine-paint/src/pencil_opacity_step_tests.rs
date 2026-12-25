//! #28565: the Pencil's Opacity acts in steps of 1/255, so 50 % moves a pixel 128/255 of the way.

use photocraft_color::PixelFormat;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

const FOREGROUND: [f32; 4] = [220.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0];

/// A layer filled with 200,100,50 and an all-black alpha channel.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40, "depth": depth, "background": "white"})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#c86432"})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
    s.execute("channel.target", json!({"target": "composite"})).unwrap();
    s.tools.foreground = FOREGROUND;
    s
}

/// The clicked pixel of the layer, and the alpha channel's level there.
fn click(s: &mut Session, command: &str, target: Option<Value>, opacity: f64) -> ([f32; 4], f32) {
    let mut p = json!({"points": [[20, 20]], "size": 9, "hardness": 1, "flow": 1, "opacity": opacity, "seed": 3});
    if let Some(target) = target {
        p["target"] = target;
    }
    s.execute(command, p).unwrap();
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (layer.rgba(20, 20), st.doc.channels[0].surface.sample_channel(20, 20, 0))
}

/// How far a click at `opacity` moves the pixel towards what the same click paints at 100 %.
fn share(depth: u32, command: &str, target: Option<Value>, opacity: f64) -> f32 {
    let on_channel = target.as_ref().is_some_and(|t| t.get("channel").is_some());
    let pick = |(px, level): ([f32; 4], f32)| if on_channel { level } else { px[0] };
    let mut s = session(depth);
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let from = pick((layer.rgba(20, 20), st.doc.channels[0].surface.sample_channel(20, 20, 0)));
    let full = pick(click(&mut session(depth), command, target.clone(), 1.0));
    (pick(click(&mut s, command, target, opacity)) - from) / (full - from)
}

#[test]
fn the_pencil_moves_whole_steps_of_a_255th() {
    for depth in [16, 32] {
        for target in [None, Some(json!({"channel": 0})), Some(json!({"colors": [0, 1]}))] {
            for (opacity, step) in [(0.5, 128.0), (0.25, 64.0), (0.1, 26.0), (1.0, 255.0)] {
                let got = share(depth, "paint.pencil", target.clone(), opacity);
                assert!((got - step / 255.0).abs() < 4e-4, "{depth} bit, {target:?} at {opacity}: {got}, not {}", step / 255.0);
            }
        }
        let brush = share(depth, "paint.stroke", None, 0.5);
        assert!((brush - 0.5).abs() < 4e-4, "{depth} bit: the Brush keeps its opacity, {brush}");
    }
}

#[test]
fn the_measured_levels() {
    let level = |v: f32| (v * 255.0).round() as i32;
    let (_, alpha) = click(&mut session(8), "paint.pencil", Some(json!({"channel": 0})), 0.5);
    assert_eq!(level(alpha), 44, "RGB/8 alpha channel, from black");
    let (px, _) = click(&mut session(16), "paint.pencil", Some(json!({"colors": [0, 1]})), 0.5);
    for (got, want) in px.iter().zip([53979.0, 16670.0]) {
        assert!((got * 65535.0 - want).abs() <= 2.0, "RGB/16, Red and Green: {}, not {want}", got * 65535.0);
    }
}

/// In Indexed Color and Bitmap documents the Pencil paints a pixel fully or not at all (#17557), from
/// half of Opacity times selection up. 70 % of 182/255 is just below half, 179/255 of it just above.
#[test]
fn the_switch_in_indexed_and_bitmap_documents_takes_the_opacity_as_set() {
    let exact = json!({"palette": "exact", "forced": "none", "dither": "none"});
    let indexed = vec![("image.mode.indexedColor", exact)];
    let bitmap = vec![("image.mode.grayscale", json!({})), ("image.mode.bitmap", json!({"method": "threshold"}))];
    for conversion in [indexed, bitmap] {
        for (covered, paints) in [(182.0, false), (183.0, true)] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 40, "height": 40, "background": "white"})).unwrap();
            s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4, "antiAlias": false})).unwrap();
            s.execute("edit.fill", json!({"contents": "color", "color": "#000000"})).unwrap();
            for (command, p) in &conversion {
                s.execute(command, p.clone()).unwrap();
            }
            s.edit("select", |doc, _| {
                let mut selection = Surface::new(PixelFormat::GRAY8);
                selection.fill_rect(doc.bounds(), &[covered / 255.0]);
                doc.selection = Some(selection);
                Ok(())
            })
            .unwrap();
            s.execute("paint.pencil", json!({"points": [[20, 20]], "size": 9, "hardness": 1, "opacity": 0.7, "color": "#000000"})).unwrap();
            let st = s.active().unwrap();
            let px = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(20, 20);
            assert_eq!(px, if paints { [0.0, 0.0, 0.0, 1.0] } else { [1.0; 4] }, "{conversion:?}, selected by {covered}/255");
        }
    }
}
