//! #17704: erasing on a layer mask, adjustment-layer mask, alpha channel (Masked Areas), or Quick
//! Mask in an 8- or 16-bit RGB document writes the background colour's flat reference grey level
//! (`0,200,0` -> 118, `0,0,255` -> 28, `255,0,0` -> 76, neutral greys unchanged), not a dithered
//! Rec. 601 mix of 117 and 118. Erasing a pixel layer is unchanged.

use serde_json::{Value, json};

use crate::Session;

fn rgb(c: [u8; 3]) -> [f32; 4] {
    [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0]
}

fn erase_params(target: Value) -> Value {
    json!({"points": [[20, 20]], "size": 13, "hardness": 1.0, "opacity": 1.0, "flow": 1.0, "erase": true, "target": target, "seed": 5})
}

fn level8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Every pixel in the 3×3 centre around `(20, 20)` read as an 8-bit level (0..=255).
fn centre_3x3(read: impl Fn(i32, i32) -> f32) -> [u8; 9] {
    let mut out = [0u8; 9];
    let mut i = 0;
    for y in 19..=21 {
        for x in 19..=21 {
            out[i] = level8(read(x, y));
            i += 1;
        }
    }
    out
}

fn make_doc(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40, "mode": "rgb", "depth": depth, "background": "white"})).unwrap();
    s
}

#[derive(Clone, Copy, Debug)]
enum MaskKind {
    LayerMask,
    AdjustmentMask,
    AlphaChannel,
    QuickMask,
}

impl MaskKind {
    const ALL: [Self; 4] = [Self::LayerMask, Self::AdjustmentMask, Self::AlphaChannel, Self::QuickMask];

    fn setup_and_erase(self, depth: u32, bg: [u8; 3]) -> (Session, [u8; 9]) {
        let mut s = make_doc(depth);
        match self {
            Self::LayerMask => {
                s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
                s.tools.foreground = rgb([255, 0, 0]);
                s.execute("edit.fill", json!({"contents": "foreground"})).unwrap();
                s.execute("layer.layerMask.revealAll", json!({})).unwrap();
                s.tools.foreground = rgb([0, 0, 0]);
                s.tools.background = rgb(bg);
                s.execute("paint.stroke", erase_params(json!("mask"))).unwrap();
                let st = s.active().unwrap();
                let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
                // Layer's red pixels and alpha are not touched.
                let px = layer.surface().unwrap().rgba(20, 20);
                assert_eq!([level8(px[0]), level8(px[1]), level8(px[2]), level8(px[3])], [255, 0, 0, 255]);
                let vals = centre_3x3(|x, y| layer.mask.as_ref().unwrap().surface.sample_channel(x, y, 0));
                (s, vals)
            }
            Self::AdjustmentMask => {
                s.execute("layer.newAdjustmentLayer.levels", json!({})).unwrap();
                if s.active().unwrap().doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().mask.is_none() {
                    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
                }
                s.tools.foreground = rgb([0, 0, 0]);
                s.tools.background = rgb(bg);
                s.execute("paint.stroke", erase_params(json!("mask"))).unwrap();
                let st = s.active().unwrap();
                let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
                let vals = centre_3x3(|x, y| layer.mask.as_ref().unwrap().surface.sample_channel(x, y, 0));
                (s, vals)
            }
            Self::AlphaChannel => {
                s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
                s.tools.foreground = rgb([0, 0, 0]);
                s.tools.background = rgb(bg);
                s.execute("paint.stroke", erase_params(json!({"channel": 0}))).unwrap();
                let st = s.active().unwrap();
                let vals = centre_3x3(|x, y| st.doc.channels[0].surface.sample_channel(x, y, 0));
                (s, vals)
            }
            Self::QuickMask => {
                s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
                // Quick Mask keeps its own swatch pair: set colours after entering Quick Mask.
                s.tools.foreground = rgb([0, 0, 0]);
                s.tools.background = rgb(bg);
                s.execute("paint.stroke", erase_params(json!("quickMask"))).unwrap();
                let st = s.active().unwrap();
                let vals = centre_3x3(|x, y| st.doc.quick_mask.as_ref().unwrap().surface.sample_channel(x, y, 0));
                (s, vals)
            }
        }
    }
}

#[test]
fn eraser_writes_flat_reference_gray_on_masks_and_channels() {
    let cases =
        [([0, 200, 0], 118), ([0, 0, 255], 28), ([255, 0, 0], 76), ([128, 128, 128], 128), ([200, 200, 200], 200), ([0, 0, 0], 0), ([255, 255, 255], 255)];
    for kind in MaskKind::ALL {
        for (bg, want) in cases {
            let (s, vals) = kind.setup_and_erase(8, bg);
            assert_eq!(vals, [want; 9], "{kind:?} RGB/8 bg={bg:?}: expected flat {want}, got {vals:?}");
            let st = s.active().unwrap();
            assert_eq!(st.history.entries().last().map(String::as_str), Some("Eraser"));
        }
    }
}

#[test]
fn eraser_writes_reference_gray_on_sixteen_bit_masks_and_channels() {
    for kind in MaskKind::ALL {
        for (bg, want) in [([0, 200, 0], 118), ([0, 0, 255], 28), ([255, 0, 0], 76)] {
            let (_s, vals) = kind.setup_and_erase(16, bg);
            assert_eq!(vals, [want; 9], "{kind:?} RGB/16 bg={bg:?}: expected flat {want}, got {vals:?}");
        }
    }
}

#[test]
fn eraser_on_pixel_layer_is_unchanged() {
    let mut s = make_doc(8);
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.tools.foreground = rgb([255, 0, 0]);
    s.execute("edit.fill", json!({"contents": "foreground"})).unwrap();
    s.tools.background = rgb([0, 200, 0]);
    s.execute("paint.stroke", erase_params(json!("pixels"))).unwrap();
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(layer.surface().unwrap().rgba(20, 20)[3], 0.0, "erasing a pixel layer still clears alpha");
}

#[test]
fn eraser_limited_by_a_selection_keeps_the_channel_conversion() {
    // Not measured in #17704: a stroke a selection limits keeps today's conversion, so blue
    // 0,0,255 writes the channel's own grey, not the flat reference 28.
    let bg = [0, 0, 255];
    let exact = photocraft_color::convert::rgb_to_gray([0.0, 0.0, 1.0]) * 255.0;
    let today = level8(exact / 255.0);
    assert_ne!(today, 28, "the two conversions must differ for this check to mean anything");
    for depth in [8, 16] {
        let mut s = make_doc(depth);
        s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
        s.execute("select.all", json!({})).unwrap();
        s.tools.foreground = rgb([0, 0, 0]);
        s.tools.background = rgb(bg);
        s.execute("paint.stroke", erase_params(json!({"channel": 0}))).unwrap();
        let st = s.active().unwrap();
        let vals = centre_3x3(|x, y| st.doc.channels[0].surface.sample_channel(x, y, 0));
        if depth == 16 {
            assert_eq!(vals, [today; 9], "RGB/{depth} alpha channel under a selection: {vals:?}");
        } else {
            // An 8-bit stroke is dithered as it is quantised (each stroke with its own noise,
            // #9156), so a grey between two levels rounds to either neighbour: every pixel is
            // one of the two levels around the exact grey, and never the flat reference 28.
            let (lo, hi) = (exact.floor() as u8, exact.ceil() as u8);
            for v in vals {
                assert!(v == lo || v == hi, "RGB/{depth} alpha channel under a selection: {vals:?} (exact {exact})");
                assert_ne!(v, 28, "RGB/{depth} alpha channel under a selection took the flat reference: {vals:?}");
            }
        }
    }
}

#[test]
fn a_neutral_grey_between_eight_bit_levels_is_not_snapped() {
    // A 16-bit background grey such as 300/65535 lies between two 8-bit levels; only coloured
    // backgrounds take the flat 8-bit reference level.
    let g = 300.0 / 65535.0;
    assert_eq!(super::mask_rgb_gray([g, g, g, 1.0]), [g, g, g, 1.0]);
    let blue = super::mask_rgb_gray(rgb([0, 0, 255]));
    assert_ne!(blue[0], 0.0, "a coloured background still becomes its grey level");
}
