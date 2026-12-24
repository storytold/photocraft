//! #28557: with one colour channel targeted the Pencil writes a grey level into it, in 16- and 32-bit RGB, CMYK
//! and Lab as in 8-bit RGB. The expected levels are measured in the reference application.

use craft_cms::Builtin;
use serde_json::{Value, json};

use super::LiveStroke;
use crate::Session;
use crate::color_cmds::ColorExt;

const COLOURS: [[u8; 3]; 3] = [[220, 30, 30], [30, 120, 200], [0, 0, 0]];
/// What the channels hold before the stroke; no measured level is near it.
const FILL: [u8; 3] = [200, 180, 220];

fn rgb(c: [u8; 3]) -> [f32; 4] {
    let [r, g, b] = c.map(|v| f32::from(v) / 255.0);
    [r, g, b, 1.0]
}

/// A layer filled with [`FILL`] at half opacity, `targets` targeted and `colour` in the foreground.
fn session(mode: &str, depth: u32, colour: [u8; 3], targets: &[usize]) -> Session {
    let mut s = crate::session();
    s.color_mut().settings.working_gray = Builtin::GrayGamma22.id().into();
    s.execute("file.new", json!({"width": 32, "height": 32, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.tools.foreground = rgb(FILL);
    s.execute("edit.fill", json!({"contents": "foreground", "opacity": 50})).unwrap();
    s.tools.foreground = rgb(colour);
    if !targets.is_empty() {
        s.execute("channel.target", json!({"colors": targets})).unwrap();
    }
    s
}

/// The stored samples of the middle pixel, alpha last; inks as the reference stores them (1 is no ink).
fn pixel(s: &Session, doc: &photocraft_doc::Document) -> Vec<f32> {
    let surface = doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap();
    let mut px = surface.pixel(12, 12).to_vec();
    if doc.mode == photocraft_color::ColorMode::Cmyk {
        px[..4].iter_mut().for_each(|v| *v = 1.0 - *v);
    }
    px
}

/// The middle pixel before and after one click; the live stroke must show what the command commits.
fn click(s: &mut Session, cmd: &str, extra: Value) -> (Vec<f32>, Vec<f32>) {
    let mut p = json!({"points": [[12, 12]], "size": 9});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let before = pixel(s, &s.active().unwrap().doc);
    let preview = pixel(s, &LiveStroke::begin_with(s, cmd, &p).unwrap().doc);
    s.execute(cmd, p).unwrap();
    let after = pixel(s, &s.active().unwrap().doc);
    assert_eq!(preview, after, "live and committed pixels");
    (before, after)
}

/// Each colour writes its level of `want` (in units of `1 / full`) into each channel and changes nothing else.
/// The reference stores 16-bit `a` and `b` as `(a + 128) * 256`, so their full scale is 65280.
#[track_caller]
fn assert_levels(mode: &str, depth: u32, want: [f32; 3], full: f32, tolerance: f32) {
    for channel in 0..if mode == "cmyk" { 4 } else { 3 } {
        for (colour, want) in COLOURS.into_iter().zip(want) {
            let (mut expected, after) = click(&mut session(mode, depth, colour, &[channel]), "paint.pencil", json!({}));
            let what = format!("{mode}/{depth}, channel {channel}, {colour:?}");
            let full = if (mode, depth) == ("lab", 16) && channel > 0 { 65280.0 } else { full };
            let got = after[channel] * full;
            assert!((got - want).abs() <= tolerance, "{what}: want {want}, got {got}");
            expected[channel] = after[channel];
            assert_eq!(after, expected, "{what}: the other channels and the transparency");
        }
    }
}

#[test]
fn rgb_channels_take_the_level_at_every_depth() {
    assert_levels("rgb", 8, [87.0, 102.0, 0.0], 255.0, 0.01);
    assert_levels("rgb", 16, [22360.0, 26162.0, 0.0], 65535.0, 2.0);
    assert_levels("rgb", 32, [0.3412, 0.3992, 0.0], 1.0, 0.0002);
}

#[test]
fn lab_channels_store_the_rgb_level_directly() {
    assert_levels("lab", 8, [87.0, 102.0, 0.0], 255.0, 0.01);
    assert_levels("lab", 16, [22360.0, 26162.0, 0.0], 65535.0, 2.0);
}

#[test]
fn cmyk_channels_take_the_working_gray_level_in_8_bit_steps() {
    assert_levels("cmyk", 8, [114.0, 115.0, 0.0], 255.0, 1.01);
    // Within one 8-bit step, and on a step.
    assert_levels("cmyk", 16, [29298.0, 29556.0, 0.0], 65535.0, 258.0);
    for colour in COLOURS {
        let (_, after) = click(&mut session("cmyk", 16, colour, &[0]), "paint.pencil", json!({}));
        let steps = after[0] * 255.0;
        assert!((steps - steps.round()).abs() < 0.01, "{colour:?}: {steps}");
    }
}

/// Several channels, a blend mode that mixes through RGB, and the Brush write the colour's own components: what a
/// stroke on the whole layer writes there.
#[test]
fn other_strokes_keep_the_colours_own_components() {
    for (mode, depth) in [("rgb", 16), ("cmyk", 8), ("cmyk", 16), ("lab", 8), ("lab", 16)] {
        let mut cases = vec![("paint.pencil", json!({}), vec![0, 1])];
        if mode != "rgb" {
            cases.push(("paint.pencil", json!({"mode": "multiply"}), vec![0]));
        }
        cases.push(("paint.stroke", json!({"hardness": 1.0}), vec![0]));
        for (cmd, extra, targets) in cases {
            let what = format!("{mode}/{depth}, {cmd} {extra}, {targets:?}");
            let (_, whole) = click(&mut session(mode, depth, COLOURS[0], &[]), cmd, extra.clone());
            let (_, after) = click(&mut session(mode, depth, COLOURS[0], &targets), cmd, extra);
            for t in targets {
                assert_eq!(after[t], whole[t], "{what}: component {t}");
            }
        }
    }
}

/// Color Dynamics works on the colour as picked, and each dab's colour takes its level.
#[test]
fn color_dynamics_levels_each_dab() {
    let dynamics = |purity: f32| json!({"brush": {"colorDynamics": {"enabled": true, "purity": purity}}});
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("cmyk", 8), ("cmyk", 16), ("lab", 8), ("lab", 16)] {
        for channel in 0..3 {
            let what = format!("{mode}/{depth}, channel {channel}");
            let level = |extra: Value| click(&mut session(mode, depth, [0, 0, 255], &[channel]), "paint.pencil", extra).1[channel];
            // Nothing to vary: the plain level.
            let (plain, still) = (level(json!({})), level(dynamics(0.0)));
            assert!((plain - still).abs() <= 0.0002, "{what}: {plain}, with dynamics {still}");
            // Purity -100 % leaves the picked blue white; its grey would have stayed as it is.
            let white = level(dynamics(-1.0));
            assert!((white - 1.0).abs() <= 0.005, "{what}: desaturated blue is {white}");
        }
    }
}
