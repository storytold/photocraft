//! #28467: a colour painted on a Multichannel ink or a spot channel becomes one grey, the same with every tool: the
//! working gray, or the RGB weights in an RGB or Indexed document. Expected numbers are the measured levels (0 = full
//! ink, 255 = none).

use serde_json::json;

use super::ink_channel_polarity_tests::{click, session, tone, tone_of};

const COLORS: [&str; 5] = ["#dc1e1e", "#00c800", "#0000ff", "#1e78c8", "#808080"];
const GAMMA_22: [f32; 5] = [114.0, 171.0, 71.0, 115.0, 127.0];
const DOT_GAIN_20: [f32; 5] = [92.0, 153.0, 51.0, 93.0, 105.0];
const RGB: [f32; 5] = [87.0, 118.0, 28.0, 102.0, 128.0];

#[test]
fn every_tool_paints_the_measured_grey() {
    let gamma = json!({"workingGray": "gray-gamma-2.2"});
    let default = json!({"reset": true});
    let mut cases = vec![
        ("multichannel", 16, &gamma, [29226.0, 43887.0, 18318.0, 29476.0, 32638.0].map(|v: f32| v / 257.0)),
        ("rgb", 8, &gamma, RGB),
        ("indexed", 8, &gamma, RGB),
    ];
    for mode in ["multichannel", "cmyk", "lab", "grayscale"] {
        cases.extend([(mode, 8, &gamma, GAMMA_22), (mode, 8, &default, DOT_GAIN_20)]);
    }
    let spot = json!({"spotDotGain": 30});
    cases.push(("multichannel", 8, &spot, DOT_GAIN_20));
    for (mode, depth, settings, levels) in cases {
        let mut s = session(mode, depth, 200);
        s.execute("edit.colorSettings", settings.clone()).unwrap();
        for (color, want) in COLORS.into_iter().zip(levels) {
            s.execute("tools.setColors", json!({"foreground": color, "background": color})).unwrap();
            for (cmd, p) in [
                ("paint.stroke", click(color, json!({}))),
                ("paint.pencil", click(color, json!({}))),
                ("paint.stroke", click("#ffffff", json!({"erase": true}))),
                ("edit.fill", json!({"contents": "foreground"})),
                ("edit.fill", json!({"contents": "color", "color": color})),
                ("edit.clear", json!({})),
                ("paint.bucket", json!({"x": 12, "y": 12, "color": color})),
            ] {
                // Blank paper first, so a tool that paints nothing shows.
                s.execute("edit.fill", json!({"contents": "white"})).unwrap();
                s.execute(cmd, p.clone()).unwrap();
                assert!((tone(&s) - want).abs() <= 1.1, "{mode}/{depth} {settings} {color} {cmd} {p}: {} for {want}", tone(&s));
            }
        }
    }
}

#[test]
fn the_eraser_on_every_ink_follows_the_working_gray() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("edit.colorSettings", json!({"workingGray": "gray-gamma-2.2"})).unwrap();
    s.execute("tools.setColors", json!({"background": "#dc1e1e"})).unwrap();
    s.execute("paint.stroke", click("#ffffff", json!({"erase": true}))).unwrap();
    for k in 0..3 {
        let got = tone_of(&s.active().unwrap().doc, k);
        assert!((got - 114.0).abs() <= 1.0, "ink {k} is {got}");
    }
}
