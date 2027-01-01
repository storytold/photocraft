//! #17552: a stored Behind or Clear mode paints as Normal when the target refuses it.

use crate::Session;
use crate::brush_cmds::{LiveStroke, LiveStrokeExt};
use serde_json::{Value, json};

const COMMANDS: [&str; 2] = ["paint.pencil", "paint.stroke"];
const MODES: [&str; 2] = ["behind", "clear"];
const POINTS: [[f64; 3]; 2] = [[8.0, 16.0, 1.0], [64.0, 16.0, 1.0]];
const SAMPLES: [i32; 3] = [16, 32, 48];

fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 32, "depth": depth, "background": "white"})).unwrap();
    s.tools.foreground = [0.0, 0.0, 0.0, 1.0];
    s.tools.background = [0.0, 0.0, 1.0, 1.0];
    s
}

fn add_pixel_layer(s: &mut Session) {
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("fixture", |doc, _| {
        let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        for (x, alpha) in [(32, 128.0 / 255.0), (48, 1.0)] {
            surf.write_pixel(x, 16, &[220.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, alpha]);
        }
        Ok(())
    })
    .unwrap();
}

fn params(mode: &str, opacity: f32) -> Value {
    json!({"mode": mode, "points": POINTS, "size": 9, "hardness": 1, "flow": 1, "spacing": 0.1,
        "opacity": opacity, "seed": 3})
}

fn pixels(s: &Session) -> [[u8; 4]; 3] {
    let st = s.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    SAMPLES.map(|x| surf.rgba(x, 16).map(|v| (v * 255.0).round() as u8))
}

#[test]
fn locked_transparency_falls_back_without_changing_alpha() {
    for cmd in COMMANDS {
        for mode in MODES {
            let mut s = session(8);
            add_pixel_layer(&mut s);
            s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
            s.execute(cmd, params(mode, 1.0)).unwrap();
            assert_eq!(pixels(&s), [[0, 0, 0, 0], [0, 0, 0, 128], [0, 0, 0, 255]], "{cmd} {mode}");
            let label = if cmd == "paint.pencil" { "Pencil" } else { "Brush Tool" };
            assert_eq!(s.active().unwrap().history.undo_label(), Some(label));
        }
    }
}

#[test]
fn background_fallback_uses_the_foreground_in_the_direct_and_live_commit_paths() {
    for cmd in COMMANDS {
        for mode in MODES {
            let p = params(mode, 1.0);
            let mut s = session(8);
            s.execute(cmd, p.clone()).unwrap();
            assert_eq!(pixels(&s), [[0, 0, 0, 255]; 3], "direct {cmd} {mode}");

            let mut s = session(8);
            let live = LiveStroke::begin_with(&s, cmd, &p).unwrap();
            s.offer_live_stroke(live).unwrap();
            let result = s.execute(cmd, p).unwrap();
            assert_eq!(result["fromLive"], true);
            assert_eq!(pixels(&s), [[0, 0, 0, 255]; 3], "live {cmd} {mode}");
        }
    }
}

#[test]
fn layer_mask_fallback_takes_the_normal_foreground_level() {
    for cmd in COMMANDS {
        let levels = ["normal", "behind", "clear"].map(|mode| {
            let mut s = session(8);
            add_pixel_layer(&mut s);
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            // Distinct foreground and background gray levels catch accidental background paint.
            s.tools.foreground = [0.5, 0.5, 0.5, 1.0];
            s.tools.background = [0.0, 0.0, 0.0, 1.0];
            let mut p = params(mode, 1.0);
            p["target"] = json!("mask");
            s.execute(cmd, p).unwrap();
            let st = s.active().unwrap();
            let mask = &st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface;
            SAMPLES.map(|x| (mask.sample_channel(x, 16, 0) * 255.0).round() as u8)
        });
        assert!(levels[0].iter().all(|level| (127..=128).contains(level)), "{cmd}");
        assert_eq!(levels[1], levels[0], "{cmd} Behind");
        assert_eq!(levels[2], levels[0], "{cmd} Clear");
    }
}

#[test]
fn unlocked_behind_and_clear_keep_the_measured_output() {
    // The existing 8-bit writer rounds half of opaque alpha to 128. The reference reports 127.
    for (opacity, expected_behind, expected_clear) in [
        (1.0, [[0, 0, 0, 255], [110, 15, 15, 255], [220, 30, 30, 255]], [0, 0, 0]),
        (0.5, [[0, 0, 0, 128], [147, 20, 20, 192], [220, 30, 30, 255]], [0, 64, 128]),
    ] {
        let mut s = session(8);
        add_pixel_layer(&mut s);
        s.execute("paint.pencil", params("behind", opacity)).unwrap();
        assert_eq!(pixels(&s), expected_behind, "Behind at {opacity}");

        let mut s = session(8);
        add_pixel_layer(&mut s);
        s.execute("paint.pencil", params("clear", opacity)).unwrap();
        assert_eq!(pixels(&s).map(|px| px[3]), expected_clear, "Clear at {opacity}");
    }
}

#[test]
fn explicit_erasing_on_the_background_keeps_its_behavior_and_rgb32_behind_paints_as_normal() {
    let mut s = session(8);
    let mut p = params("clear", 1.0);
    p["erase"] = json!(true);
    s.execute("paint.pencil", p).unwrap();
    assert_eq!(pixels(&s), [[0, 0, 255, 255]; 3]);

    let mut s = session(32);
    s.execute("paint.pencil", params("behind", 1.0)).unwrap();
    assert_eq!(pixels(&s), [[0, 0, 0, 255]; 3]);
}

fn stroke(s: &mut Session, cmd: &str, p: Value, live: bool) {
    if live {
        let stroke = LiveStroke::begin_with(s, cmd, &p).unwrap();
        s.offer_live_stroke(stroke).unwrap();
    }
    let result = s.execute(cmd, p).unwrap();
    assert_eq!(result["fromLive"].as_bool().unwrap_or(false), live, "{cmd}");
}

#[test]
fn inherited_behind_uses_normal_on_background_and_transparency_locked_pixels() {
    let mut p = params("behind", 1.0);
    p.as_object_mut().unwrap().remove("mode");
    for cmd in COMMANDS {
        for live in [false, true] {
            for locked in [false, true] {
                let mut s = session(8);
                if locked {
                    add_pixel_layer(&mut s);
                    s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
                }
                s.execute("tools.setBrush", json!({"behind": true})).unwrap();
                stroke(&mut s, cmd, p.clone(), live);
                let expected = if locked { [[0, 0, 0, 0], [0, 0, 0, 128], [0, 0, 0, 255]] } else { [[0, 0, 0, 255]; 3] };
                assert_eq!(pixels(&s), expected, "{cmd}, live={live}, locked={locked}");
                assert!(s.tools.brush.behind);
            }
        }
    }
}

#[test]
fn unlocked_pixels_keep_inherited_behind_and_allow_an_explicit_normal_override() {
    for cmd in COMMANDS {
        for live in [false, true] {
            for (mode, opaque) in [(None, [220, 30, 30, 255]), (Some("normal"), [0, 0, 0, 255])] {
                let mut s = session(8);
                add_pixel_layer(&mut s);
                s.execute("tools.setBrush", json!({"behind": true})).unwrap();
                let mut p = params(mode.unwrap_or("behind"), 1.0);
                if mode.is_none() {
                    p.as_object_mut().unwrap().remove("mode");
                }
                stroke(&mut s, cmd, p, live);
                let samples = pixels(&s);
                assert_eq!(samples[0], [0, 0, 0, 255], "{cmd}, live={live}, mode={mode:?}: transparent pixel");
                assert_eq!(samples[2], opaque, "{cmd}, live={live}, mode={mode:?}: opaque pixel");
                assert!(s.tools.brush.behind);
            }
        }
    }
}
