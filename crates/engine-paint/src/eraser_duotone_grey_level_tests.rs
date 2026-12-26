//! #28503: the Eraser paints the background colour's grey in a Duotone document's gray profile, as Image › Mode ›
//! Grayscale converts it, not its luma. The levels are the reference's, measured.

use super::*;
use serde_json::json;

const GREEN: [u8; 3] = [0, 200, 0];
const GAMMA: &str = "gray-gamma-2.2";
const DOT_GAIN: &str = "dot-gain-20-compat";
/// The grey the documents are filled with.
const UNDER: i32 = 127;

/// An 8-bit Duotone document of `kind`, tagged with `profile` (untagged for None), filled with grey 127.
fn session(kind: &str, profile: Option<&str>, background: [u8; 3]) -> Session {
    let mut s = crate::session();
    let mut params = json!({"width": 64, "height": 32, "mode": "grayscale", "depth": 8, "background": "white"});
    if let Some(profile) = profile {
        params["profile"] = json!(profile);
    }
    s.execute("file.new", params).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#7f7f7f"})).unwrap();
    duotone(&mut s, kind);
    s.tools.background = rgba(background);
    s
}

fn duotone(s: &mut Session, kind: &str) {
    let inks = json!([{"name": "Black", "color": "#000000"}, {"name": "Orange", "color": "#ff8000"}]);
    let inks = if kind == "monotone" { json!([inks[0]]) } else { inks };
    s.execute("image.mode.duotone", json!({"type": kind, "inks": inks})).unwrap();
}

fn rgba([r, g, b]: [u8; 3]) -> [f32; 4] {
    [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0]
}

fn level(s: &mut Session, x: i32) -> i32 {
    let v = s.execute("document.pixel", json!({"x": x, "y": 16})).unwrap();
    (v[0].as_f64().unwrap() * 255.0).round() as i32
}

fn click(opacity: f64) -> Value {
    json!({"points": [[20, 16]], "size": 9, "hardness": 1.0, "erase": true, "opacity": opacity, "seed": 7})
}

/// The level at the centre of one Eraser click.
fn erased(mut s: Session, cmd: &str, opacity: f64) -> i32 {
    s.execute(cmd, click(opacity)).unwrap();
    assert!((level(&mut s, 50) - UNDER).abs() <= 1, "pixels away from the click keep their grey");
    level(&mut s, 20)
}

#[track_caller]
fn assert_near(got: i32, want: i32, what: &str) {
    assert!((got - want).abs() <= 1, "{what}: {got}, the reference gives {want}");
}

#[test]
fn the_background_takes_the_measured_levels_with_one_and_two_inks() {
    for kind in ["monotone", "duotone"] {
        for (color, want) in [(GREEN, 171), ([255, 0, 0], 129), ([0, 0, 255], 71), ([255, 128, 0], 164), ([128, 128, 128], 127)] {
            assert_near(erased(session(kind, Some(GAMMA), color), "paint.stroke", 1.0), want, &format!("{kind} {color:?}"));
        }
        assert_eq!(erased(session(kind, Some(GAMMA), [255; 3]), "paint.stroke", 1.0), 255, "{kind} white");
        assert_eq!(erased(session(kind, Some(GAMMA), [0; 3]), "paint.stroke", 1.0), 0, "{kind} black");
        assert_near(erased(session(kind, Some(DOT_GAIN), GREEN), "paint.stroke", 1.0), 153, &format!("{kind} Dot Gain 20 %"));
        assert_near(erased(session(kind, Some(GAMMA), GREEN), "paint.pencil", 1.0), 171, &format!("{kind}, Pencil and Block modes"));
    }
}

#[test]
fn an_untagged_document_takes_the_working_gray() {
    for (space, want) in [(GAMMA, 171), (DOT_GAIN, 153)] {
        let mut s = session("duotone", None, GREEN);
        s.edit("Untag", |doc, _| {
            doc.icc_profile = None;
            Ok(())
        })
        .unwrap();
        s.execute("edit.colorSettings", json!({"workingGray": space})).unwrap();
        s.tools.background = rgba(GREEN);
        assert_near(erased(s, "paint.stroke", 1.0), want, space);
    }
}

#[test]
fn automation_does_not_read_a_working_gray_file() {
    let path = std::env::temp_dir().join(format!("photocraft-28503-{}.icc", std::process::id()));
    std::fs::write(&path, craft_cms::Builtin::GrayGamma22.profile().to_bytes().as_slice()).unwrap();
    for (automation, want) in [(false, 171), (true, 117)] {
        let mut s = session("duotone", None, GREEN);
        s.edit("Untag", |doc, _| {
            doc.icc_profile = None;
            Ok(())
        })
        .unwrap();
        s.execute("edit.colorSettings", json!({"workingGray": path.to_str().unwrap()})).unwrap();
        s.tools.background = rgba(GREEN);
        if automation {
            s.authorize = Some(|_, _| Ok(()));
        }
        assert_near(erased(s, "paint.stroke", 1.0), want, &format!("automation {automation}"));
    }
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_16_bit_duotone_keeps_the_shared_conversion() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 32, "mode": "grayscale", "depth": 16, "background": "white", "profile": GAMMA})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#7f7f7f"})).unwrap();
    let inks = session("duotone", Some(GAMMA), GREEN).active().unwrap().doc.duotone.clone();
    s.edit("Duotone", |doc, _| {
        doc.mode = photocraft_color::ColorMode::Duotone;
        doc.duotone = inks;
        Ok(())
    })
    .unwrap();
    s.tools.background = rgba(GREEN);
    assert_near(erased(s, "paint.stroke", 1.0), 117, "16 bit");
}

#[test]
fn opacity_50_is_halfway_to_the_old_level() {
    assert_near(erased(session("duotone", Some(GAMMA), GREEN), "paint.stroke", 0.5), 149, "Opacity 50");
}

#[test]
fn a_layer_with_locked_transparency_takes_the_same_levels() {
    for (opacity, want) in [(1.0, 171), (0.5, 149)] {
        let mut s = session("duotone", Some(GAMMA), GREEN);
        s.execute("layer.duplicate", json!({})).unwrap();
        s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
        assert_near(erased(s, "paint.stroke", opacity), want, &format!("locked layer, opacity {opacity}"));
    }
}

#[test]
fn the_live_stroke_shows_the_finished_level() {
    for cmd in ["paint.stroke", "paint.pencil"] {
        let mut s = session("duotone", Some(GAMMA), GREEN);
        let mut p = click(1.0);
        let live = LiveStroke::begin_with(&s, cmd, &p).unwrap();
        p["seed"] = json!(live.seed);
        s.offer_live_stroke(live).unwrap();
        let result = s.execute(cmd, p).unwrap();
        assert_eq!(result["fromLive"], true, "{cmd}: the commit took the live pixels");
        assert_near(level(&mut s, 20), 171, cmd);
    }
}

#[test]
fn fill_and_three_inks_keep_the_shared_conversion() {
    // Not measured, so not changed by #28503: the plain luma, 117 for 0,200,0.
    let mut s = session("duotone", Some(GAMMA), GREEN);
    s.execute("edit.fill", json!({"contents": "background"})).unwrap();
    assert_near(level(&mut s, 20), 117, "Edit › Fill");
    assert_near(erased(session("tritone", Some(GAMMA), GREEN), "paint.stroke", 1.0), 117, "three inks");
}
