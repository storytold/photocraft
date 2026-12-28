//! #27894: the eight special modes take Fill's opacity and the selection's coverage inside the
//! blend, as a layer's Fill; the other modes keep mixing the finished blend with the base.

use super::*;
use photocraft_color::PixelFormat;
use photocraft_compose::psblend::fill_is_special;
use photocraft_raster::Surface;
use serde_json::json;

const COLOR: [f32; 3] = [200.0, 90.0, 30.0];

/// An 8×8 RGB document whose one layer is `base` (8-bit levels) at `alpha`.
fn doc(depth: u32, base: [f32; 3], alpha: f32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "rgb", "depth": depth, "background": "transparent"})).unwrap();
    s.edit("base", |doc, _| {
        let [r, g, b] = base.map(|v| v / 255.0);
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 8, 8), &[r, g, b, alpha]);
        Ok(())
    })
    .unwrap();
    s
}

/// Selects every pixel at `coverage`.
fn select(s: &mut Session, coverage: f32) {
    s.edit("select", |doc, _| {
        let mut sel = Surface::new(PixelFormat::GRAY8);
        sel.fill_rect(Rect::new(0, 0, 8, 8), &[coverage]);
        doc.selection = Some(sel);
        Ok(())
    })
    .unwrap();
}

fn pixel(s: &Session) -> [f32; 4] {
    s.active().unwrap().doc.layers[0].surface().unwrap().rgba(3, 3)
}

/// The layer's pixel after filling it with [`COLOR`].
fn filled(s: &mut Session, mode: BlendMode, opacity: u32, preserve: bool) -> [f32; 4] {
    let color = COLOR.map(|v| v / 255.0);
    s.execute(CMD, json!({"contents": "color", "color": color, "mode": mode.label(), "opacity": opacity, "preserveTransparency": preserve})).unwrap();
    pixel(s)
}

fn assert_near(got: [f32; 4], want: [f32; 3], tolerance: f32, what: &str) {
    assert!(got.iter().zip(want).all(|(g, w)| (g * 255.0 - w).abs() <= tolerance), "{what}: got {:?}, want {want:?}", got.map(|v| v * 255.0));
}

/// The reference application's pixels for [`COLOR`] at 70 %.
#[test]
fn seventy_percent_gives_the_measured_pixels_at_8_and_16_bit() {
    let measured = [
        (BlendMode::LinearDodge, 128.0, [255.0, 191.0, 149.0]),
        (BlendMode::ColorBurn, 128.0, [105.0, 22.0, 0.0]),
        (BlendMode::LinearBurn, 128.0, [89.0, 12.0, 0.0]),
        (BlendMode::ColorDodge, 128.0, [255.0, 170.0, 139.0]),
        (BlendMode::VividLight, 128.0, [213.0, 95.0, 0.0]),
        (BlendMode::LinearLight, 128.0, [229.0, 74.0, 0.0]),
        (BlendMode::HardMix, 128.0, [255.0, 43.0, 0.0]),
        (BlendMode::Difference, 128.0, [12.0, 65.0, 107.0]),
        (BlendMode::ColorDodge, 60.0, [133.0, 80.0, 65.0]),
        (BlendMode::HardMix, 60.0, [73.0, 0.0, 0.0]),
    ];
    for depth in [8, 16] {
        for (mode, base, want) in measured {
            for preserve in [false, true] {
                let got = filled(&mut doc(depth, [base; 3], 1.0), mode, 70, preserve);
                assert_near(got, want, 2.0, &format!("{mode:?} over {base}, {depth}-bit, preserve {preserve}"));
                assert_eq!(got[3], 1.0);
            }
        }
    }
}

/// The other modes at 70 %, and every mode at 100 %, mix the full-strength blend with the base.
#[test]
fn other_modes_and_full_opacity_keep_the_plain_mix() {
    let base = [60.0, 128.0, 170.0];
    let [b, c] = [base, COLOR].map(|v| v.map(|v| v / 255.0));
    for mode in BlendMode::LAYER_MODES.into_iter().filter(|m| *m != BlendMode::Dissolve) {
        for opacity in [70, 100] {
            if opacity < 100 && fill_is_special(mode) {
                continue;
            }
            let want = photocraft_color::blend::composite(mode, [b[0], b[1], b[2], 1.0], [c[0], c[1], c[2], 1.0], opacity as f32 / 100.0);
            let got = filled(&mut doc(16, base, 1.0), mode, opacity, false);
            assert_near(got, [want[0], want[1], want[2]].map(|v| v * 255.0), 0.1, &format!("{mode:?} {opacity} %"));
        }
    }
}

/// The reference application's pixels under a half-selected mask (128 of 255), at 100 % and 70 %:
/// the coverage is inside the blend too, one factor with the opacity.
#[test]
fn a_soft_selection_gives_the_measured_pixels() {
    let measured = [
        (BlendMode::ColorBurn, [112.0, 67.0, 27.0], [118.0, 91.0, 71.0]),
        (BlendMode::LinearBurn, [100.0, 45.0, 15.0], [109.0, 70.0, 49.0]),
        (BlendMode::ColorDodge, [211.0, 155.0, 136.0], [177.0, 146.0, 134.0]),
        (BlendMode::LinearDodge, [228.0, 173.0, 143.0], [199.0, 160.0, 139.0]),
        (BlendMode::VividLight, [179.0, 106.0, 49.0], [160.0, 113.0, 81.0]),
        (BlendMode::LinearLight, [200.0, 89.0, 29.0], [178.0, 101.0, 58.0]),
        (BlendMode::HardMix, [201.0, 92.0, 32.0], [168.0, 108.0, 76.0]),
        (BlendMode::Difference, [28.0, 83.0, 113.0], [57.0, 96.0, 117.0]),
        // The other modes fade by the coverage: Multiply is 100,45,15 at full strength.
        (BlendMode::Multiply, [114.2, 86.6, 71.5], [118.3, 99.0, 88.4]),
    ];
    for (mode, at_100, at_70) in measured {
        for (opacity, want) in [(100, at_100), (70, at_70)] {
            let mut s = doc(8, [128.0; 3], 1.0);
            select(&mut s, 128.0 / 255.0);
            let got = filled(&mut s, mode, opacity, false);
            assert_near(got, want, 2.0, &format!("{mode:?} {opacity} % half selected"));
        }
    }
}

/// Empty pixels take the fill colour at the opacity's alpha; Preserve Transparency leaves them
/// empty and gives a half-transparent pixel the colour an opaque one gets.
#[test]
fn transparent_pixels_keep_their_alpha_rules() {
    for mode in BlendMode::LAYER_MODES.into_iter().filter(|m| fill_is_special(*m)) {
        let empty = filled(&mut doc(16, [0.0; 3], 0.0), mode, 70, false);
        assert_near(empty, COLOR, 0.1, &format!("{mode:?} over nothing"));
        assert!((empty[3] - 0.7).abs() < 1e-3, "{mode:?}: {empty:?}");

        assert_eq!(filled(&mut doc(16, [0.0; 3], 0.0), mode, 70, true)[3], 0.0, "{mode:?}");
        let opaque = filled(&mut doc(16, [128.0; 3], 1.0), mode, 70, true);
        let half = filled(&mut doc(16, [128.0; 3], 0.5), mode, 70, true);
        assert_near(half, [opaque[0], opaque[1], opaque[2]].map(|v| v * 255.0), 0.1, &format!("{mode:?}, half transparent"));
        assert!((half[3] - 0.5).abs() < 1e-3, "{mode:?}: {half:?}");
    }
}

/// 32-bit documents fade the finished blend: Difference at 70 % over 55 gives 118,41,34, not 85,8,34.
#[test]
fn a_32_bit_document_fades_the_finished_blend() {
    let got = filled(&mut doc(32, [55.0; 3], 1.0), BlendMode::Difference, 70, false);
    assert_near(got, [118.0, 41.0, 34.0], 1.0, "Difference 70 %, 32-bit");
}

/// Half-transparent pixels (128 grey at 50 %) as the reference application shows them over black.
#[test]
fn half_transparent_pixels_give_the_measured_composite() {
    let measured = [
        (BlendMode::ColorBurn, [123.0, 43.0, 10.0]),
        (BlendMode::ColorDodge, [197.0, 117.0, 80.0]),
        (BlendMode::HardMix, [197.0, 53.0, 10.0]),
        (BlendMode::Difference, [76.0, 64.0, 64.0]),
    ];
    for (mode, want) in measured {
        let got = filled(&mut doc(8, [128.0; 3], 0.5), mode, 70, false);
        assert!((got[3] - 0.85).abs() < 0.01, "{mode:?}: {got:?}");
        assert_near([got[0] * got[3], got[1] * got[3], got[2] * got[3], 1.0], want, 2.0, &format!("{mode:?} over half-transparent grey"));
    }
}

/// An alpha channel at 128, filled in Difference at 60 %: the reference application gives 40.
#[test]
fn an_alpha_channel_takes_the_opacity_inside_the_blend() {
    let mut s = doc(8, [128.0; 3], 1.0);
    s.edit("channel", |doc, _| {
        let mut surf = Surface::new(PixelFormat::GRAY8);
        surf.fill_rect(Rect::new(0, 0, 8, 8), &[128.0 / 255.0]);
        doc.channels.push(photocraft_doc::AlphaChannel::new("Alpha 1", surf));
        Ok(())
    })
    .unwrap();
    s.execute(CMD, json!({"contents": "color", "color": "#33cc66", "mode": "Difference", "opacity": 60, "target": {"channel": 0}})).unwrap();
    let got = s.active().unwrap().doc.channels[0].surface.sample_channel(3, 3, 0) * 255.0;
    assert!((got - 40.0).abs() <= 2.0, "got {got}");
}
