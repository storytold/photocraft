//! #30357: the panel pools channel levels while tone editors keep the mean of each pixel.

use super::*;

#[test]
fn cyan_contributes_black_and_two_whites_to_rgb_and_colors() {
    // The visible areas from #30357: half dark grey, three eighths light grey and one eighth cyan.
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 200, "height": 100, "background": "#3f3f3f"})).unwrap();
    for (size, color) in [(100, "#bfbfbf"), (50, "#00ffff")] {
        session.execute("select.rect", json!({"x": 0, "y": 0, "width": size, "height": size})).unwrap();
        session.execute("edit.fill", json!({"color": color})).unwrap();
    }
    session.execute("select.deselect", json!({})).unwrap();
    let doc = &session.active().unwrap().doc;
    let h = tone::compute_histograms(doc, tone::IMAGE, ToneSpace::Rgb, HistScope::Selection);
    for channel in [HistChannel::Composite, HistChannel::Colors] {
        let levels = bins(&h, doc.mode, channel);
        assert_eq!((levels[0], levels[63], levels[191], levels[255]), (2500, 30000, 22500, 5000));
        assert_eq!(levels[170], 0);
        let stats = statistics_json(levels, Some([56, 56]), h.pixel_count).unwrap();
        assert_eq!(stats["pixels"], 20000);
        assert_eq!(stats["median"], 63);
        for (key, measured) in [("mean", 124.38), ("stdDev", 74.93), ("percentile", 4.17)] {
            assert!((stats[key].as_f64().unwrap() - measured).abs() < 0.01, "{key}: {stats}");
        }
        let whites = statistics_json(levels, Some([255, 255]), h.pixel_count).unwrap();
        assert_eq!(whites["count"], 5000);
    }
    assert_eq!(h[0][170], 2500, "the tone editors still see cyan at its average");
    assert_eq!(bins(&h, doc.mode, HistChannel::Red)[0], 2500);
    assert_eq!(bins(&h, doc.mode, HistChannel::Green)[255], 2500);
    assert_eq!(bins(&h, doc.mode, HistChannel::Blue)[255], 2500);
}
