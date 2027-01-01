use super::*;

#[test]
fn panel_uses_the_measured_cache_levels_and_pixel_counts() {
    for (width, height, level, count) in [
        (4000, 10, 1, 40_000),
        (10, 4000, 1, 40_000),
        (400, 400, 1, 160_000),
        (600, 600, 1, 360_000),
        (800, 800, 2, 160_000),
        (1000, 1000, 2, 250_000),
        (1200, 1200, 2, 360_000),
        (1600, 1600, 3, 160_000),
        (2000, 2000, 3, 250_000),
        (2400, 2400, 3, 360_000),
        (4000, 3000, 4, 187_500),
    ] {
        let app = app_with(json!({"width": width, "height": height}));
        let doc = &app.session.active().unwrap().doc;
        let h = tone::compute_histograms_at(doc, tone::IMAGE, ToneSpace::Rgb, HistScope::Selection, tone::MAX_CACHE_LEVEL);
        assert_eq!((h.level, h.pixel_count), (level, count), "{width} x {height}");
    }
}

/// #6538 on the panel's own sampling: a black and white split image counted through
/// `compute_histograms_at` at the new power-of-two levels holds only black and white, with no
/// grey invented where the proxy's cells straddle the edge.
#[test]
fn panel_proxy_of_a_split_image_counts_only_black_and_white() {
    for (width, height, split, level) in [(1000u32, 1000u32, 333u32, 2u32), (2000, 1000, 777, 3), (1001, 1001, 501, 2)] {
        let mut app = app_with(json!({"width": width, "height": height}));
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": split, "height": height})).unwrap();
        app.run("edit.fill", json!({"color": "#000000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        let doc = &app.session.active().unwrap().doc;
        let h = tone::compute_histograms_at(doc, tone::IMAGE, ToneSpace::Rgb, HistScope::Selection, tone::MAX_CACHE_LEVEL);
        assert_eq!(h.level, level, "{width} x {height}: the panel counts a proxy");
        assert!(h.pixel_count < u64::from(width) * u64::from(height), "{width} x {height}: not every pixel is counted");
        for c in 0..4 {
            let total: u64 = h[c].iter().map(|v| u64::from(*v)).sum();
            assert_eq!(total, h.pixel_count, "{width} x {height} channel {c}: every counted pixel is binned");
            let stray: Vec<(usize, u32)> = h[c].iter().copied().enumerate().filter(|&(i, v)| v > 0 && i != 0 && i != 255).collect();
            assert!(stray.is_empty(), "{width} x {height} channel {c}: invented values {stray:?}");
            let black = f64::from(h[c][0]) / total as f64;
            assert!((black - f64::from(split) / f64::from(width)).abs() < 0.01, "{width} x {height} channel {c}: black share {black}");
        }
    }
}
