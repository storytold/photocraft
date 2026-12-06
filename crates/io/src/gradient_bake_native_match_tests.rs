//! Retained RGB records may have render stops converted into the document model.
use super::*;
use photocraft_doc::effects::GradientInterpolation;

#[test]
fn prepared_matching_uses_the_render_stops_own_mode_like_mode_conversion() {
    let source = GradientInterpolation::new("perceptual", 40.0, vec![(0.0, Color::rgb(0.1, 0.2, 0.3)), (1.0, Color::rgb(0.8, 0.7, 0.6))]);
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        let rendered: Vec<_> = bake_interpolation(&source).into_iter().map(|(t, color)| (t, color.in_mode(mode))).collect();
        assert!(interpolation_matches(&source, &rendered, &[]), "Mode recognizes the retained record in {mode:?}");
        let prepared = try_prepare_interpolation(&source, &rendered, &[], usize::MAX).unwrap();
        assert!(prepared.matches(), "native preparation must use the same mode-aware comparison for {mode:?}");
        let mut changed = rendered;
        changed[0].1.c[0] += 0.01;
        assert!(!interpolation_matches(&source, &changed, &[]));
        assert!(!try_prepare_interpolation(&source, &changed, &[], usize::MAX).unwrap().matches());
    }
}
