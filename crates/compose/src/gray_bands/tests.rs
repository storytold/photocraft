use super::*;
use craft_cms::{Builtin, Intent};
use photocraft_color::{PixelFormat, SampleType};

#[test]
fn native_source_reads_match_mode_surface_conversion_at_every_depth() {
    let rect = Rect::new(2, 2, 6, 6);
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        let profile = if mode == ColorMode::Cmyk { Builtin::CoatedFogra39 } else { Builtin::LabD50 };
        for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let mut source = Surface::new(PixelFormat::new(mode, sample, true));
            let pixel = if mode == ColorMode::Cmyk { vec![0.7, 0.2, 0.1, 0.15, 0.65] } else { vec![0.55, 0.9, 0.15, 0.65] };
            source.fill_rect(rect, &pixel);
            for gray in [Builtin::DotGain20Compat, Builtin::GrayGamma22] {
                for (intent, bpc) in [(Intent::RelativeColorimetric, true), (Intent::AbsoluteColorimetric, false)] {
                    let transform = Transform::new(profile.profile(), gray.profile(), intent, bpc).unwrap();
                    let styles = PreparedStyles::default();
                    let alloc = GrayAlloc {
                        transform: &transform,
                        mode,
                        doc_depth: sample,
                        cmyk: None,
                        selection: None,
                        styles: &styles,
                        pattern_failed: &AtomicBool::new(false),
                        effect_bytes: AtomicU64::new(0),
                    };
                    let buffer = alloc.surface(&source, rect).unwrap().unwrap();
                    // The same per-pixel transform and source-depth write as Mode > Grayscale.
                    let native = source.pixel(2, 2);
                    let mut converted = [0.0; 2];
                    transform.convert_f32(&native, pixel.len(), &mut converted, 2, true).unwrap();
                    let mut expected = Surface::new(PixelFormat::new(ColorMode::Grayscale, sample, true));
                    expected.write_pixel(2, 2, &converted);
                    let expected = expected.rgba(2, 2);
                    for actual in &buffer.px {
                        for (a, e) in actual.iter().zip(expected) {
                            assert!((a - e).abs() <= 1.0 / 255.0, "{mode:?}, {sample:?}, {gray:?}, {intent:?}, BPC {bpc}: {actual:?} vs {expected:?}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn only_contributing_native_channels_must_be_finite() {
    let rect = Rect::new(0, 0, 1, 1);
    let mut source = Surface::new(PixelFormat::new(ColorMode::Cmyk, SampleType::F32, true));
    let transform = Transform::new(Builtin::CoatedCmyk.profile(), Builtin::DotGain20Compat.profile(), Intent::RelativeColorimetric, true).unwrap();
    let mut selection = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    selection.fill_rect(rect, &[0.0]);
    source.fill_rect(rect, &[f32::NAN, 0.0, 0.0, 0.0, 1.0]);
    let styles = PreparedStyles::default();
    assert!(
        GrayAlloc {
            transform: &transform,
            mode: ColorMode::Cmyk,
            doc_depth: SampleType::F32,
            cmyk: None,
            selection: Some(&selection),
            styles: &styles,
            pattern_failed: &AtomicBool::new(false),
            effect_bytes: AtomicU64::new(0),
        }
        .surface(&source, rect)
        .is_ok()
    );
    assert!(matches!(
        GrayAlloc {
            transform: &transform,
            mode: ColorMode::Cmyk,
            doc_depth: SampleType::F32,
            cmyk: None,
            selection: None,
            styles: &styles,
            pattern_failed: &AtomicBool::new(false),
            effect_bytes: AtomicU64::new(0),
        }
        .surface(&source, rect),
        Err(AllocError::Source(_))
    ));
    source.fill_rect(rect, &[f32::INFINITY, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(
        GrayAlloc {
            transform: &transform,
            mode: ColorMode::Cmyk,
            doc_depth: SampleType::F32,
            cmyk: None,
            selection: None,
            styles: &styles,
            pattern_failed: &AtomicBool::new(false),
            effect_bytes: AtomicU64::new(0),
        }
        .surface(&source, rect)
        .unwrap()
        .unwrap()
        .px,
        [[0.0; 4]]
    );
}

#[test]
fn source_buffer_size_overflow_is_a_fallible_error() {
    let transform = Transform::new(Builtin::CoatedCmyk.profile(), Builtin::DotGain20Compat.profile(), Intent::RelativeColorimetric, true).unwrap();
    let source = Surface::new(PixelFormat::new(ColorMode::Cmyk, SampleType::F32, true));
    let styles = PreparedStyles::default();
    let result = GrayAlloc {
        transform: &transform,
        mode: ColorMode::Cmyk,
        doc_depth: SampleType::F32,
        cmyk: None,
        selection: None,
        styles: &styles,
        pattern_failed: &AtomicBool::new(false),
        effect_bytes: AtomicU64::new(0),
    }
    .surface(&source, Rect::new(0, 0, i32::MAX, i32::MAX));
    assert!(matches!(result, Err(AllocError::Allocation(AllocationError::SizeOverflow))));
}

#[test]
fn source_reads_skip_only_exactly_zero_combined_layer_coverage() {
    let rect = Rect::new(0, 0, 2, 1);
    let mut source = Surface::new(PixelFormat::new(ColorMode::Lab, SampleType::F32, true));
    source.fill_rect(rect, &[0.6, 0.5, 0.5, 1.0]);
    source.write_pixel(0, 0, &[f32::NAN, 0.5, 0.5, 1.0]);
    let transform = Transform::new(Builtin::LabD50.profile(), Builtin::GrayGamma22.profile(), Intent::RelativeColorimetric, true).unwrap();
    let styles = PreparedStyles::default();
    let alloc = GrayAlloc {
        transform: &transform,
        mode: ColorMode::Lab,
        doc_depth: SampleType::F32,
        cmyk: None,
        selection: None,
        styles: &styles,
        pattern_failed: &AtomicBool::new(false),
        effect_bytes: AtomicU64::new(0),
    };
    let output = alloc.surface_with_coverage(&source, rect, Some(&[0.0, 1.0])).unwrap().unwrap();
    assert_eq!(output.px[0], [0.0; 4]);
    assert!(output.px[1].iter().all(|value| value.is_finite()));
    assert!(matches!(alloc.surface_with_coverage(&source, rect, Some(&[0.25, 1.0])), Err(AllocError::Source(_))));
    assert!(matches!(alloc.surface(&source, rect), Err(AllocError::Source(_))));
}
