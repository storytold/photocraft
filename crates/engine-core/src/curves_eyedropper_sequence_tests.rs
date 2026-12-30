//! #25619: Curves black, gray and white eyedropper sequence.
use super::*;
use photocraft_color::{PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerContent};
use photocraft_geom::{Rect, Size};
use photocraft_raster::Surface;

const GRAY_STRIPS: [u8; 17] = [0, 16, 32, 48, 64, 80, 96, 112, 128, 144, 160, 176, 192, 208, 224, 240, 255];
const COLOR_STRIPS: [[u8; 3]; 6] = [[200, 50, 50], [50, 200, 50], [50, 50, 200], [255, 128, 0], [30, 60, 90], [128, 128, 128]];
const STRIP_W: i32 = 20;

/// The issue's 340 x 120 RGB 8-bit test document: 17 gray strips across the top half,
/// 6 colour strips (and white remainder) across the bottom half.
fn test_session() -> crate::Session {
    let mut doc = Document::new("Curves eyedropper sequence", Size::new(340, 120), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    pixels.fill_rect(Rect::from_xywh(0, 0, 340, 120), &[1.0, 1.0, 1.0, 1.0]);
    for (i, g) in GRAY_STRIPS.iter().enumerate() {
        let v = f32::from(*g) / 255.0;
        pixels.fill_rect(Rect::from_xywh(i as i32 * STRIP_W, 0, STRIP_W as u32, 60), &[v, v, v, 1.0]);
    }
    for (i, c) in COLOR_STRIPS.iter().enumerate() {
        let px = [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0];
        pixels.fill_rect(Rect::from_xywh(i as i32 * STRIP_W, 60, STRIP_W as u32, 60), &px);
    }
    let layer = Layer::new("Strips", LayerContent::Raster(pixels));
    let id = layer.id;
    doc.layers.push(layer);
    let mut s = crate::session();
    s.add_document(doc, None);
    s.select_layer(id).unwrap();
    s
}

fn curve_channels(adj: &Adjustment) -> &[Vec<CurvePoint>; 3] {
    match adj {
        Adjustment::Curves { per_channel, .. } => per_channel,
        _ => panic!("expected curves"),
    }
}

fn assert_point_near(point: &CurvePoint, input_level: f32, output_level: f32, tol: f32, label: &str) {
    let got_in = point.input * 255.0;
    let got_out = point.output * 255.0;
    assert!(
        (got_in - input_level).abs() <= tol && (got_out - output_level).abs() <= tol,
        "{label}: expected ({input_level}, {output_level}) within {tol}, got ({got_in:.2}, {got_out:.2})"
    );
}

fn assert_rgb_near(got: [u8; 3], expected: [u8; 3], label: &str) {
    for c in 0..3 {
        assert!((i16::from(got[c]) - i16::from(expected[c])).abs() <= 1, "{label}: expected {expected:?}, got {got:?}");
    }
}

fn assert_measured_pixels(pixel_at: impl Fn(i32, i32) -> [u8; 3], case: &str) {
    let expected_grays: [u8; 17] = [0, 0, 0, 0, 51, 102, 153, 204, 255, 255, 255, 255, 255, 255, 255, 255, 255];
    for (i, expected) in expected_grays.iter().enumerate() {
        let got = pixel_at(i as i32 * STRIP_W + 10, 30);
        assert_rgb_near(got, [*expected; 3], &format!("{case}: gray strip {}", GRAY_STRIPS[i]));
    }
    for (idx, expected) in [(0, [255, 6, 6]), (3, [255, 255, 0]), (4, [0, 38, 134])] {
        let got = pixel_at(idx * STRIP_W + 10, 90);
        assert_rgb_near(got, expected, &format!("{case}: color strip {:?}", COLOR_STRIPS[idx as usize]));
    }
}

fn sample_surface_rgb(surface: &Surface, x: i32, y: i32) -> [u8; 3] {
    let px = surface.pixel(x, y);
    std::array::from_fn(|c| (px[c] * 255.0).round() as u8)
}

#[test]
fn curves_layer_black_gray_white_sequence_matches_measured_points_and_pixels() {
    let mut s = test_session();
    s.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();

    // 1. Black eyedropper on gray 48 (strip 3: x in 60..80, y in 0..60).
    s.execute("layer.setAdjustment", json!({"eyedropper": {"point": "black", "at": [70, 30]}})).unwrap();
    {
        let d = s.active().unwrap();
        let LayerContent::Adjustment(adj) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("expected adjustment layer") };
        for curve in curve_channels(adj) {
            assert_eq!(curve.len(), 2, "{curve:?}");
            assert_point_near(&curve[0], 48.0, 0.0, 1.0, "black pick start");
            assert_point_near(&curve[1], 255.0, 255.0, 1.0, "black pick end");
        }
    }

    // 2. Gray eyedropper on (30, 60, 90) (colour strip 4: x in 80..100, y in 60..120).
    s.execute("layer.setAdjustment", json!({"eyedropper": {"point": "gray", "at": [90, 90]}})).unwrap();
    {
        let d = s.active().unwrap();
        let LayerContent::Adjustment(adj) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("expected adjustment layer") };
        for (curve, expected_mid) in curve_channels(adj).iter().zip([106.0, 153.0, 189.0]) {
            assert_eq!(curve.len(), 3, "{curve:?}");
            assert_point_near(&curve[0], 48.0, 0.0, 1.0, "gray pick start");
            assert_point_near(&curve[1], expected_mid, 127.0, 1.0, "gray pick mid");
            assert_point_near(&curve[2], 255.0, 255.0, 1.0, "gray pick end");
            assert!(curve[0].input < curve[1].input && curve[1].input < curve[2].input, "midpoint must stay between end points: {curve:?}");
        }
    }

    // 3. White eyedropper on gray 128 (strip 8: x in 160..180, y in 0..60).
    s.execute("layer.setAdjustment", json!({"eyedropper": {"point": "white", "at": [170, 30]}})).unwrap();
    let d = s.active().unwrap();
    let LayerContent::Adjustment(adj) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("expected adjustment layer") };
    for curve in curve_channels(adj) {
        assert_eq!(curve.len(), 2, "white pick replaces the gray midpoint: {curve:?}");
        assert_point_near(&curve[0], 48.0, 0.0, 1.0, "white pick kept black");
        assert_point_near(&curve[1], 128.0, 255.0, 1.0, "white pick end");
    }

    assert_measured_pixels(
        |x, y| {
            let px = photocraft_compose::render(&d.doc, Rect::from_xywh(x, y, 1, 1)).px[0];
            std::array::from_fn(|c| (px[c] * 255.0).round() as u8)
        },
        "curves layer",
    );
}

#[test]
fn destructive_curves_black_gray_white_sequence_matches_measured_points_and_pixels() {
    let mut s = test_session();

    // Chain the three eyedroppers through the destructive path's eyedropper resolver,
    // then apply the final pick via `image.adjustments.curves` with `eyedropper`.
    let after_black = eyedropper_from_params(&s, "curves", &json!({"eyedropper": {"point": "black", "at": [70, 30]}})).unwrap().unwrap();
    for curve in curve_channels(&after_black) {
        assert_eq!(curve.len(), 2, "{curve:?}");
        assert_point_near(&curve[0], 48.0, 0.0, 1.0, "destructive black start");
        assert_point_near(&curve[1], 255.0, 255.0, 1.0, "destructive black end");
    }

    let mut gray_params = to_params(&after_black);
    gray_params.as_object_mut().unwrap().insert("eyedropper".into(), json!({"point": "gray", "at": [90, 90]}));
    let after_gray = eyedropper_from_params(&s, "curves", &gray_params).unwrap().unwrap();
    for (curve, expected_mid) in curve_channels(&after_gray).iter().zip([106.0, 153.0, 189.0]) {
        assert_eq!(curve.len(), 3, "{curve:?}");
        assert_point_near(&curve[0], 48.0, 0.0, 1.0, "destructive gray start");
        assert_point_near(&curve[1], expected_mid, 127.0, 1.0, "destructive gray mid");
        assert_point_near(&curve[2], 255.0, 255.0, 1.0, "destructive gray end");
    }

    let mut white_params = to_params(&after_gray);
    white_params.as_object_mut().unwrap().insert("eyedropper".into(), json!({"point": "white", "at": [170, 30]}));
    let after_white = eyedropper_from_params(&s, "curves", &white_params).unwrap().unwrap();
    for curve in curve_channels(&after_white) {
        assert_eq!(curve.len(), 2, "{curve:?}");
        assert_point_near(&curve[0], 48.0, 0.0, 1.0, "destructive white kept black");
        assert_point_near(&curve[1], 128.0, 255.0, 1.0, "destructive white end");
    }

    s.execute("image.adjustments.curves", white_params).unwrap();
    let d = s.active().unwrap();
    let LayerContent::Raster(surface) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("expected raster layer") };
    assert_measured_pixels(|x, y| sample_surface_rgb(surface, x, y), "destructive curves");
}

#[test]
fn gray_pick_never_places_a_point_outside_moved_end_points() {
    let black = curves_eyedropper(&json!({}), CurvesEyedropper::Black, [48.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    for sample in [[0.0, 60.0 / 255.0, 120.0 / 255.0], [1.0, 0.5, 0.0], [0.0, 0.0, 0.0], [1.0, 1.0, 1.0]] {
        let gray = curves_eyedropper(&to_params(&black), CurvesEyedropper::NeutralGray, sample, ColorMode::Rgb).unwrap();
        for curve in curve_channels(&gray) {
            assert_eq!(curve.len(), 3, "{sample:?}: {curve:?}");
            assert!(curve[0].input < curve[1].input && curve[1].input < curve[2].input, "{sample:?}: {curve:?}");
            assert_point_near(&curve[0], 48.0, 0.0, 1.0, "start preserved");
            assert_point_near(&curve[2], 255.0, 255.0, 1.0, "end preserved");
        }
    }
}

#[test]
fn black_pick_after_white_and_gray_replaces_midpoint_and_keeps_white_end_point() {
    let white = curves_eyedropper(&json!({}), CurvesEyedropper::White, [208.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    let gray = curves_eyedropper(&to_params(&white), CurvesEyedropper::NeutralGray, [30.0 / 255.0, 60.0 / 255.0, 90.0 / 255.0], ColorMode::Rgb).unwrap();
    for curve in curve_channels(&gray) {
        assert_eq!(curve.len(), 3, "{curve:?}");
        assert!(curve[0].input < curve[1].input && curve[1].input < curve[2].input, "{curve:?}");
    }
    let black = curves_eyedropper(&to_params(&gray), CurvesEyedropper::Black, [48.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    for curve in curve_channels(&black) {
        assert_eq!(curve.len(), 2, "black pick replaces the gray midpoint: {curve:?}");
        assert_point_near(&curve[0], 48.0, 0.0, 1.0, "black end");
        assert_point_near(&curve[1], 208.0, 255.0, 1.0, "white end preserved");
    }
}

#[test]
fn single_black_or_white_pick_on_default_curve_keeps_existing_results() {
    let black = curves_eyedropper(&json!({}), CurvesEyedropper::Black, [48.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    for curve in curve_channels(&black) {
        assert_eq!(curve.len(), 2, "{curve:?}");
        assert_point_near(&curve[0], 48.0, 0.0, 1e-2, "default black");
        assert_point_near(&curve[1], 255.0, 255.0, 1e-2, "default black white-end");
    }
    let white = curves_eyedropper(&json!({}), CurvesEyedropper::White, [128.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    for curve in curve_channels(&white) {
        assert_eq!(curve.len(), 2, "{curve:?}");
        assert_point_near(&curve[0], 0.0, 0.0, 1e-2, "default white black-end");
        assert_point_near(&curve[1], 128.0, 255.0, 1e-2, "default white");
    }
}
