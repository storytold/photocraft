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
        let stats = statistics_json(&wide_bins(&h, doc.mode, channel), Some([56, 56]), h.pixel_count).unwrap();
        assert_eq!(stats["pixels"], 20000);
        assert_eq!(stats["median"], 63);
        for (key, measured) in [("mean", 124.38), ("stdDev", 74.93), ("percentile", 4.17)] {
            assert!((stats[key].as_f64().unwrap() - measured).abs() < 0.01, "{key}: {stats}");
        }
        let whites = statistics_json(&wide_bins(&h, doc.mode, channel), Some([255, 255]), h.pixel_count).unwrap();
        assert_eq!(whites["count"], 5000);
    }
    assert_eq!(h[0][170], 2500, "the tone editors still see cyan at its average");
    assert_eq!(bins(&h, doc.mode, HistChannel::Red)[0], 2500);
    assert_eq!(bins(&h, doc.mode, HistChannel::Green)[255], 2500);
    assert_eq!(bins(&h, doc.mode, HistChannel::Blue)[255], 2500);
}

/// One cyan pixel of `pixels` in the red, green and blue counts: the red is level 0, the green and blue level 255.
fn cyan_counts(pixels: u32) -> Histograms {
    let at = |level: usize| {
        let mut ch = [0u32; 256];
        ch[level] = pixels;
        ch
    };
    let mut h = Histograms::default();
    h.ch = vec![at(170), at(0), at(255), at(255)];
    h.pixel_count = u64::from(pixels);
    h
}

#[test]
fn every_rgb_channel_the_panel_offers_pools_its_samples() {
    // Indexed and Multichannel documents show RGB and Colors exactly as an RGB one does.
    let h = cyan_counts(10);
    for mode in [ColorMode::Rgb, ColorMode::Indexed, ColorMode::Multichannel] {
        for channel in [HistChannel::Composite, HistChannel::Colors] {
            let levels = bins(&h, mode, channel);
            assert_eq!((levels[0], levels[170], levels[255]), (10, 0, 20), "{mode:?} {channel:?}");
            let stats = statistics_json(&wide_bins(&h, mode, channel), Some([255, 255]), h.pixel_count).unwrap();
            assert_eq!(stats["count"], 20, "{mode:?} {channel:?}");
        }
    }
    for mode in [ColorMode::Grayscale, ColorMode::Bitmap, ColorMode::Duotone, ColorMode::Cmyk, ColorMode::Lab] {
        assert_eq!(bins(&h, mode, HistChannel::Composite)[170], 10, "{mode:?} keeps its own composite");
    }
}

#[test]
fn an_exact_palette_indexed_cyan_document_counts_three_samples_per_pixel() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 20, "height": 10, "background": "#00ffff"})).unwrap();
    session.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    let doc = &session.active().unwrap().doc;
    assert_eq!(doc.mode, ColorMode::Indexed);
    let h = tone::compute_histograms(doc, tone::IMAGE, ToneSpace::Rgb, HistScope::Selection);
    for channel in [HistChannel::Composite, HistChannel::Colors] {
        let levels = bins(&h, doc.mode, channel);
        assert_eq!((levels[0], levels[170], levels[255]), (200, 0, 400), "{channel:?}");
        let stats = statistics_json(&wide_bins(&h, doc.mode, channel), Some([255, 255]), h.pixel_count).unwrap();
        assert_eq!((&stats["count"], &stats["pixels"]), (&400.into(), &200.into()), "{channel:?}");
    }
}

#[test]
fn pooled_counts_above_u32_keep_their_statistics_and_plot_shape() {
    // A solid cyan 49,152 × 49,152 document: each channel holds 2,415,919,104 samples, the pooled white 4,831,838,208.
    let pixels = 49_152u32 * 49_152;
    let h = cyan_counts(pixels);
    let exact = wide_bins(&h, ColorMode::Rgb, HistChannel::Composite);
    assert_eq!((exact[0], exact[255]), (u64::from(pixels), 2 * u64::from(pixels)));
    let stats = statistics_json(&exact, Some([255, 255]), h.pixel_count).unwrap();
    assert!((stats["mean"].as_f64().unwrap() - 170.0).abs() < 1e-9, "{stats}");
    assert_eq!(stats["count"], 2 * u64::from(pixels));
    assert!((stats["percentile"].as_f64().unwrap() - 100.0).abs() < 1e-9, "{stats}");
    // The plot keeps the white bin twice as tall as the black one.
    let plot = bins(&h, ColorMode::Rgb, HistChannel::Composite);
    assert!(plot[255] > plot[0] && plot[0] > 0 && plot[170] == 0);
    assert!((f64::from(plot[255]) / f64::from(plot[0]) - 2.0).abs() < 1e-3);
}

#[test]
fn wide_statistics_agree_with_the_shared_ones_where_both_apply() {
    let bins32: Vec<u32> = (0..256u32).map(|i| (i * 37) % 101).collect();
    let bins64: Vec<u64> = bins32.iter().map(|&n| u64::from(n)).collect();
    for levels in [None, Some([10, 10]), Some([200, 40])] {
        assert_eq!(wide_statistics(&bins64, levels), craft::imaging::scopes::histogram_statistics(&bins32, levels));
    }
    assert_eq!(wide_statistics(&[0; 256], None), None);
}
