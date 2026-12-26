use super::*;
use craft_cms::{Builtin, Intent};
use photocraft_doc::GradientStyle;

fn gradient(from: ColorMode, native: bool, retained: bool) -> Fill {
    let color = |r, g, b| {
        let color = Color::rgba(r, g, b, 0.8);
        if native { color.in_mode(from) } else { color }
    };
    let mut source = GradientInterpolation::new("classic", 65.0, vec![(0.0, color(0.1, 0.4, 0.7)), (1.0, color(0.8, 0.2, 0.1))]);
    source.midpoints = vec![0.3];
    source.opacity_stops = vec![(0.0, 0.2), (1.0, 0.9)];
    let stops = if retained { photocraft_io::gradient_bake::bake_interpolation(&source) } else { source.stops.clone() };
    let mut fill = Fill::gradient(stops, 30.0, 85.0, GradientStyle::Linear, true);
    if let Fill::Gradient { interpolation, opacity_stops, offset, dither, align, .. } = &mut fill {
        *offset = (0.1, -0.2);
        *dither = true;
        *align = false;
        if retained {
            *opacity_stops = photocraft_io::gradient_bake::bake_interpolation_opacity(&source).unwrap();
            *interpolation = Some(Box::new(source));
        }
    }
    fill
}

fn transform(from: ColorMode) -> Transform {
    let source = if from == ColorMode::Cmyk { Builtin::CoatedFogra39 } else { Builtin::LabD50 };
    Transform::new(source.profile(), Builtin::GrayGamma22.profile(), Intent::RelativeColorimetric, true).unwrap()
}

/// To Grayscale, out of a document without a profile of its own.
fn conversion(from: ColorMode, transform: &Transform) -> Conversion<'_> {
    Conversion { from, to: ColorMode::Grayscale, transform, separation: (from == ColorMode::Cmyk).then_some(Separation(None)) }
}

#[test]
fn bounded_projection_preserves_modes_conversion_order_and_complete_cache_equality() {
    for from in [ColorMode::Cmyk, ColorMode::Lab] {
        for native in [false, true] {
            for retained in [false, true] {
                for edited in [false, true] {
                    let mut fill = gradient(from, native, retained);
                    if edited && let Fill::Gradient { stops, .. } = &mut fill {
                        stops[0].1 = Color::rgb(0.3, 0.5, 0.7).in_mode(from);
                    }
                    let original = fill.clone();
                    let transform = transform(from);
                    let mut mode = fill.clone();
                    let conversion = conversion(from, &transform);
                    super::super::convert_fill(&mut mode, from, conversion.separation.as_ref(), &mut |color| {
                        convert_color(color, from, ColorMode::Grayscale, &transform)
                    });
                    let projected = try_project(&fill, Some(&fill), &conversion, 8 * 1024 * 1024).unwrap().unwrap();
                    let metadata = match &mode {
                        Fill::Gradient { interpolation, .. } => interpolation.as_deref(),
                        _ => None,
                    };
                    assert!(same_complete_fill(&projected.fill, metadata, Some(&mode)), "native={native}, retained={retained}, edited={edited}");
                    assert_eq!(projected.cache_matches, mode == fill);
                    assert_eq!(fill, original, "projection never mutates the source Fill");
                }
            }
        }
    }
}

#[test]
fn metadata_presence_and_nan_keep_ordinary_partial_equality_for_cache_reuse() {
    let mut cached = gradient(ColorMode::Cmyk, false, true);
    let Fill::Gradient { interpolation, .. } = &cached else { panic!("gradient") };
    let retained = interpolation.as_deref().unwrap().clone();
    assert!(same_complete_fill(&cached, Some(&retained), Some(&cached)));
    assert!(!same_complete_fill(&cached, None, Some(&cached)));
    if let Fill::Gradient { interpolation: Some(source), .. } = &mut cached {
        source.smoothness = f32::NAN;
    }
    let Fill::Gradient { interpolation, .. } = &cached else { panic!("gradient") };
    assert!(!same_complete_fill(&cached, interpolation.as_deref(), Some(&cached)), "NaN metadata is unequal even to itself");
}

#[test]
fn a_budget_or_allocation_refusal_leaves_the_source_gradient_unchanged() {
    let from = ColorMode::Lab;
    let source = gradient(from, true, true);
    let original = source.clone();
    assert!(try_project(&source, None, &conversion(from, &transform(from)), 0).is_err());
    crate::allocation::fail_next_for_test();
    assert!(try_project(&source, None, &conversion(from, &transform(from)), usize::MAX).is_err());
    assert_eq!(source, original);
}
