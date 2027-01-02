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

fn eval_curve_at(curve: &[CurvePoint], level: u8) -> f32 {
    let lut = photocraft_compose::adjust::curve_lut(curve);
    let idx = ((usize::from(level) * (lut.len() - 1)) + 127) / 255;
    lut[idx] * 255.0
}

#[test]
fn neutral_gray_pick_with_unequal_channel_endpoints_produces_neutral_output() {
    // Unequal black endpoints [16, 48, 80], white 255, neutral sample [128, 128, 128].
    let black = curves_eyedropper(&json!({}), CurvesEyedropper::Black, [16.0 / 255.0, 48.0 / 255.0, 80.0 / 255.0], ColorMode::Rgb).unwrap();
    let gray = curves_eyedropper(&to_params(&black), CurvesEyedropper::NeutralGray, [128.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    let channels = curve_channels(&gray);
    let mut outputs = [0.0f32; 3];
    for (c, (curve, expected_black)) in channels.iter().zip([16.0, 48.0, 80.0]).enumerate() {
        assert_eq!(curve.len(), 3, "channel {c}: {curve:?}");
        assert_point_near(&curve[0], expected_black, 0.0, 1.0, "kept black end");
        assert_point_near(&curve[1], curve[1].input * 255.0, 127.0, 1.0, "gray mid output");
        assert_point_near(&curve[2], 255.0, 255.0, 1.0, "kept white end");
        assert!(curve[0].input < curve[1].input && curve[1].input < curve[2].input, "midpoint strictly inside endpoints: {curve:?}");
        outputs[c] = eval_curve_at(curve, 128);
    }
    let min_out = outputs[0].min(outputs[1]).min(outputs[2]);
    let max_out = outputs[0].max(outputs[1]).max(outputs[2]);
    assert!(max_out - min_out <= 1.0, "neutral sample [128, 128, 128] must map to equal outputs within 1 level, got {outputs:?}");

    // Unequal white endpoints [200, 220, 240], black 0, neutral sample [128, 128, 128].
    let white = curves_eyedropper(&json!({}), CurvesEyedropper::White, [200.0 / 255.0, 220.0 / 255.0, 240.0 / 255.0], ColorMode::Rgb).unwrap();
    let gray_w = curves_eyedropper(&to_params(&white), CurvesEyedropper::NeutralGray, [128.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    let outs_w = std::array::from_fn::<f32, 3, _>(|c| eval_curve_at(&curve_channels(&gray_w)[c], 128));
    let spread_w = outs_w[0].max(outs_w[1]).max(outs_w[2]) - outs_w[0].min(outs_w[1]).min(outs_w[2]);
    assert!(spread_w <= 1.0, "unequal white endpoints must still map [128, 128, 128] neutrally, got {outs_w:?}");
}

#[test]
fn gray_pick_does_not_flatten_channels_with_endpoints_one_level_apart() {
    // Case 1: black pick at 254 with default white at 255.
    let black_254 = curves_eyedropper(&json!({}), CurvesEyedropper::Black, [254.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    let gray_254 = curves_eyedropper(&to_params(&black_254), CurvesEyedropper::NeutralGray, [128.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    for curve in curve_channels(&gray_254) {
        assert_eq!(curve.len(), 2, "narrow channel stays at its two endpoints: {curve:?}");
        assert_point_near(&curve[0], 254.0, 0.0, 1e-2, "black 254 preserved");
        assert_point_near(&curve[1], 255.0, 255.0, 1e-2, "white 255 preserved");
    }

    // Case 2: black pick at 128 followed by white pick at 129.
    let black_128 = curves_eyedropper(&json!({}), CurvesEyedropper::Black, [128.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    let white_129 = curves_eyedropper(&to_params(&black_128), CurvesEyedropper::White, [129.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    let gray_128_129 = curves_eyedropper(&to_params(&white_129), CurvesEyedropper::NeutralGray, [128.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    for curve in curve_channels(&gray_128_129) {
        assert_eq!(curve.len(), 2, "narrow 128..129 channel stays intact: {curve:?}");
        assert_point_near(&curve[0], 128.0, 0.0, 1e-2, "black 128 preserved");
        assert_point_near(&curve[1], 129.0, 255.0, 1e-2, "white 129 preserved");
    }

    // Case 3: fractional black pick at 254.25/255 with white at 255.
    let black_frac = curves_eyedropper(&json!({}), CurvesEyedropper::Black, [254.25 / 255.0; 3], ColorMode::Rgb).unwrap();
    let gray_frac = curves_eyedropper(&to_params(&black_frac), CurvesEyedropper::NeutralGray, [128.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    for curve in curve_channels(&gray_frac) {
        assert_eq!(curve.len(), 2, "fractional narrow channel stays intact: {curve:?}");
        assert_point_near(&curve[0], 254.25, 0.0, 0.05, "black 254.25 preserved");
        assert_point_near(&curve[1], 255.0, 255.0, 1e-2, "white 255 preserved");
    }
}

#[test]
fn white_or_black_pick_preserves_user_placed_127_midpoint_and_grayscale_master() {
    // User-placed inner point at output 127 on unmoved RGB endpoints survives a white pick at 208.
    let base_rgb = json!({
        "red": [[0, 0], [80, 127], [255, 255]],
        "green": [[0, 0], [80, 127], [255, 255]],
        "blue": [[0, 0], [80, 127], [255, 255]]
    });
    let white_rgb = curves_eyedropper(&base_rgb, CurvesEyedropper::White, [208.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    for curve in curve_channels(&white_rgb) {
        assert_eq!(curve.len(), 3, "user-placed output-127 point must survive: {curve:?}");
        assert_point_near(&curve[0], 0.0, 0.0, 1e-2, "black end");
        assert_point_near(&curve[1], 80.0 * 208.0 / 255.0, 127.0, 0.1, "scaled user midpoint");
        assert_point_near(&curve[2], 208.0, 255.0, 1e-2, "white end");
    }

    // Single-channel user-placed output-127 point with moved endpoints survives a white pick.
    let base_single = json!({
        "red": [[48, 0], [120, 127], [255, 255]],
        "green": [[48, 0], [255, 255]],
        "blue": [[48, 0], [255, 255]]
    });
    let white_single = curves_eyedropper(&base_single, CurvesEyedropper::White, [208.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    let red = &curve_channels(&white_single)[0];
    assert_eq!(red.len(), 3, "single-channel user point at output 127 must survive: {red:?}");
    assert_point_near(&red[1], 120.0 * 208.0 / 255.0, 127.0, 0.1, "scaled single-channel user midpoint");

    // Grayscale master with an inner point at output 127 survives white and black picks.
    let base_gray = json!({"points": [[48, 0], [120, 127], [255, 255]]});
    let white_gray = curves_eyedropper(&base_gray, CurvesEyedropper::White, [208.0 / 255.0; 3], ColorMode::Grayscale).unwrap();
    let Adjustment::Curves { master, .. } = &white_gray else { panic!("expected curves") };
    assert_eq!(master.len(), 3, "grayscale master inner point at output 127 must survive: {master:?}");
    assert_point_near(&master[1], 120.0 * 208.0 / 255.0, 127.0, 0.1, "scaled grayscale midpoint");

    // User-placed output-127 midpoints on moved RGB endpoints (all channels shifted the same way,
    // e.g. brightness boost at 120 or darkening at 180) survive a white pick at 208.
    for mid_in in [120.0f32, 180.0f32] {
        let base_moved = json!({
            "red": [[48, 0], [mid_in, 127], [255, 255]],
            "green": [[48, 0], [mid_in, 127], [255, 255]],
            "blue": [[48, 0], [mid_in, 127], [255, 255]]
        });
        let white_moved = curves_eyedropper(&base_moved, CurvesEyedropper::White, [208.0 / 255.0; 3], ColorMode::Rgb).unwrap();
        for curve in curve_channels(&white_moved) {
            assert_eq!(curve.len(), 3, "user-placed midpoint {mid_in} on moved endpoints must survive: {curve:?}");
            assert_point_near(&curve[0], 48.0, 0.0, 1e-2, "kept black end");
            assert_point_near(&curve[1], mid_in * 208.0 / 255.0, 127.0, 0.1, "scaled user midpoint");
            assert_point_near(&curve[2], 208.0, 255.0, 1e-2, "white end");
        }
    }

    // By contrast, a true neutral gray pick after a moved black endpoint still has its midpoint
    // replaced by a subsequent white pick.
    let black = curves_eyedropper(&json!({}), CurvesEyedropper::Black, [48.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    let gray = curves_eyedropper(&to_params(&black), CurvesEyedropper::NeutralGray, [128.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    let white = curves_eyedropper(&to_params(&gray), CurvesEyedropper::White, [208.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    for curve in curve_channels(&white) {
        assert_eq!(curve.len(), 2, "gray-pick midpoint must still be replaced by white pick: {curve:?}");
        assert_point_near(&curve[0], 48.0, 0.0, 1e-2, "kept black end");
        assert_point_near(&curve[1], 208.0, 255.0, 1e-2, "white end");
    }
}

#[test]
fn endpoint_picks_keep_manual_points_with_the_same_coordinates_as_gray_picks() {
    let points = json!({
        "red": [[48, 0], [106, 127], [255, 255]],
        "green": [[48, 0], [153, 127], [255, 255]],
        "blue": [[48, 0], [189, 127], [255, 255]]
    });
    for (picker, point) in [(CurvesEyedropper::Black, "black"), (CurvesEyedropper::White, "white")] {
        let mut s = test_session();
        s.execute("layer.newAdjustmentLayer.curves", points.clone()).unwrap();
        s.execute("layer.setAdjustment", json!({"eyedropper": {"point": point, "at": [170, 30]}})).unwrap();
        let d = s.active().unwrap();
        let LayerContent::Adjustment(layer) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("expected adjustment layer") };
        let destructive = curves_eyedropper(&points, picker, [128.0 / 255.0; 3], ColorMode::Rgb).unwrap();
        for adjustment in [layer, &destructive] {
            for curve in curve_channels(adjustment) {
                assert_eq!(curve.len(), 3, "{point} pick kept the manual midpoint: {curve:?}");
                assert_point_near(&curve[1], curve[1].input * 255.0, 127.0, 0.01, "manual midpoint output");
            }
        }
    }
}

#[test]
fn a_manual_edit_clears_the_gray_pick_midpoint_for_its_channel() {
    let mut s = test_session();
    s.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    s.execute("layer.setAdjustment", json!({"eyedropper": {"point": "black", "at": [70, 30]}})).unwrap();
    s.execute("layer.setAdjustment", json!({"eyedropper": {"point": "gray", "at": [90, 90]}})).unwrap();
    s.execute("layer.setAdjustment", json!({"red": [[48, 0], [106, 127], [255, 255]]})).unwrap();
    s.execute("layer.setAdjustment", json!({"eyedropper": {"point": "white", "at": [170, 30]}})).unwrap();
    let d = s.active().unwrap();
    let LayerContent::Adjustment(layer) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("expected adjustment layer") };
    let [red, green, blue] = curve_channels(layer);
    assert_eq!(red.len(), 3, "red was edited by hand: {red:?}");
    assert_point_near(&red[1], 106.0 * 128.0 / 255.0, 127.0, 0.05, "scaled manual midpoint");
    for curve in [green, blue] {
        assert_eq!(curve.len(), 2, "white pick replaced the gray midpoint: {curve:?}");
        assert_point_near(&curve[0], 48.0, 0.0, 0.01, "kept black end");
    }
}

#[test]
fn gray_pick_can_neutralize_a_sample_clipped_at_one_channel_endpoint() {
    let black = curves_eyedropper(&json!({}), CurvesEyedropper::Black, [16.0 / 255.0, 48.0 / 255.0, 128.0 / 255.0], ColorMode::Rgb).unwrap();
    let gray = curves_eyedropper(&to_params(&black), CurvesEyedropper::NeutralGray, [128.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    for (curve, black_level) in curve_channels(&gray).iter().zip([16.0, 48.0, 128.0]) {
        assert_point_near(&curve[0], black_level, 0.0, 0.01, "kept black end");
        assert_point_near(&curve[2], 255.0, 255.0, 0.01, "kept white end");
        assert!(eval_curve_at(curve, 128) <= 1.0, "gray sample should match the clipped channel: {curve:?}");
    }
}

#[test]
fn gray_pick_on_chromatic_sample_keeps_a_midpoint_only_when_end_points_leave_a_level_each_side() {
    // Each gap would be 0.75 level, less than the one-level margin on both sides of the midpoint.
    let base = json!({
        "red": [[128, 0], [129.5, 255]],
        "green": [[128, 0], [129.5, 255]],
        "blue": [[128, 0], [129.5, 255]]
    });
    let gray = curves_eyedropper(&base, CurvesEyedropper::NeutralGray, [30.0 / 255.0, 60.0 / 255.0, 90.0 / 255.0], ColorMode::Rgb).unwrap();
    for curve in curve_channels(&gray) {
        assert_eq!(curve.len(), 2, "channel too narrow for the margin stays straight: {curve:?}");
    }
}

#[test]
fn gray_pick_on_narrow_channels_keeps_the_sample_neutral_after_serialization() {
    let base = json!({
        "red": [[197, 0], [203.84, 255]],
        "green": [[197, 0], [203.86, 255]],
        "blue": [[197, 0], [199.38, 255]]
    });
    let gray = curves_eyedropper(&base, CurvesEyedropper::NeutralGray, [199.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    // The saved form is what the destructive dialog applies.
    let saved = from_params("curves", &to_params(&gray), None, ColorMode::Rgb).unwrap();
    let outs = std::array::from_fn::<f32, 3, _>(|c| (photocraft_compose::adjust::curve_samples::<256>(&curve_channels(&saved)[c])[199] * 255.0).round());
    let spread = outs[0].max(outs[1]).max(outs[2]) - outs[0].min(outs[1]).min(outs[2]);
    assert!(spread <= 1.0, "saved curves must map the gray sample within one level, got {outs:?}");
}

#[test]
fn gray_pick_midpoints_keep_a_level_from_end_points_on_a_very_narrow_channel() {
    // Red's valid range for a midpoint is 0.04 level wide; the nearby grid options must not reach
    // past it and leave less than a level to an end point.
    let base = json!({
        "red": [[128, 0], [130.04, 255]],
        "green": [[0, 0], [255, 255]],
        "blue": [[16, 0], [255, 255]]
    });
    let gray = curves_eyedropper(&base, CurvesEyedropper::NeutralGray, [129.0 / 255.0; 3], ColorMode::Rgb).unwrap();
    for curve in curve_channels(&gray) {
        if let [first, mid, last] = curve.as_slice() {
            assert!((mid.input - first.input) * 255.0 >= 1.0 - 0.006, "midpoint too close to the black end: {curve:?}");
            assert!((last.input - mid.input) * 255.0 >= 1.0 - 0.006, "midpoint too close to the white end: {curve:?}");
        }
    }
}

#[test]
fn gray_pick_on_a_fractional_sample_is_judged_at_the_sample_not_a_rounded_level() {
    // A 16-bit sample near level 80.249 renders through the interpolated table, not level 80.
    let base = json!({
        "red": [[16, 0], [255, 255]],
        "green": [[48, 0], [255, 255]],
        "blue": [[80, 0], [255, 255]]
    });
    let value = 20624.0 / 65535.0;
    let gray = curves_eyedropper(&base, CurvesEyedropper::NeutralGray, [value; 3], ColorMode::Rgb).unwrap();
    let saved = from_params("curves", &to_params(&gray), None, ColorMode::Rgb).unwrap();
    let outs = std::array::from_fn::<f32, 3, _>(|c| {
        let curve = &curve_channels(&saved)[c];
        let lut = photocraft_compose::adjust::curve_lut(curve);
        let f = value * (lut.len() - 1) as f32;
        let i = f.floor() as usize;
        (lut[i] + (lut[(i + 1).min(lut.len() - 1)] - lut[i]) * (f - i as f32)) * 255.0
    });
    let spread = outs[0].max(outs[1]).max(outs[2]) - outs[0].min(outs[1]).min(outs[2]);
    assert!(spread <= 1.0, "the rendered sample must be neutral within one level, got {outs:?}");
}
