//! #25356: Edit › Fill in a Lab document writes a foreground picked as Lab exactly, not clipped to sRGB; a foreground
//! picked as RGB fills as before.

use super::*;
use photocraft_doc::LayerId;
use serde_json::json;

/// A Lab document of `depth` bits with a layer filled over a selection, the foreground set with `colors`.
/// Returns the filled pixel's L, a and b samples (0..1).
fn filled(depth: u32, colors: Value) -> Vec<f32> {
    filled_by(depth, colors, "edit.fill", json!({"contents": "foreground"}))
}

/// [`filled`] with the fill command `cmd` and its `params`.
fn filled_by(depth: u32, colors: Value, cmd: &str, params: Value) -> Vec<f32> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12, "mode": "lab", "depth": depth, "background": "white"})).unwrap();
    let id = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.execute("tools.setColors", colors).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 8, "height": 6})).unwrap();
    s.execute(cmd, params).unwrap();
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().pixel(4, 4)
}

#[test]
fn a_foreground_picked_as_lab_is_written_as_picked_at_8_and_16_bit() {
    for depth in [8, 16] {
        let px = filled(depth, json!({"foreground": "#c900ff", "foregroundLab": [50.0, 100.0, -100.0]}));
        let want = [0.5, 228.0 / 255.0, 28.0 / 255.0];
        for (c, (got, want)) in px.iter().zip(want).enumerate() {
            assert!((got - want).abs() < 0.003, "{depth}-bit channel {c}: {got} vs {want}");
        }
    }
}

/// A covered 8-bit pixel stores a picked Lab colour by the measured rule for painted levels (#28550), as it does any
/// other colour: L 50, a 30.6, b -10.4 is 128, 30, -11, where the nearest levels are 128, 31, -10.
#[test]
fn a_foreground_picked_as_lab_takes_the_stored_8_bit_levels() {
    let px = filled(8, json!({"foreground": "#985f89", "foregroundLab": [50.0, 30.6, -10.4]}));
    let bytes: Vec<i32> = px.iter().take(3).map(|v| (v * 255.0).round() as i32).collect();
    assert_eq!(bytes, [128, 30 + 128, -11 + 128]);
}

#[test]
fn a_partly_opaque_fill_has_the_picked_lab_too() {
    let colors = json!({"foreground": "#c900ff", "foregroundLab": [50.0, 100.0, -100.0]});
    let full = filled(16, colors.clone());
    // Over nothing: the colour is the picked one, only the alpha is lower.
    let half = filled_by(16, colors, "edit.fill", json!({"contents": "foreground", "opacity": 50}));
    for c in 0..3 {
        assert!((half[c] - full[c]).abs() < 0.003, "channel {c}: {half:?} vs {full:?}");
    }
    assert!((half[3] - 0.5).abs() < 0.01, "{half:?}");
}

#[test]
fn the_fill_keys_write_the_picked_lab() {
    let picked = json!([50.0, 100.0, -100.0]);
    let want = filled(16, json!({"foreground": "#c900ff", "foregroundLab": picked}));
    let foreground = filled_by(16, json!({"foreground": "#c900ff", "foregroundLab": picked}), "edit.fillForeground", json!({}));
    let background = filled_by(16, json!({"background": "#c900ff", "backgroundLab": picked}), "edit.fillBackground", json!({}));
    assert_eq!(foreground, want);
    assert_eq!(background, want);
}

#[test]
fn a_foreground_picked_as_rgb_is_filled_as_before() {
    let px = filled(16, json!({"foreground": "#c900ff"}));
    let clipped = photocraft_color::convert::srgb_to_lab([201.0 / 255.0, 0.0, 1.0]);
    assert!((px[1] * 255.0 - 128.0 - clipped[1]).abs() < 0.5, "a is the clipped colour's: {px:?}");
}

/// Dissolve paints whole pixels in the picked colour; at full opacity that is every pixel.
#[test]
fn a_dissolve_fill_writes_the_picked_lab() {
    let colors = json!({"foreground": "#c900ff", "foregroundLab": [50.0, 100.0, -100.0]});
    let normal = filled(16, colors.clone());
    let dissolve = filled_by(16, colors, "edit.fill", json!({"contents": "foreground", "mode": "dissolve"}));
    for c in 0..4 {
        assert!((dissolve[c] - normal[c]).abs() < 0.001, "channel {c}: {dissolve:?} vs {normal:?}");
    }
}
