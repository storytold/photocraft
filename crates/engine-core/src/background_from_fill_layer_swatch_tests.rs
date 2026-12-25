//! #27149: the window targets the layer mask of a new fill layer, so the toolbox shows the mask's
//! own swatches. Background from Layer still puts the pixel background colour behind the fill.

use super::*;
use photocraft_color::PixelFormat;
use photocraft_doc::Pattern;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

const GREEN: [u8; 3] = [0, 200, 0];

/// A transparent document with a green background colour and a half transparent pattern.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "mode": "rgb", "depth": 8, "background": "transparent"})).unwrap();
    s.edit("Test pattern", |doc, _| {
        let mut tile = Surface::new(PixelFormat::RGBA8);
        tile.fill_rect(Rect::new(0, 0, 10, 20), &[1.0, 0.0, 0.0, 1.0]);
        let mut pattern = Pattern::new("Half", tile, 20, 20);
        pattern.id = "half-transparent".into();
        doc.patterns.push(pattern);
        Ok(())
    })
    .unwrap();
    s.execute("tools.setColors", json!({"foreground": "#0000ff", "background": "#00c800"})).unwrap();
    s
}

/// Converts the active layer, checks that the toolbox colours stay as they are, and reads the new
/// Background at `points`.
fn convert(s: &mut Session, points: &[(i32, i32)]) -> Vec<[u8; 3]> {
    let swatches = (s.tools.foreground, s.tools.background);
    s.execute(CMD, json!({})).unwrap();
    assert_eq!((s.tools.foreground, s.tools.background), swatches, "the toolbox colours");
    let byte = |c: [f32; 4]| c.map(|v| (v * 255.0).round() as u8);
    let surface = s.active().unwrap().doc.background().unwrap().surface().unwrap();
    points
        .iter()
        .map(|&(x, y)| {
            let [r, g, b, a] = byte(surface.rgba(x, y));
            assert_eq!(a, 255, "the Background is opaque at ({x}, {y})");
            [r, g, b]
        })
        .collect()
}

/// Makes a fill layer (inside `selection`, if any) and converts it, with the mask targeted, as
/// the window leaves it right after the layer is made, or with the layer thumbnail targeted.
fn converted_fill(command: &str, params: &Value, opacity: f64, selection: Option<Value>, mask_targeted: bool, points: &[(i32, i32)]) -> Vec<[u8; 3]> {
    let mut s = session();
    if let Some(selection) = selection {
        s.execute("select.rect", selection).unwrap();
    }
    s.execute(command, params.clone()).unwrap();
    s.execute("layer.setProps", json!({"opacity": opacity})).unwrap();
    s.execute("channel.target", json!({"channel": if mask_targeted { "mask" } else { "composite" }})).unwrap();
    assert_eq!(s.tools.mask_targeted, mask_targeted, "{command}");
    convert(&mut s, points)
}

#[test]
fn a_new_solid_fill_blends_onto_the_pixel_background_colour() {
    for mask_targeted in [true, false] {
        let got = converted_fill("layer.newFillLayer.solidColor", &json!({"color": "#ff0000"}), 0.5, None, mask_targeted, &[(0, 0), (39, 19)]);
        assert_eq!(got, [[128, 100, 0]; 2], "mask targeted: {mask_targeted}");
    }
}

#[test]
fn a_new_gradient_fill_blends_onto_the_pixel_background_colour() {
    // Classic: the middle measured below is that of the straight ramp (the default is Smooth, #27124).
    let gradient = json!({"stops": [[0.0, "#000000"], [1.0, "#ffffff"]], "angle": 0, "method": "classic"});
    let points = [(1, 10), (20, 10), (38, 10)];
    let convert = |mask_targeted| converted_fill("layer.newFillLayer.gradient", &gradient, 0.5, None, mask_targeted, &points);
    let got = convert(true);
    for [r, g, b] in &got {
        // Half the grey ramp over (0, 200, 0): green stays 100 above the other two.
        assert!(r == b && g.abs_diff(r + 100) <= 1, "{got:?}");
    }
    assert!(got[0][0] < got[1][0] && got[1][0] < got[2][0], "the ramp is still there: {got:?}");
    // The measured middle is (64, 164, 64); x = 20 is half a pixel right of it.
    assert!(got[1][0].abs_diff(64) <= 2, "the middle of the ramp: {got:?}");
    assert_eq!(got, convert(false), "the same with the layer thumbnail targeted");
}

#[test]
fn a_gradient_fill_made_with_a_selection_has_the_pixel_background_colour_outside_it() {
    let gradient = json!({"stops": [[0.0, "#000000"], [1.0, "#ffffff"]], "angle": 0});
    for mask_targeted in [true, false] {
        let selection = json!({"x": 10, "y": 5, "width": 20, "height": 10});
        let got = converted_fill("layer.newFillLayer.gradient", &gradient, 1.0, Some(selection), mask_targeted, &[(2, 2), (35, 10), (20, 10)]);
        assert_eq!(got[..2], [GREEN; 2], "mask targeted: {mask_targeted}");
        assert_ne!(got[2], GREEN, "the gradient shows inside the selection");
    }
}

#[test]
fn a_new_pattern_fill_has_the_pixel_background_colour_in_its_transparent_half() {
    for mask_targeted in [true, false] {
        let got = converted_fill(
            "layer.newFillLayer.pattern",
            &json!({"pattern": "half-transparent"}),
            1.0,
            None,
            mask_targeted,
            &[(5, 5), (15, 5), (25, 5), (35, 5)],
        );
        assert_eq!(got, [[255, 0, 0], GREEN, [255, 0, 0], GREEN], "mask targeted: {mask_targeted}");
    }
}
