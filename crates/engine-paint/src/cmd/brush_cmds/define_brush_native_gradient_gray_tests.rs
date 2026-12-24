//! #19069: prepared native gradients agree with Mode, including complete cache identity.

use super::define_brush_native_gray_tests::{capture, source};
use super::*;
use photocraft_color::{Color, ColorMode};
use photocraft_doc::{Fill, FillCache, GradientStyle, Layer, LayerContent, effects::GradientInterpolation};

fn add_gradient(s: &mut Session, native: bool) {
    s.edit("Gradient source", |doc, _| {
        let color = |r, g, b| {
            let color = Color::rgb(r, g, b);
            if native { color.in_mode(doc.mode) } else { color }
        };
        let source = GradientInterpolation::new("perceptual", 40.0, vec![(0.0, color(0.1, 0.2, 0.3)), (1.0, color(0.8, 0.7, 0.6))]);
        // Native plain stops force invalidation; unchanged foreign retained metadata permits reuse.
        let stops = if native { source.stops.clone() } else { photocraft_io::gradient_bake::bake_interpolation(&source) };
        let mut fill = Fill::gradient(stops, 0.0, 100.0, GradientStyle::Linear, false);
        if !native && let Fill::Gradient { interpolation, .. } = &mut fill {
            *interpolation = Some(Box::new(source));
        }
        let mut cached = Surface::new(doc.pixel_format());
        let pixels = if doc.mode == ColorMode::Cmyk { vec![0.1, 0.1, 0.1, 0.7, 1.0] } else { vec![0.3, 0.5, 0.5, 1.0] };
        cached.fill_rect(doc.bounds(), &pixels);
        let mut layer = Layer::new("Deliberately different cache", LayerContent::Fill(fill.clone()));
        layer.fill_cache = Some(FillCache { fill, surface: cached });
        doc.layers.push(layer);
        Ok(())
    })
    .unwrap();
}

#[test]
fn gradient_capture_matches_mode_and_preserves_only_the_complete_matching_cache() {
    for command in ["brush.defineFromSelection", "edit.defineBrushPreset"] {
        for mode in ["cmyk", "lab"] {
            for depth in [8, 16, 32] {
                for native in [false, true] {
                    let mut s = source(mode, depth, None);
                    add_gradient(&mut s, native);
                    let prepared = native_gradient_projection::prepare(&s, 8 * 1024 * 1024).unwrap().unwrap();
                    assert_eq!(prepared.gradients.len(), 1);
                    let actual = capture(&mut s, command);
                    s.execute("image.mode.grayscale", json!({})).unwrap();
                    let expected = capture(&mut s, command);
                    assert_eq!(actual.len(), expected.len());
                    assert!(actual.iter().zip(&expected).all(|(a, e)| (a - e).abs() <= 1.0 / 255.0), "{command}, {mode}, {depth}, native={native}");
                    let varying = actual.windows(2).any(|pair| (pair[0] - pair[1]).abs() > 1.0 / 255.0);
                    // Mode separates a CMYK document's RGB stops with its profile, so that Fill changes too (#28530).
                    let changed = native || mode == "cmyk";
                    assert_eq!(varying, changed, "a converted Fill invalidates the flat cache; an unchanged foreign Fill retains it");
                }
            }
        }
    }
}

#[test]
fn gradient_capture_is_selection_bounded_and_preparation_refusals_do_not_mutate_the_document() {
    for mode in ["cmyk", "lab"] {
        let mut s = source(mode, 16, None);
        add_gradient(&mut s, true);
        let original = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        assert!(native_gradient_projection::prepare(&s, 0).is_err());
        crate::allocation::fail_next_for_test();
        assert!(native_gradient_projection::prepare(&s, 8 * 1024 * 1024).is_err());
        assert!(std::sync::Arc::ptr_eq(&original, &s.active().unwrap().doc));
        assert_eq!(history, s.active().unwrap().history.past_len());
        s.edit("Large sparse canvas", |doc, _| {
            doc.size = photocraft_doc::Size::new(100_000, 100_000);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x":2,"y":2,"width":2,"height":2})).unwrap();
        let actual = capture(&mut s, "brush.defineFromSelection");
        assert_eq!(actual.len(), 4);
        s.execute("image.mode.grayscale", json!({})).unwrap();
        let expected = capture(&mut s, "brush.defineFromSelection");
        assert_eq!(actual.len(), expected.len());
        assert!(actual.iter().zip(expected).all(|(a, e)| (a - e).abs() <= 1.0 / 255.0));
    }
}

#[test]
fn gradient_preparation_charges_the_aggregate_and_handles_all_native_source_kinds() {
    let mut s = source("cmyk", 16, None);
    add_gradient(&mut s, true);
    let one = native_gradient_projection::prepare(&s, 8 * 1024 * 1024).unwrap().unwrap().preparation_bytes;
    add_gradient(&mut s, true);
    assert!(native_gradient_projection::prepare(&s, one).is_err(), "the second gradient cannot reuse the first one's budget");
    for kind in ["pattern", "effect", "shape-stroked", "frame-stroked", "group-frame", "mixed-cache", "foreign-solid", "foreign-solid-cache", "custom-artboard"]
    {
        let mut s = source("cmyk", 16, None);
        add_gradient(&mut s, true);
        super::define_brush_native_gray_fallback_tests::add_remaining_source(&mut s, kind);
        assert!(native_gradient_projection::prepare(&s, 0).is_err(), "{kind} enters native preparation and respects the working budget");
        assert!(native_gradient_projection::prepare(&s, 8 * 1024 * 1024).unwrap().is_some(), "{kind} prepares natively");
    }
    let mut rgb = crate::session();
    rgb.execute("file.new", json!({"width": 8, "height": 8, "mode": "rgb"})).unwrap();
    assert!(native_gradient_projection::prepare(&rgb, 0).unwrap().is_none(), "non-CMYK/Lab documents keep their own path");
}

#[test]
fn kept_gradient_with_native_render_stops_matches_the_real_mode_command() {
    for command in ["brush.defineFromSelection", "edit.defineBrushPreset"] {
        for mode in ["cmyk", "lab"] {
            for depth in [8, 16, 32] {
                let mut s = source(mode, depth, None);
                s.edit("Kept gradient with native rendered stops", |doc, _| {
                    let retained = GradientInterpolation::new("perceptual", 40.0, vec![(0.0, Color::rgb(0.01, 0.5, 0.9)), (1.0, Color::rgb(0.8, 0.1, 0.05))]);
                    let stops =
                        photocraft_io::gradient_bake::bake_interpolation(&retained).into_iter().map(|(t, color)| (t, color.in_mode(doc.mode))).collect();
                    let mut fill = Fill::gradient(stops, 0.0, 100.0, GradientStyle::Linear, false);
                    if let Fill::Gradient { interpolation, .. } = &mut fill {
                        *interpolation = Some(Box::new(retained));
                    }
                    doc.layers.push(Layer::new("Kept native gradient", LayerContent::Fill(fill)));
                    Ok(())
                })
                .unwrap();
                let actual = capture(&mut s, command);
                s.execute("image.mode.grayscale", json!({})).unwrap();
                let expected = capture(&mut s, command);
                assert_eq!(actual.len(), expected.len());
                assert!(actual.iter().zip(&expected).all(|(a, e)| (a - e).abs() <= 1.0 / 255.0), "{command}, {mode}, {depth}");
            }
        }
    }
}
