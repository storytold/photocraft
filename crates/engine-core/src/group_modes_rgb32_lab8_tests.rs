//! New Group greys and refuses modes RGB 32 and Lab 8 cannot use (#25804).

use photocraft_color::{BlendMode, ColorMode, SampleType};
use serde_json::json;

use crate::pixel_fill::group_greyed_modes;
use crate::{Result, Session};

fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn rgb32_and_lab8_match_the_measured_greyed_sets() {
    use BlendMode::*;
    let rgb32 = group_greyed_modes(ColorMode::Rgb, SampleType::F32);
    assert_eq!(rgb32, &[ColorBurn, LinearBurn, Screen, ColorDodge, Overlay, SoftLight, HardLight, VividLight, LinearLight, PinLight, HardMix, Exclusion]);
    let lab8 = group_greyed_modes(ColorMode::Lab, SampleType::U8);
    assert_eq!(lab8, &[Darken, ColorBurn, Lighten, ColorDodge, Difference, Exclusion, Subtract, Divide]);
    assert!(!rgb32.contains(&PassThrough));
    assert!(group_greyed_modes(ColorMode::Rgb, SampleType::U8).is_empty());
    assert!(group_greyed_modes(ColorMode::Rgb, SampleType::U16).is_empty());
    assert!(group_greyed_modes(ColorMode::Cmyk, SampleType::U8).is_empty());
}

#[test]
fn group_commands_refuse_greyed_modes_in_rgb32_and_lab8() -> Result<()> {
    for (mode, depth, bad) in [("rgb", 32, ["overlay", "screen", "colorBurn", "hardMix"]), ("lab", 8, ["colorBurn", "darken", "difference", "subtract"])] {
        for cmd in ["layer.new.group", "layer.new.groupFromLayers"] {
            let mut s = session(mode, depth);
            s.execute("layer.new.layer", json!({"name": "Ink"})).unwrap();
            for blend in bad {
                let params = json!({"name": "G", "mode": blend});
                let precheck = s.precheck(cmd, &params).is_err();
                assert!(s.execute(cmd, params).is_err() && precheck, "{cmd} {mode} {depth} {blend}");
            }
            s.execute(cmd, json!({"name": "Ok", "mode": "passThrough"})).unwrap();
        }
    }
    Ok(())
}

#[test]
fn rgb32_keeps_modes_it_can_use() {
    let mut s = session("rgb", 32);
    s.execute("layer.new.group", json!({"name": "G", "mode": "multiply"})).unwrap();
}
