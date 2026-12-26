//! #28511: the Eraser writes the same grey into a group's mask and a smart filter mask as into a pixel layer's mask.
//! The expected levels are measured in the reference application, except where a case says it was not measured.

use craft_cms::Builtin;
use serde_json::json;

use crate::Session;
use crate::color_cmds::ColorExt;

const GREEN: [u8; 3] = [0, 200, 0];
const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// A document under Gray Gamma 2.2 whose active layer carries a white mask, and the stroke target that names the mask.
fn masked(mode: &str, depth: u32, target: &str) -> Session {
    let mut s = crate::session();
    s.color_mut().settings.working_gray = Builtin::GrayGamma22.id().into();
    let made = if mode == "duotone" { "grayscale" } else { mode };
    s.execute("file.new", json!({"width": 32, "height": 32, "mode": made, "depth": depth, "background": "white"})).unwrap();
    if mode == "duotone" {
        s.execute("image.mode.duotone", json!({"type": "duotone"})).unwrap();
    }
    if target == "mask" {
        s.execute("layer.new.group", json!({})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    } else {
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    }
    s
}

/// The lowest and highest level (of 255) in the middle of one Eraser click with the background colour `bg`.
fn erase(s: &mut Session, target: &str, bg: [u8; 3]) -> (f32, f32) {
    s.tools.background = [f32::from(bg[0]) / 255.0, f32::from(bg[1]) / 255.0, f32::from(bg[2]) / 255.0, 1.0];
    let p = json!({"points": [[12, 12]], "size": 13, "hardness": 1.0, "opacity": 1.0, "flow": 1.0, "erase": true, "target": target, "seed": 5});
    s.execute("paint.stroke", p.clone()).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Eraser"));
    let mask = crate::channel_cmds::read_target_surface(&st.doc, st.active_layer, &p).unwrap();
    let levels = (9..=15).flat_map(|y| (9..=15).map(move |x| (x, y))).map(|(x, y)| mask.sample_channel(x, y, 0) * 255.0);
    levels.fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
}

#[track_caller]
fn assert_flat((lo, hi): (f32, f32), want: f32, within: f32, what: &str) {
    assert!((lo - want).abs() <= within && (hi - want).abs() <= within, "{what}: want {want}, got {lo} to {hi}");
}

#[test]
fn group_and_filter_masks_take_the_layer_mask_level() {
    for target in ["mask", "filterMask"] {
        for depth in [8, 16] {
            for (bg, want) in [(GREEN, 118.0), (RED, 76.0), (BLUE, 28.0), ([200; 3], 200.0)] {
                let mut s = masked("rgb", depth, target);
                assert_flat(erase(&mut s, target, bg), want, 0.01, &format!("rgb/{depth} {target} {bg:?}"));
            }
        }
        for mode in ["grayscale", "cmyk", "lab"] {
            for (bg, want) in [(GREEN, 171.0), (RED, 129.0), (BLUE, 71.0)] {
                let mut s = masked(mode, 8, target);
                assert_flat(erase(&mut s, target, bg), want, 1.01, &format!("{mode} {target} {bg:?}"));
            }
        }
    }
}

/// Not measured in the reference: Duotone, 16-bit CMYK and a stroke a selection limits keep the plain luma of green.
#[test]
fn unmeasured_group_and_filter_mask_cases_keep_their_level() {
    for target in ["mask", "filterMask"] {
        for (mode, depth) in [("duotone", 8), ("cmyk", 16)] {
            assert_flat(erase(&mut masked(mode, depth, target), target, GREEN), 117.5, 1.0, &format!("{mode}/{depth} {target}"));
        }
        for (mode, bg, want) in [("rgb", BLUE, 29.0), ("cmyk", GREEN, 117.5)] {
            let mut s = masked(mode, 8, target);
            s.execute("select.all", json!({})).unwrap();
            assert_flat(erase(&mut s, target, bg), want, 1.0, &format!("{mode} {target} under a selection"));
        }
    }
}
