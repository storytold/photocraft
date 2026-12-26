//! Dodge in an 8-bit Grayscale document and on a layer mask uses the reference's single-channel
//! curves (#12689, #33510); RGB documents, 16- and 32-bit ones, Protect Tones off, alpha channels and
//! the Quick Mask keep the RGB curve. The helpers live in `burn_grayscale_tests`.

use super::burn_grayscale_tests::{
    GREYS, assert_near, click_each, curve_is_monotone_and_bounded, doc, keeps_rgb_curve_where_not_measured, live_matches_commit, masked,
};
use serde_json::json;

/// Measured in the reference: one default Dodge click in an 8-bit Grayscale document.
const REFERENCE: [f32; 6] = [46.0, 117.0, 138.0, 187.0, 202.0, 227.0];

#[test]
fn dodge_in_8_bit_grayscale_matches_the_reference() {
    let got = click_each(&mut doc("gray", 8), "paint.dodge", &json!({}));
    assert_near(&got, &REFERENCE, 2.0, "Dodge, 8-bit Grayscale");
}

/// One Dodge dab per range and exposure on nine greys, as measured in the reference (#33510).
#[test]
fn dodge_ranges_and_exposures_in_8_bit_grayscale_match_the_reference() {
    const GREY: [u8; 9] = [0, 32, 64, 96, 128, 160, 192, 224, 255];
    let rows = [
        ("shadows", 50, [36.0, 63.0, 88.0, 114.0, 142.0, 169.0, 198.0, 228.0, 255.0]),
        ("shadows", 100, [68.0, 90.0, 109.0, 133.0, 155.0, 179.0, 205.0, 231.0, 255.0]),
        ("midtones", 50, [0.0, 45.0, 78.0, 108.0, 139.0, 170.0, 198.0, 228.0, 255.0]),
        ("midtones", 100, [0.0, 58.0, 91.0, 122.0, 151.0, 177.0, 203.0, 229.0, 255.0]),
        ("highlights", 50, [0.0, 37.0, 70.0, 104.0, 138.0, 172.0, 208.0, 243.0, 255.0]),
        ("highlights", 100, [0.0, 39.0, 77.0, 115.0, 151.0, 190.0, 226.0, 255.0, 255.0]),
    ];
    for (range, exposure, want) in rows {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 180, "height": 20, "depth": 8, "mode": "gray", "background": "white"})).unwrap();
        s.edit("bands", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for (x, &g) in (0..).step_by(20).zip(&GREY) {
                let v = f32::from(g) / 255.0;
                let px = photocraft_raster::from_rgba(&surf.format(), [v, v, v, 1.0]);
                surf.write_region(photocraft_geom::Rect::new(x, 0, x + 20, 20), &px.repeat(400));
            }
            Ok(())
        })
        .unwrap();
        for x in (10..180).step_by(20) {
            s.execute("paint.dodge", json!({"points": [[x, 10]], "size": 10, "hardness": 100, "range": range, "exposure": exposure})).unwrap();
        }
        let d = s.active().unwrap();
        let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
        let got: Vec<f32> = (10..180).step_by(20).map(|x| surf.rgba(x, 10)[0] * 255.0).collect();
        assert_near(&got, &want, 2.01, &format!("Dodge {range} {exposure} %"));
    }
}

#[test]
fn dodge_on_a_layer_mask_matches_grayscale() {
    let mut s = masked(8);
    let before = s.active().unwrap().history.past_len();
    let got = click_each(&mut s, "paint.dodge", &json!({"target": "mask"}));
    assert_near(&got, &REFERENCE, 2.0, "Dodge, layer mask");
    let h = &s.active().unwrap().history;
    assert_eq!((h.past_len(), h.undo_label()), (before + GREYS.len(), Some("Dodge Tool")));
}

#[test]
fn dodge_on_an_adjustment_layers_white_mask_keeps_it_white() {
    let mut s = doc("gray", 8);
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let before = s.active().unwrap().history.past_len();
    s.execute("paint.dodge", json!({"points": [[30, 30]], "size": 40, "hardness": 100, "target": "mask"})).unwrap();
    let d = s.active().unwrap();
    let mask = &d.doc.layer(d.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface;
    assert_eq!(mask.rgba(30, 30)[0], 1.0);
    assert_eq!((d.history.past_len(), d.history.undo_label()), (before + 1, Some("Dodge Tool")));
}

#[test]
fn dodge_keeps_rgb_results() {
    // Pinned from main d5582062a0: neutral greys and a colour in an 8-bit RGB document.
    let got = click_each(&mut doc("rgb", 8), "paint.dodge", &json!({}));
    assert_near(&got, &[46.0, 140.0, 161.0, 198.0, 209.0, 228.0], 0.0, "Dodge, RGB greys");
}

#[test]
fn dodge_keeps_the_rgb_curve_where_the_reference_was_not_measured() {
    keeps_rgb_curve_where_not_measured("paint.dodge", false);
}

#[test]
fn live_dodge_in_grayscale_matches_the_commit() {
    live_matches_commit("paint.dodge");
}

#[test]
fn single_channel_dodge_curve_is_monotone_and_bounded() {
    curve_is_monotone_and_bounded(false);
}
