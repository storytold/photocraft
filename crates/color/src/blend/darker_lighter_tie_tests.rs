//! Darker Color and Lighter Color keep the base when luminosities are within about one 8-bit level (#17533).

use super::{BlendMode, blend_rgb, lum};

const TIE: f32 = 1.0 / 255.0;

fn rgb8(r: u8, g: u8, b: u8) -> [f32; 3] {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
}

#[test]
fn near_ties_keep_the_base_for_both_modes() {
    let base = rgb8(128, 128, 128);
    // A source whose luminosity is within one level of the base.
    let near = [base[0] + TIE * 0.5, base[1], base[2]];
    assert!((lum(near) - lum(base)).abs() < TIE, "fixture stays inside the tie window");
    assert_eq!(blend_rgb(BlendMode::DarkerColor, base, near), base);
    assert_eq!(blend_rgb(BlendMode::LighterColor, base, near), base);
}

#[test]
fn clearly_darker_or_lighter_still_takes_the_source() {
    let base = rgb8(128, 128, 128);
    let darker = rgb8(40, 40, 40);
    let lighter = rgb8(220, 220, 220);
    assert!(lum(darker) < lum(base) - TIE);
    assert!(lum(lighter) > lum(base) + TIE);
    assert_eq!(blend_rgb(BlendMode::DarkerColor, base, darker), darker);
    assert_eq!(blend_rgb(BlendMode::LighterColor, base, lighter), lighter);
    assert_eq!(blend_rgb(BlendMode::DarkerColor, base, lighter), base);
    assert_eq!(blend_rgb(BlendMode::LighterColor, base, darker), base);
}

#[test]
fn equal_luminosities_keep_the_base() {
    let a = [0.9, 0.1, 0.1];
    let b = [0.1, 0.9, 0.1];
    // Force equal lum by construction for the source.
    let lb = lum(a);
    let mut tied = b;
    // Scale towards grey of a so luminosities match within float noise.
    let scale = if lum(tied) == 0.0 { 0.0 } else { lb / lum(tied) };
    for c in &mut tied {
        *c *= scale;
    }
    assert!((lum(tied) - lum(a)).abs() < TIE);
    assert_eq!(blend_rgb(BlendMode::DarkerColor, a, tied), a);
    assert_eq!(blend_rgb(BlendMode::LighterColor, a, tied), a);
}
