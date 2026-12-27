//! New Group greys and refuses modes Grayscale and Lab 16 cannot use (#18278).

use photocraft_color::{BlendMode, ColorMode, SampleType};
use serde_json::json;

use crate::pixel_fill::group_greyed_modes;
use crate::{Result, Session};

fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

/// Whether both `execute` and `precheck` refuse the Mode, as one check shared by the two.
fn refuse(s: &mut Session, cmd: &str, mode: &str) -> bool {
    let params = json!({"name": "G", "mode": mode});
    let precheck = s.precheck(cmd, &params).is_err();
    s.execute(cmd, params).is_err() && precheck
}

#[test]
fn grayscale_8_and_32_and_lab_16_match_the_measured_greyed_sets() {
    use BlendMode::*;
    let gray8 = group_greyed_modes(ColorMode::Grayscale, SampleType::U8);
    assert_eq!(gray8, &[DarkerColor, LighterColor, Hue, Saturation, Color, Luminosity]);
    let gray32 = group_greyed_modes(ColorMode::Grayscale, SampleType::F32);
    assert_eq!(gray32.len(), 18, "{gray32:?}");
    assert!(gray8.iter().all(|m| gray32.contains(m)));
    let lab16 = group_greyed_modes(ColorMode::Lab, SampleType::U16);
    assert_eq!(lab16, &[Darken, ColorBurn, Lighten, ColorDodge, Difference, Exclusion, Subtract, Divide]);
    // RGB 32 and Lab 8 follow the New Group 32-bit and Lab item, not this one.
    assert!(group_greyed_modes(ColorMode::Rgb, SampleType::F32).is_empty());
    assert!(group_greyed_modes(ColorMode::Lab, SampleType::U8).is_empty());
    assert!(group_greyed_modes(ColorMode::Rgb, SampleType::U8).is_empty());
    assert!(group_greyed_modes(ColorMode::Rgb, SampleType::U16).is_empty());
    assert!(group_greyed_modes(ColorMode::Cmyk, SampleType::U8).is_empty());
}

#[test]
fn group_commands_refuse_a_greyed_mode_and_accept_pass_through() -> Result<()> {
    for (mode, depth, bad) in [("gray", 8, "luminosity"), ("gray", 32, "overlay"), ("lab", 16, "darken")] {
        let mut s = session(mode, depth);
        for cmd in ["layer.new.group", "layer.new.groupFromLayers"] {
            if cmd == "layer.new.groupFromLayers" {
                s.execute("layer.new.layer", json!({"name": "Ink"})).unwrap();
            }
            assert!(refuse(&mut s, cmd, bad), "{cmd} {mode} {depth} {bad}");
            s.execute(cmd, json!({"name": "Ok", "mode": "passThrough"})).unwrap();
        }
    }
    Ok(())
}

#[test]
fn rgb8_keeps_every_mode_including_ones_greyed_elsewhere() {
    let mut s = session("rgb", 8);
    s.execute("layer.new.group", json!({"name": "G", "mode": "luminosity"})).unwrap();
    s.execute("layer.new.group", json!({"name": "H", "mode": "overlay"})).unwrap();
}

#[test]
fn rgb32_and_lab8_still_take_every_group_mode() {
    for (mode, depth) in [("rgb", 32), ("lab", 8)] {
        let mut s = session(mode, depth);
        s.execute("layer.new.group", json!({"name": "G", "mode": "overlay"})).unwrap();
        s.execute("layer.new.group", json!({"name": "H", "mode": "darken"})).unwrap();
    }
}
