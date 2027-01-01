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
