//! Dodge uses the reference's single-channel curves in an 8-bit Grayscale document and on a layer
//! mask, at every range and exposure (#12689, #33510), and the single-channel curve at 50 % in 16-bit
//! Grayscale and, in 8 bits, on an alpha channel, the Quick Mask and one colour channel (#33508);
//! RGB documents have their own (#12680), and the cases the reference wasn't measured in keep the
//! luma curve. The helpers live in `burn_grayscale_tests`.

use super::burn_grayscale_tests::{
    GREYS, alpha_channel, assert_near, click_each, click_red_channel, curve_is_monotone_and_bounded, doc, keeps_luma_curve_where_not_measured,
    live_matches_commit, masked, quick_mask,
};
use photocraft_algo::retouch::{ToneRange, dodge_burn_by_luma, single_channel_midtones};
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
fn dodge_in_rgb_does_not_take_the_grayscale_curve() {
    // Measured in the reference (#12680): greys 32, 128 and 224 in an 8-bit RGB document.
    let got = click_each(&mut doc("rgb", 8), "paint.dodge", &json!({}));
    assert_near(&[got[0], got[2], got[5]], &[34.0, 145.0, 230.0], 2.0, "Dodge, RGB greys");
}

#[test]
fn dodge_keeps_the_luma_curve_where_the_reference_was_not_measured() {
    keeps_luma_curve_where_not_measured("paint.dodge", false);
}

/// #12680 measured RGB colour only: CMYK and Lab documents keep the result of moving luma, and one
/// colour channel of an 8-bit RGB document takes the single-channel curve (#33508), the other
/// channels staying as they are.
#[test]
fn dodge_in_cmyk_lab_and_on_one_colour_channel_keeps_moving_luma() {
    for (mode, target) in [("cmyk", None), ("lab", None), ("rgb", Some(json!({"color": 0})))] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 60, "height": 60, "mode": mode})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#c82828"})).unwrap();
        let layer = |s: &crate::Session| {
            let d = s.active().unwrap();
            d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().clone()
        };
        let mut surf = layer(&s);
        let from = surf.rgba(30, 30);
        let toned = if target.is_some() {
            [single_channel_midtones(from[0], false), from[1], from[2]]
        } else {
            dodge_burn_by_luma([from[0], from[1], from[2]], 0.5, ToneRange::Midtones, false)
        };
        // Stored and read back, as the command's result is.
        let encoded = photocraft_raster::from_rgba(&surf.format(), [toned[0], toned[1], toned[2], from[3]]);
        surf.write_region(photocraft_geom::Rect::new(30, 30, 31, 31), &encoded);
        let want = surf.rgba(30, 30);
        let mut p = json!({"points": [[30, 30]], "size": 40, "hardness": 100});
        if let Some(target) = target {
            p["target"] = target;
        }
        s.execute("paint.dodge", p).unwrap();
        let got = layer(&s).rgba(30, 30);
        assert_near(&got.map(|v| v * 255.0), &want.map(|v| v * 255.0), 1.0, mode);
    }
}

/// #33508: measured in the reference, 128 gives 138 on an alpha channel, in Quick Mask and on one
/// colour channel, whatever the other channels hold, and 32 / 128 / 224 give 45 / 139 / 227 in 16-bit
/// Grayscale. Twice the Exposure dodges twice as far.
#[test]
fn dodge_on_the_other_single_channel_targets_matches_grayscale() {
    let got = click_each(&mut doc("gray", 16), "paint.dodge", &json!({}));
    assert_near(&[got[0], got[2], got[5]], &[45.0, 139.0, 227.0], 2.0, "Dodge, 16-bit Grayscale");
    let got = click_each(&mut alpha_channel(), "paint.dodge", &json!({"target": {"channel": 0}}));
    assert_near(&got, &REFERENCE, 2.0, "Dodge, alpha channel");
    let got = click_each(&mut quick_mask(), "paint.dodge", &json!({"target": "quickMask"}));
    assert_near(&got, &REFERENCE, 2.0, "Dodge, Quick Mask");
    let red = |rgb, exposure| click_red_channel("paint.dodge", rgb, exposure);
    for (from, want) in [([128, 128, 128], [138.0, 128.0, 128.0]), ([200, 40, 40], [205.0, 40.0, 40.0]), ([255, 0, 0], [255.0, 0.0, 0.0])] {
        assert_near(&red(from, 50), &want, 2.0, &format!("Dodge, Red of {from:?}"));
    }
    let (less, half, full) = (red([128; 3], 49)[0], red([128; 3], 50)[0], red([128; 3], 100)[0]);
    assert!(less <= half && half < full, "Red of a grey: 49 / 50 / 100 % give {less} / {half} / {full}");
    assert_near(&[full - 128.0], &[2.0 * (half - 128.0)], 2.0, "Dodge grows linearly with Exposure");
}

#[test]
fn live_dodge_in_grayscale_matches_the_commit() {
    live_matches_commit("paint.dodge");
}

#[test]
fn single_channel_dodge_curve_is_monotone_and_bounded() {
    curve_is_monotone_and_bounded(false);
}
