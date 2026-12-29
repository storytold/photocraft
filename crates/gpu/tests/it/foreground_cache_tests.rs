//! The foreground cache switch leaves the lower-stack cache and rendered pixels intact (#25963).

use super::*;

pub(super) fn foreground_cache_can_be_disabled_and_rebuilt_without_disabling_the_prefix() {
    let Some(mut g) = gpu() else { return };
    let mut doc = affine_stack(SampleType::U8, 12);
    let mid = 4;
    check(&mut g, &doc, "initial render");
    for opacity in [0.5, 0.8] {
        doc.layers[mid].opacity = opacity;
        check(&mut g, &doc, "warm both caches");
    }
    doc.layers[mid].opacity = 0.3;
    let cached = check_full(&mut g, &doc, "foreground cache hit");
    for s in [&cached.whole_stats, &cached.paged_stats] {
        assert!(s.suffix_hits > 0 && s.prefix_hits > 0, "{s:?}");
    }

    let held = g.comp.composite_cache_bytes();
    g.comp.set_foreground_composite_caching(false);
    g.paged.set_foreground_composite_caching(false);
    let remaining = g.comp.composite_cache_bytes();
    assert!(remaining > 0 && remaining < held, "foreground entries released, lower stack retained: {held} -> {remaining}");
    let uncached = check_full(&mut g, &doc, "same document with foreground cache disabled");
    assert!(worst_diff(&cached.whole, &uncached.whole).0 <= TOL, "switching the cache preserves the displayed pixels");

    for opacity in [0.4, 0.9, 0.2] {
        doc.layers[mid].opacity = opacity;
        let pass = check_full(&mut g, &doc, "repeated edit while disabled");
        for s in [&pass.whole_stats, &pass.paged_stats] {
            assert_eq!((s.suffix_builds, s.suffix_hits), (0, 0), "{s:?}");
            assert!(s.prefix_hits > 0, "lower-stack caching still works: {s:?}");
        }
    }

    g.comp.set_foreground_composite_caching(true);
    g.paged.set_foreground_composite_caching(true);
    let mut built = false;
    for opacity in [0.6, 0.7, 0.5, 0.8] {
        doc.layers[mid].opacity = opacity;
        let pass = check_full(&mut g, &doc, "repeated edit after re-enabling");
        built |= pass.whole_stats.suffix_builds > 0;
        if built {
            assert!(pass.whole_stats.suffix_hits > 0, "{:?}", pass.whole_stats);
        }
    }
    assert!(built, "the foreground cache is built again after re-enabling");
}
