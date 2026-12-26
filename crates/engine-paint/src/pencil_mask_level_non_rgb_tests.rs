//! #28556: on a layer mask, an alpha channel or in Quick Mask of a CMYK, Lab or Grayscale document the Pencil
//! writes its colour's level in the working gray space (Grayscale: in the document's own gray profile), and
//! linear in 32 bit. The expected levels are measured in the reference application.

use craft_cms::Builtin;
use serde_json::{Value, json};

use super::LiveStroke;
use crate::Session;
use crate::color_cmds::ColorExt;

const TARGETS: [&str; 3] = ["layer mask", "alpha channel", "quick mask"];
const COLOURS: [[u8; 3]; 6] = [[128, 128, 128], [200, 200, 200], [220, 30, 30], [0, 200, 0], [0, 0, 255], [30, 120, 200]];
const DOT_GAIN_8: [f32; 6] = [105.0, 186.0, 92.0, 153.0, 51.0, 93.0];
const DOT_GAIN_16: [f32; 6] = [27112.0, 47777.0, 23574.0, 39445.0, 13048.0, 23830.0];
const GAMMA_8: [f32; 6] = [127.0, 199.0, 114.0, 171.0, 71.0, 115.0];
const GAMMA_16: [f32; 6] = [32638.0, 51059.0, 29226.0, 43887.0, 18318.0, 29476.0];
const LINEAR_32: [f32; 6] = [0.2159, 0.5776, 0.1693, 0.4141, 0.0606, 0.1725];

fn rgb(c: [u8; 3]) -> [f32; 4] {
    let [r, g, b] = c.map(|v| f32::from(v) / 255.0);
    [r, g, b, 1.0]
}

/// A document made under the working gray `gray`, with `target` ready to paint on, and the stroke's `target`.
fn session(mode: &str, depth: u32, gray: Builtin, target: &str) -> (Session, Value) {
    let mut s = crate::session();
    s.color_mut().settings.working_gray = gray.id().into();
    s.execute("file.new", json!({"width": 32, "height": 32, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    let param = match target {
        "alpha channel" => {
            s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
            json!({"channel": 0})
        }
        "quick mask" => {
            s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
            json!("quickMask")
        }
        _ => {
            s.execute(if target == "group mask" { "layer.new.group" } else { "layer.new.layer" }, json!({})).unwrap();
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            json!("mask")
        }
    };
    (s, param)
}

/// The middle of the stroke, as `doc` stores it on the target.
fn sample(s: &Session, doc: &photocraft_doc::Document, param: &Value) -> f32 {
    crate::channel_cmds::read_target_surface(doc, s.active().unwrap().active_layer, &json!({"target": param})).unwrap().sample_channel(12, 12, 0)
}

/// One Pencil click; the live stroke must show what the command commits.
fn click(s: &mut Session, param: &Value, auto_erase: bool) -> f32 {
    click_with(s, param, json!({"points": [[12, 12]], "size": 9, "target": param, "autoErase": auto_erase}))
}

/// [`click`] with the command's own params `p`.
fn click_with(s: &mut Session, param: &Value, p: Value) -> f32 {
    let live = LiveStroke::begin_with(s, "paint.pencil", &p).unwrap();
    let preview = sample(s, &live.doc, param);
    s.execute("paint.pencil", p).unwrap();
    let committed = sample(s, &s.active().unwrap().doc, param);
    assert_eq!(preview, committed, "live and committed pixels");
    committed
}

/// Every colour writes `want`, given in units of `1 / full`, within `tolerance` units; the targets take turns.
#[track_caller]
fn assert_levels(mode: &str, depth: u32, gray: Builtin, want: [f32; 6], full: f32, tolerance: f32) {
    for (i, (colour, want)) in COLOURS.into_iter().zip(want).enumerate() {
        let target = TARGETS[i % 3];
        let (mut s, param) = session(mode, depth, gray, target);
        s.tools.foreground = rgb(colour);
        let got = click(&mut s, &param, false) * full;
        assert!((got - want).abs() <= tolerance, "{mode}/{depth}, {}, {target}, {colour:?}: want {want}, got {got}", gray.id());
    }
}

#[test]
fn eight_bit_levels_follow_the_working_gray() {
    for mode in ["cmyk", "lab", "grayscale"] {
        assert_levels(mode, 8, Builtin::DotGain20Compat, DOT_GAIN_8, 255.0, 1.01);
        assert_levels(mode, 8, Builtin::GrayGamma22, GAMMA_8, 255.0, 1.01);
    }
}

#[test]
fn sixteen_bit_levels_keep_their_full_depth() {
    for mode in ["cmyk", "lab", "grayscale"] {
        // The built-in Dot Gain curve itself is up to about half an 8-bit level off the measured one.
        assert_levels(mode, 16, Builtin::DotGain20Compat, DOT_GAIN_16, 65535.0, 128.0);
        assert_levels(mode, 16, Builtin::GrayGamma22, GAMMA_16, 65535.0, 10.0);
    }
}

#[test]
fn grayscale_32_bit_levels_are_linear_with_any_working_gray() {
    for gray in [Builtin::DotGain20Compat, Builtin::GrayGamma22] {
        assert_levels("grayscale", 32, gray, LINEAR_32, 1.0, 0.0005);
    }
}

/// Under another working gray a tagged Grayscale document keeps the levels of its own profile; CMYK and Lab follow.
#[test]
fn only_grayscale_documents_keep_their_own_gray_profile() {
    for (mode, want) in [("grayscale", GAMMA_8), ("cmyk", DOT_GAIN_8), ("lab", DOT_GAIN_8)] {
        for target in TARGETS {
            let (mut s, param) = session(mode, 8, Builtin::GrayGamma22, target);
            if mode == "grayscale" {
                s.execute("edit.assignProfile", json!({"profile": Builtin::GrayGamma22.id()})).unwrap();
            }
            s.color_mut().settings.working_gray = Builtin::DotGain20Compat.id().into();
            s.tools.foreground = rgb(COLOURS[2]);
            let got = click(&mut s, &param, false) * 255.0;
            assert!((got - want[2]).abs() <= 1.01, "{mode}, {target}: want {}, got {got}", want[2]);
        }
    }
}

#[test]
fn auto_erase_switches_between_the_levels_of_both_colours() {
    for (mode, depth) in [("cmyk", 8), ("cmyk", 16), ("lab", 8), ("lab", 16), ("grayscale", 8), ("grayscale", 16), ("grayscale", 32)] {
        for target in TARGETS {
            let (mut s, param) = session(mode, depth, Builtin::DotGain20Compat, target);
            (s.tools.foreground, s.tools.background) = (rgb([0, 0, 255]), rgb([0, 200, 0]));
            let blue = click(&mut s, &param, false);
            let what = format!("{mode}/{depth}, {target}");
            let green = click(&mut s, &param, true);
            assert!(green > blue + 0.2, "{what}: {blue} then {green}");
            assert_eq!(click(&mut s, &param, true), blue, "{what}: back to the foreground");
            // After a swap the stroke starts on the level the background was painted with.
            click(&mut s, &param, true);
            (s.tools.foreground, s.tools.background) = (s.tools.background, s.tools.foreground);
            assert_eq!(click(&mut s, &param, true), blue, "{what}: swapped");
        }
    }
}

/// Color Dynamics works on the colours as picked, and each result takes the target's grey (RGB documents too).
#[test]
fn color_dynamics_runs_on_the_picked_colours_before_they_take_the_grey() {
    let dynamics = |purity: f32, auto_erase: bool, param: &Value| {
        json!({"points": [[12, 12]], "size": 9, "target": param, "autoErase": auto_erase,
            "brush": {"colorDynamics": {"enabled": true, "purity": purity}}})
    };
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("cmyk", 8), ("lab", 16), ("grayscale", 32)] {
        for target in TARGETS {
            let (mut s, param) = session(mode, depth, Builtin::DotGain20Compat, target);
            let what = format!("{mode}/{depth}, {target}");
            (s.tools.foreground, s.tools.background) = (rgb([0, 200, 0]), rgb([0, 200, 0]));
            let green = click(&mut s, &param, false);
            s.tools.foreground = rgb([0, 0, 255]);
            let blue = click(&mut s, &param, false);
            // Purity -100 % leaves the picked blue white; its grey would have stayed as it is.
            let got = click_with(&mut s, &param, dynamics(-1.0, false, &param));
            assert!((got - 1.0).abs() <= 0.005, "{what}: desaturated blue is {got}");
            // Nothing to vary: the plain levels, and Auto Erase still switches between them.
            for (auto_erase, want) in [(false, blue), (true, green), (true, blue)] {
                let got = click_with(&mut s, &param, dynamics(0.0, auto_erase, &param));
                assert!((got - want).abs() <= 0.0002, "{what}, auto erase {auto_erase}: want {want}, got {got}");
            }
        }
    }
}

#[test]
fn cmyk_and_lab_in_32_bit_keep_the_channel_conversion() {
    // Not measured, so the plain luma stays.
    let luma = photocraft_color::convert::rgb_to_gray([0.0, 0.0, 1.0]);
    for mode in ["cmyk", "lab"] {
        for target in TARGETS {
            let (mut s, param) = session(mode, 32, Builtin::DotGain20Compat, target);
            s.tools.foreground = rgb([0, 0, 255]);
            let got = click(&mut s, &param, false);
            assert!((got - luma).abs() <= 0.0002, "{mode}/32, {target}: want {luma}, got {got}");
        }
    }
}

#[test]
fn a_group_mask_keeps_the_channel_conversion() {
    // Not measured, so the plain luma stays.
    let (mut s, param) = session("cmyk", 16, Builtin::DotGain20Compat, "group mask");
    s.tools.foreground = rgb([0, 0, 255]);
    let luma = photocraft_color::convert::rgb_to_gray([0.0, 0.0, 1.0]);
    let got = click(&mut s, &param, false);
    assert!((got - luma).abs() <= 2.0 / 65535.0, "want {luma}, got {got}");
}
