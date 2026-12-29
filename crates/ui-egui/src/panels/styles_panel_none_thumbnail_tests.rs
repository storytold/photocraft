//! The Styles panel swatch of a style without effects (Default Style (None)) is a white tile crossed by a red
//! diagonal, so it reads as "removes the style" by its shape, also when the style stores blending options (#32110).
//! Styles with effects keep their grey tile.

use egui::{Color32, ColorImage};
use photocraft_color::BlendMode;
use photocraft_engine::Session;
use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::styles::{StylePreset, thumbnail};

use super::preset_browser::style_image;

fn builtin(session: &Session, name: &str) -> StylePreset {
    session.presets().styles.iter().flat_map(|g| g.items.iter()).find(|s| s.name == name).cloned().unwrap()
}

fn at(img: &ColorImage, x: usize, y: usize) -> Color32 {
    img.pixels[y * img.size[0] + x]
}

fn is_red(c: Color32) -> bool {
    c.a() == 255 && c.r() > 170 && c.g() < 90 && c.b() < 90
}

fn is_white(c: Color32) -> bool {
    c.a() == 255 && c.r() > 240 && c.g() > 240 && c.b() > 240
}

/// Red on the diagonal from bottom-left to top-right, white beside it, at the 64 px panel size.
fn assert_none_swatch(img: &ColorImage) {
    assert_eq!(img.size, [64, 64]);
    for (x, y) in [(32, 32), (20, 44), (44, 20)] {
        assert!(is_red(at(img, x, y)), "red diagonal at ({x},{y}): {:?}", at(img, x, y));
    }
    for (x, y) in [(22, 22), (42, 42), (40, 30), (24, 34)] {
        assert!(is_white(at(img, x, y)), "white tile at ({x},{y}): {:?}", at(img, x, y));
    }
    assert_eq!(at(img, 2, 2).a(), 0, "the corner stays transparent");
}

#[test]
fn default_style_none_swatch_is_white_with_a_red_diagonal() {
    let session = Session::new();
    let none = builtin(&session, "Default Style (None)");
    assert!(none.effects.is_empty());
    assert_none_swatch(&style_image(&session, &none));
}

#[test]
fn a_style_without_effects_but_with_blending_options_shows_the_same_swatch() {
    let session = Session::new();
    let none = style_image(&session, &builtin(&session, "Default Style (None)"));
    // Edited from a preset with effects, so it takes over nothing that belongs to Default Style (None).
    let mut blending = builtin(&session, "Drop Shadow");
    blending.name = "Blend only".into();
    blending.effects.clear();
    blending.blend = Some(BlendMode::Multiply);
    blending.fill_opacity = Some(0.0);
    blending.opacity = Some(0.4);
    let img = style_image(&session, &blending);
    assert_none_swatch(&img);
    assert_eq!(img.pixels, none.pixels);
}

#[test]
fn none_swatch_keeps_its_diagonal_at_every_size() {
    let session = Session::new();
    let none = builtin(&session, "Default Style (None)");
    for size in [8u32, 16, 32, 48, 64, 128, 256] {
        let px = thumbnail(&session, &none, size);
        assert_eq!(px.len(), (size * size * 4) as usize);
        let s = size as usize;
        let rgba = |x: usize, y: usize| &px[(y * s + x) * 4..(y * s + x) * 4 + 4];
        let c = rgba(s / 2, s / 2 - 1);
        assert!(c[3] == 255 && c[0] > 150 && c[1] < 110, "red at the centre at {size}px: {c:?}");
        if size >= 32 {
            let w = rgba(s * 3 / 8, s * 3 / 8);
            assert!(w[3] == 255 && w.iter().take(3).all(|&v| v > 240), "white beside the line at {size}px: {w:?}");
        }
    }
}

#[test]
fn styles_with_effects_keep_the_grey_tile() {
    let session = Session::new();
    for name in ["Drop Shadow", "Soft Shadow", "Black Stroke"] {
        let img = style_image(&session, &builtin(&session, name));
        let c = at(&img, 32, 32);
        assert_eq!((c.r(), c.g(), c.b(), c.a()), (219, 219, 219, 255), "{name} keeps the grey tile");
    }
}
