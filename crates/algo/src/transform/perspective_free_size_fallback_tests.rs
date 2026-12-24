//! Measured Perspective Crop free-size cases in an 800 by 500 document (#18078).

use super::quad_free_size;

const CENTER: [f64; 2] = [400.0, 250.0];

#[test]
fn measured_foreshortened_quads_recover_size_instead_of_using_longest_edges() {
    for (quad, (width, height), height_tolerance) in [
        ([[250.0, 150.0], [550.0, 165.0], [580.0, 350.0], [220.0, 335.0]], (366.0, 294.0), 294.0 * 0.05),
        ([[200.0, 60.0], [650.0, 120.0], [620.0, 440.0], [160.0, 380.0]], (466.0, 352.0), 352.0 * 0.05),
        ([[50.0, 200.0], [750.0, 220.0], [740.0, 260.0], [60.0, 250.0]], (853.0, 55.0), 1.0),
    ] {
        let (w, h) = quad_free_size(&quad, CENTER);
        let (w, h) = (w.round(), h.round());
        assert!(((w / h) / (width / height) - 1.0).abs() <= 0.01, "{quad:?}: {w} x {h}");
        assert!((w / width - 1.0).abs() <= 0.05, "{quad:?}: width {w}, want {width}");
        assert!((h - height).abs() <= height_tolerance, "{quad:?}: height {h}, want {height}");
    }
}

#[test]
fn parallel_sides_or_no_real_focal_length_keep_the_longest_edges() {
    for (quad, (width, height)) in [
        ([[100.0, 100.0], [500.0, 100.0], [600.0, 400.0], [200.0, 400.0]], (400.0, 316.0)),
        ([[300.0, 100.0], [500.0, 100.0], [700.0, 400.0], [100.0, 400.0]], (600.0, 361.0)),
        ([[100.0, 50.0], [872.0, 50.0], [872.0, 550.0], [100.0, 450.0]], (778.0, 500.0)),
        ([[150.0, 100.0], [600.0, 60.0], [700.0, 420.0], [120.0, 380.0]], (581.0, 374.0)),
        ([[50.0, 200.0], [750.0, 220.0], [740.0, 262.0], [60.0, 250.0]], (700.0, 51.0)),
    ] {
        let (w, h) = quad_free_size(&quad, CENTER);
        assert!((w - width).abs() <= 1.0 && (h - height).abs() <= 1.0, "{quad:?}: {w} x {h}, want {width} x {height}");
    }
}

#[test]
fn an_almost_rectangular_quad_with_click_error_keeps_the_longest_edges() {
    let quad = [[99.0, 49.0], [699.0, 50.0], [701.0, 449.0], [101.0, 450.5]];
    let (w, h) = quad_free_size(&quad, CENTER);
    assert_eq!((w.round(), h.round()), (600.0, 402.0), "{w} x {h}");
}
