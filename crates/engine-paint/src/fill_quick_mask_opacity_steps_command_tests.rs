//! Edit › Fill below 100 % into the Quick Mask of a 16- or 32-bit RGB document blends in 1/255 opacity steps, as the
//! reference application measures: Black at 50 % leaves 127/255, not 127.5 (#28218). Every other target keeps its values.

use crate::Session;
use serde_json::{Value, json};

fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

/// The Quick Mask after `fill` over its white (nothing selected is masked white here), on the 0..255 scale.
fn filled(mode: &str, depth: u32, fill: Value) -> (Session, f32) {
    let mut s = session(mode, depth);
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("edit.fill", json!({"contents": "white"})).unwrap();
    s.execute("edit.fill", fill).unwrap();
    let got = s.active().unwrap().doc.quick_mask.as_ref().unwrap().surface.pixel(8, 8)[0] * 255.0;
    (s, got)
}

/// One 16-bit step on the 0..255 scale.
const STEP: f32 = 255.0 / 32768.0;

#[test]
fn rgb_16_and_32_bit_match_the_measured_values() {
    for depth in [16, 32] {
        for (opacity, want) in [(50, 127.0), (25, 191.0)] {
            let (_, got) = filled("rgb", depth, json!({"contents": "black", "opacity": opacity}));
            assert!((got - want).abs() <= STEP, "RGB/{depth}, Black at {opacity} %: {got}, the reference leaves {want}");
        }
    }
    let (_, got) = filled("rgb", 16, json!({"contents": "color", "color": "#c81e1e", "opacity": 50}));
    assert!((got - 167.661).abs() <= STEP, "RGB/16, (200,30,30) at 50 %: {got}");
}

#[test]
fn leaving_quick_mask_selects_127() {
    for depth in [16, 32] {
        let (mut s, _) = filled("rgb", depth, json!({"contents": "black", "opacity": 50}));
        s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
        let sel = s.active().unwrap().doc.selection.as_ref().unwrap().pixel(8, 8)[0] * 255.0;
        assert_eq!(sel.round(), 127.0, "RGB/{depth}: selection {sel}");
    }
}

#[test]
fn unmeasured_quick_masks_and_8_bit_keep_their_values() {
    for (opacity, want) in [(50, 127.0), (25, 191.0)] {
        let (_, got) = filled("rgb", 8, json!({"contents": "black", "opacity": opacity}));
        assert!((got - want).abs() < 0.01, "RGB/8 at {opacity} %: {got}");
    }
    let (_, gray) = filled("grayscale", 16, json!({"contents": "black", "opacity": 50}));
    assert!((gray - 127.5).abs() <= STEP, "Grayscale/16: {gray}");
    let (_, multiply) = filled("rgb", 16, json!({"contents": "black", "opacity": 50, "mode": "multiply"}));
    assert!((multiply - 127.5).abs() <= STEP, "RGB/16 Multiply: {multiply}");
}

#[test]
fn layers_masks_and_alpha_channels_keep_the_exact_opacity() {
    for depth in [16, 32] {
        let fill = |target: Value| {
            let mut p = json!({"contents": "black", "opacity": 50});
            p.as_object_mut().unwrap().extend(target.as_object().unwrap().clone());
            p
        };
        let mut s = session("rgb", depth);
        s.execute("edit.fill", fill(json!({}))).unwrap();
        let layer = s.active().unwrap().doc.layers[0].surface().unwrap().pixel(8, 8)[0] * 255.0;
        assert!((layer - 127.5).abs() <= STEP, "RGB/{depth} layer: {layer}");

        s.edit("seed", |doc, _| {
            let format = photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Grayscale, doc.depth, false);
            let mut white = photocraft_raster::Surface::new(format);
            white.fill_rect(doc.bounds(), &[1.0]);
            doc.channels.push(photocraft_doc::AlphaChannel::new("Alpha 1", white));
            Ok(())
        })
        .unwrap();
        s.execute("edit.fill", fill(json!({"target": {"channel": 0}}))).unwrap();
        let alpha = s.active().unwrap().doc.channels[0].surface.pixel(8, 8)[0] * 255.0;
        assert!((alpha - 127.5).abs() <= STEP, "RGB/{depth} alpha channel: {alpha}");

        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("edit.fill", fill(json!({"target": "mask"}))).unwrap();
        let st = s.active().unwrap();
        let mask = st.doc.layers.iter().find_map(|l| l.mask.as_ref()).unwrap().surface.pixel(8, 8)[0] * 255.0;
        assert!((mask - 127.5).abs() <= STEP, "RGB/{depth} layer mask: {mask}");
    }
}
