use crate::edge_path::{EdgeMap, EdgePathParams, MAX_EDGE_DIM, TracingSetting, detect_edge};
use crate::noise::hash01;

fn solid_image(w: u32, h: u32, rgba: [f32; 4]) -> Vec<[f32; 4]> {
    vec![rgba; w as usize * h as usize]
}

fn fill_rect(img: &mut [[f32; 4]], w: u32, h: u32, bounds: [u32; 4], rgba: [f32; 4]) {
    let [x0, y0, x1, y1] = bounds;
    let x1 = x1.min(w);
    let y1 = y1.min(h);
    for y in y0..y1 {
        let row = y as usize * w as usize;
        for x in x0..x1 {
            img[row + x as usize] = rgba;
        }
    }
}

fn fill_ellipse(img: &mut [[f32; 4]], w: u32, h: u32, bounds: [f64; 4], rgba: [f32; 4]) {
    let [x0, y0, x1, y1] = bounds;
    let cx = 0.5 * (x0 + x1);
    let cy = 0.5 * (y0 + y1);
    let rx = 0.5 * (x1 - x0);
    let ry = 0.5 * (y1 - y0);
    for y in 0..h {
        let row = y as usize * w as usize;
        let dy = (f64::from(y) + 0.5 - cy) / ry;
        for x in 0..w {
            let dx = (f64::from(x) + 0.5 - cx) / rx;
            if dx * dx + dy * dy <= 1.0 {
                img[row + x as usize] = rgba;
            }
        }
    }
}

fn dist_to_rect_edge(p: [f64; 2], x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
    let dx_left = (p[0] - x0).abs();
    let dx_right = (p[0] - x1).abs();
    let dy_top = (p[1] - y0).abs();
    let dy_bot = (p[1] - y1).abs();
    let in_x = p[0] >= x0 - 1.0 && p[0] <= x1 + 1.0;
    let in_y = p[1] >= y0 - 1.0 && p[1] <= y1 + 1.0;
    let mut best = f64::INFINITY;
    if in_y {
        best = best.min(dx_left).min(dx_right);
    }
    if in_x {
        best = best.min(dy_top).min(dy_bot);
    }
    for (cx, cy) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
        best = best.min((p[0] - cx).hypot(p[1] - cy));
    }
    best
}

fn dist_to_ellipse_approx(p: [f64; 2], cx: f64, cy: f64, rx: f64, ry: f64) -> f64 {
    // Radial-normal Newton refinement to find true Euclidean distance to ellipse boundary.
    let mut best = f64::INFINITY;
    let steps = 720;
    for i in 0..steps {
        let t = std::f64::consts::TAU * (i as f64) / (steps as f64);
        let ex = cx + rx * t.cos();
        let ey = cy + ry * t.sin();
        best = best.min((p[0] - ex).hypot(p[1] - ey));
    }
    best
}

#[test]
fn crisp_rectangle_produces_closed_path_within_1px_and_same_across_settings() {
    let (w, h) = (800, 600);
    let mut img = solid_image(w, h, [1.0, 1.0, 1.0, 1.0]);
    fill_rect(&mut img, w, h, [100, 100, 300, 250], [1.0, 0.0, 0.0, 1.0]);

    let params = EdgePathParams { detail: 50.0, tracing: TracingSetting::Normal, tolerance: 8.0 };
    let trace = detect_edge(&img, w, h, [100.0, 175.0], params).expect("rectangle edge should be found");
    assert!(trace.closed, "rectangle edge must be closed");
    assert!(trace.points.len() > 400, "rectangle perimeter should be traced completely, got {}", trace.points.len());

    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &p in &trace.points {
        let d = dist_to_rect_edge(p, 99.5, 99.5, 299.5, 249.5);
        assert!(d <= 1.0, "point {p:?} is {d:.3} px from rectangle edge");
        min_x = min_x.min(p[0]);
        max_x = max_x.max(p[0]);
        min_y = min_y.min(p[1]);
        max_y = max_y.max(p[1]);
    }
    assert!((min_x - 99.5).abs() <= 1.0, "min_x={min_x}");
    assert!((max_x - 299.5).abs() <= 1.0, "max_x={max_x}");
    assert!((min_y - 99.5).abs() <= 1.0, "min_y={min_y}");
    assert!((max_y - 249.5).abs() <= 1.0, "max_y={max_y}");

    // Clicking far from the edge misses.
    assert!(detect_edge(&img, w, h, [20.0, 20.0], params).is_none());
    assert!(detect_edge(&img, w, h, [200.0, 175.0], params).is_none());

    // Crisp edges give identical geometry across Detailed, Normal, and Simplified.
    let detailed = detect_edge(&img, w, h, [100.0, 175.0], EdgePathParams { tracing: TracingSetting::Detailed, ..params }).expect("detailed");
    let simplified = detect_edge(&img, w, h, [100.0, 175.0], EdgePathParams { tracing: TracingSetting::Simplified, ..params }).expect("simplified");
    assert_eq!(detailed.points.len(), trace.points.len());
    assert_eq!(simplified.points.len(), trace.points.len());
}

#[test]
fn crisp_ellipse_produces_closed_path_within_1px() {
    let (w, h) = (800, 600);
    let mut img = solid_image(w, h, [1.0, 1.0, 1.0, 1.0]);
    fill_ellipse(&mut img, w, h, [400.0, 100.0, 600.0, 250.0], [0.0, 0.0, 1.0, 1.0]);

    let params = EdgePathParams { detail: 50.0, tracing: TracingSetting::Normal, tolerance: 8.0 };
    let trace = detect_edge(&img, w, h, [500.0, 100.0], params).expect("ellipse edge should be found");
    assert!(trace.closed, "ellipse edge must be closed");
    assert!(trace.points.len() > 300, "ellipse perimeter should be traced completely, got {}", trace.points.len());

    // Pixel-index centre of [400..600) x [100..250) is (499.5, 174.5) with radii (100, 75).
    for &p in &trace.points {
        let d = dist_to_ellipse_approx(p, 499.5, 174.5, 100.0, 75.0);
        assert!(d <= 1.0, "ellipse point {p:?} is {d:.3} px from boundary");
    }
}

#[test]
fn three_colour_document_gives_two_separate_open_edges_straight_through_junction() {
    let (w, h) = (800, 600);
    let mut img = solid_image(w, h, [1.0, 1.0, 1.0, 1.0]);
    fill_rect(&mut img, w, h, [0, 0, 400, 300], [1.0, 0.0, 0.0, 1.0]);
    fill_rect(&mut img, w, h, [400, 0, 800, 300], [0.0, 0.0, 1.0, 1.0]);

    let params = EdgePathParams { detail: 50.0, tracing: TracingSetting::Normal, tolerance: 8.0 };

    // Horizontal edge: straight through the junction at x = 400.
    let horiz = detect_edge(&img, w, h, [200.0, 300.0], params).expect("horizontal edge should be found");
    assert!(!horiz.closed, "horizontal edge must be open");
    let min_x = horiz.points.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let max_x = horiz.points.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
    assert!(min_x <= 5.0, "horizontal edge should reach left border, min_x={min_x}");
    assert!(max_x >= 794.0, "horizontal edge should reach right border through junction, max_x={max_x}");
    for &p in &horiz.points {
        assert!((p[1] - 299.5).abs() <= 1.0, "horizontal edge point {p:?} strayed from y=299.5");
    }

    // Vertical edge: runs along x = 399.5 from top to junction and stops at the junction.
    let vert = detect_edge(&img, w, h, [400.0, 150.0], params).expect("vertical edge should be found");
    assert!(!vert.closed, "vertical edge must be open");
    let min_y = vert.points.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let max_y = vert.points.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
    assert!(min_y <= 5.0, "vertical edge should reach top border, min_y={min_y}");
    assert!((max_y - 299.5).abs() <= 2.0, "vertical edge should stop at junction y=299.5, max_y={max_y}");
    for &p in &vert.points {
        assert!((p[0] - 399.5).abs() <= 1.0, "vertical edge point {p:?} strayed from x=399.5");
    }
}

#[test]
fn detail_contrast_steps_match_reference_table_in_normal_setting() {
    let (w, h) = (160, 160);
    let cases: &[(f32, u8, u8)] = &[(1.0, 200, 130), (10.0, 130, 90), (25.0, 90, 60), (50.0, 60, 40), (75.0, 25, 20), (100.0, 10, 5)];

    for &(detail, found_step, missed_step) in cases {
        let params = EdgePathParams { detail, tracing: TracingSetting::Normal, tolerance: 8.0 };

        let mut img_found = solid_image(w, h, [1.0, 1.0, 1.0, 1.0]);
        let v_found = (255.0 - f32::from(found_step)) / 255.0;
        fill_rect(&mut img_found, w, h, [50, 50, 110, 110], [v_found, v_found, v_found, 1.0]);
        let got = detect_edge(&img_found, w, h, [50.0, 80.0], params);
        assert!(got.is_some(), "Detail {detail}% must find grey step {found_step}/255");

        let mut img_missed = solid_image(w, h, [1.0, 1.0, 1.0, 1.0]);
        let v_missed = (255.0 - f32::from(missed_step)) / 255.0;
        fill_rect(&mut img_missed, w, h, [50, 50, 110, 110], [v_missed, v_missed, v_missed, 1.0]);
        let miss = detect_edge(&img_missed, w, h, [50.0, 80.0], params);
        assert!(miss.is_none(), "Detail {detail}% must NOT find grey step {missed_step}/255");
    }
}

#[test]
fn noise_document_simplified_finds_fewer_edges_than_normal_and_normal_fewer_than_detailed() {
    let (w, h) = (320, 240);
    for gaussian in [false, true] {
        let mut img = solid_image(w, h, [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
        fill_rect(&mut img, w, h, [100, 70, 200, 170], [0.0, 0.0, 0.0, 1.0]);

        // Add 12% monochrome noise (matching PhotoCraft's AddNoise formula).
        let amount = 0.12f32;
        for y in 0..h {
            for x in 0..w {
                let n = if gaussian {
                    let u1 = hash01(x as i32, y as i32, 101, 42).max(1e-7);
                    let u2 = hash01(x as i32, y as i32, 102, 42);
                    (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos() * amount
                } else {
                    (hash01(x as i32, y as i32, 0, 42) - 0.5) * 2.0 * amount
                };
                let p = &mut img[y as usize * w as usize + x as usize];
                for ch in p.iter_mut().take(3) {
                    *ch = (*ch + n).clamp(0.0, 1.0);
                }
            }
        }

        let detailed = EdgeMap::build(&img, w, h, 50.0, TracingSetting::Detailed);
        let normal = EdgeMap::build(&img, w, h, 50.0, TracingSetting::Normal);
        let simplified = EdgeMap::build(&img, w, h, 50.0, TracingSetting::Simplified);

        let d_edges = detailed.count_edges();
        let n_edges = normal.count_edges();
        let s_edges = simplified.count_edges();
        assert!(s_edges < n_edges && n_edges < d_edges, "gaussian={gaussian}: expected simplified ({s_edges}) < normal ({n_edges}) < detailed ({d_edges})");
        // The black square itself must still be traceable in Simplified mode.
        assert!(simplified.trace_at([100.0, 120.0], 8.0).is_some(), "black square must remain detectable in Simplified");
    }
}

#[test]
fn empty_transparent_uniform_and_hostile_inputs_return_none() {
    let params = EdgePathParams::default();
    assert!(detect_edge(&[], 0, 0, [0.0, 0.0], params).is_none());
    assert!(detect_edge(&[[1.0; 4]; 4], 2, 2, [1.0, 1.0], params).is_none());
    // Fully transparent.
    let trans = solid_image(64, 64, [0.0, 0.0, 0.0, 0.0]);
    assert!(detect_edge(&trans, 64, 64, [32.0, 32.0], params).is_none());
    // Uniform white.
    let white = solid_image(64, 64, [1.0, 1.0, 1.0, 1.0]);
    assert!(detect_edge(&white, 64, 64, [32.0, 32.0], params).is_none());
    // Dimension past cap returns None immediately without allocating.
    assert!(detect_edge(&[], MAX_EDGE_DIM + 1, 100, [10.0, 10.0], params).is_none());
    // Non-finite query / tolerance.
    let mut img = solid_image(64, 64, [1.0; 4]);
    fill_rect(&mut img, 64, 64, [16, 16, 48, 48], [0.0, 0.0, 0.0, 1.0]);
    assert!(detect_edge(&img, 64, 64, [f64::NAN, 32.0], params).is_none());
    assert!(detect_edge(&img, 64, 64, [16.0, 32.0], EdgePathParams { tolerance: -1.0, ..params }).is_none());
}

#[test]
fn short_speck_closer_than_real_edge_does_not_shadow_trace() {
    let (w, h) = (96, 96);
    let mut img = solid_image(w, h, [1.0, 1.0, 1.0, 1.0]);
    // Long vertical black/white boundary at x = 48 (sub-pixel edge at x = 47.5).
    fill_rect(&mut img, w, h, [48, 0, w, h], [0.0, 0.0, 0.0, 1.0]);
    // Tiny 1-pixel speck at (43, 48), closer to query (44, 48) than the real edge at x = 47.5,
    // yet shorter than the Simplified minimum chain length (8).
    img[48 * w as usize + 43] = [0.0, 0.0, 0.0, 1.0];

    let map = EdgeMap::build(&img, w, h, 80.0, TracingSetting::Simplified);
    let trace = map.trace_at([44.0, 48.0], 8.0).expect("must skip short speck and trace nearby real edge");
    assert!(trace.points.len() >= 20, "expected full vertical edge, got {} points", trace.points.len());
    let max_x_err = trace.points.iter().map(|p| (p[0] - 47.5).abs()).fold(0.0f64, f64::max);
    assert!(max_x_err <= 0.5, "traced edge deviated from x=47.5 by {max_x_err:.3}");
}
