//! #28504: the Eraser paints the background colour's grey in a Grayscale document's gray profile, as Image › Mode ›
//! Grayscale converts it. The levels are the reference's, measured.

use super::*;
use serde_json::json;

const GREEN: [u8; 3] = [0, 200, 0];
const GAMMA: &str = "gray-gamma-2.2";
const DOT_GAIN: &str = "dot-gain-20-compat";

/// A Grayscale document tagged with `profile`, filled with grey 127.
fn session(profile: &str, depth: u32, background: [u8; 3]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 32, "mode": "grayscale", "depth": depth, "background": "white", "profile": profile})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#7f7f7f"})).unwrap();
    let [r, g, b] = background.map(|v| f32::from(v) / 255.0);
    s.tools.background = [r, g, b, 1.0];
    s
}

fn level(s: &mut Session) -> i32 {
    let v = s.execute("document.pixel", json!({"x": 20, "y": 16})).unwrap();
    (v[0].as_f64().unwrap() * 255.0).round() as i32
}

fn click() -> Value {
    json!({"points": [[20, 16]], "size": 9, "hardness": 1.0, "erase": true, "seed": 7})
}

fn erased(mut s: Session, cmd: &str) -> i32 {
    s.execute(cmd, click()).unwrap();
    level(&mut s)
}

#[track_caller]
fn assert_near(got: i32, want: i32, what: &str) {
    assert!((got - want).abs() <= 1, "{what}: {got}, not {want}");
}

/// The measured levels: profile, background colour, level.
const MEASURED: [(&str, [u8; 3], i32); 5] =
    [(GAMMA, GREEN, 171), (GAMMA, [255, 0, 0], 129), (GAMMA, [0, 0, 255], 71), (GAMMA, [255, 128, 0], 164), (DOT_GAIN, GREEN, 153)];

#[test]
fn the_background_and_a_locked_layer_take_the_measured_levels() {
    for (profile, color, want) in MEASURED {
        assert_near(erased(session(profile, 8, color), "paint.stroke"), want, &format!("Background, {profile} {color:?}"));
        let mut s = session(profile, 8, color);
        s.execute("layer.duplicate", json!({})).unwrap();
        s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
        assert_near(erased(s, "paint.stroke"), want, &format!("locked layer, {profile} {color:?}"));
    }
    for profile in [GAMMA, DOT_GAIN] {
        assert_eq!(erased(session(profile, 8, [255; 3]), "paint.stroke"), 255, "{profile} white");
        assert_eq!(erased(session(profile, 8, [0; 3]), "paint.stroke"), 0, "{profile} black");
    }
}

#[test]
fn an_untagged_document_takes_the_working_gray() {
    for (space, want) in [(GAMMA, 171), (DOT_GAIN, 153)] {
        let mut s = session(DOT_GAIN, 8, GREEN);
        s.edit("Untag", |doc, _| {
            doc.icc_profile = None;
            Ok(())
        })
        .unwrap();
        s.execute("edit.colorSettings", json!({"workingGray": space})).unwrap();
        assert_near(erased(s, "paint.stroke"), want, space);
    }
}

#[test]
fn the_live_stroke_shows_the_finished_level() {
    for (profile, want) in [(GAMMA, 171), (DOT_GAIN, 153)] {
        for cmd in ["paint.stroke", "paint.pencil"] {
            let mut s = session(profile, 8, GREEN);
            let mut p = click();
            let live = LiveStroke::begin_with(&s, cmd, &p).unwrap();
            p["seed"] = json!(live.seed);
            s.offer_live_stroke(live).unwrap();
            let result = s.execute(cmd, p).unwrap();
            assert_eq!(result["fromLive"], true, "{cmd}: the commit took the live pixels");
            assert_near(level(&mut s), want, &format!("{cmd}, {profile}, live"));
            assert_near(erased(session(profile, 8, GREEN), cmd), want, &format!("{cmd}, {profile}, finished"));
        }
    }
}

#[test]
fn deeper_documents_masks_and_the_clear_mode_keep_the_shared_conversion() {
    // Not measured, or not part of #28504: the levels Edit › Fill writes.
    for (profile, shared) in [(GAMMA, 117), (DOT_GAIN, 172)] {
        assert_near(erased(session(profile, 16, GREEN), "paint.stroke"), shared, &format!("{profile}, 16 bit"));

        let mut mask = session(profile, 8, GREEN);
        mask.execute("layer.duplicate", json!({})).unwrap();
        mask.execute("layer.layerMask.revealAll", json!({})).unwrap();
        let (_, brush, _) =
            stroke_target(&mask, &json!({"erase": true, "target": "mask"}), BrushSettings { erase: true, ..Default::default() }, false).unwrap();
        assert_eq!(brush.color, crate::color_cmds::swatch_in_doc(&mask, mask.tools.background), "{profile}, mask");

        let mut clear = session(profile, 8, GREEN);
        clear.execute("paint.stroke", json!({"points": [[20, 16]], "size": 9, "hardness": 1.0, "erase": true, "mode": "clear"})).unwrap();
        assert_near(level(&mut clear), shared, &format!("{profile}, Clear mode"));
    }
}
