use super::*;
use craft_cms::{Builtin, Intent};
use photocraft_color::{Color, SampleType, blend::BlendMode};
use photocraft_doc::{Fill, GradientStyle};
use photocraft_geom::Size;

#[test]
fn projected_pixel_layers_keep_the_mode_grayscale_composite() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        let profile = if mode == ColorMode::Cmyk { Builtin::CoatedFogra39 } else { Builtin::LabD50 };
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for gray in [Builtin::DotGain20Compat, Builtin::GrayGamma22] {
                for layers in [1, 2] {
                    let transform = Transform::new(profile.profile(), gray.profile(), Intent::RelativeColorimetric, true).unwrap();
                    let mut native = Document::new("Native", Size::new(8, 8), mode, depth);
                    let mut expected = Document::new("Gray", native.size, ColorMode::Grayscale, depth);
                    for index in 0..layers {
                        let mut n = Layer::raster("Source", native.pixel_format());
                        let mut g = Layer::raster("Converted", expected.pixel_format());
                        let pixel = if mode == ColorMode::Cmyk { vec![0.7, 0.2, 0.1, 0.15, 0.65] } else { vec![0.55, 0.9, 0.15, 0.65] };
                        n.surface_mut().unwrap().fill_rect(native.bounds(), &pixel);
                        let stored = n.surface().unwrap().pixel(0, 0);
                        let mut converted = [0.0; 2];
                        transform.convert_f32(&stored, pixel.len(), &mut converted, 2, true).unwrap();
                        g.surface_mut().unwrap().fill_rect(expected.bounds(), &converted);
                        if index > 0 {
                            let blend = if mode == ColorMode::Cmyk { BlendMode::Color } else { BlendMode::Multiply };
                            n.blend = blend;
                            g.blend = blend;
                            n.opacity = 0.6;
                            g.opacity = 0.6;
                        }
                        native.layers.push(n);
                        expected.layers.push(g);
                    }
                    let mut actual = Vec::new();
                    render(&native, native.bounds(), 0, &transform, |b| {
                        actual.extend_from_slice(&b.px);
                        Ok::<_, ()>(())
                    })
                    .unwrap();
                    let mut oracle = Vec::new();
                    crate::try_render_bands(&expected, expected.bounds(), 0, |b| {
                        oracle.extend_from_slice(&b.px);
                        Ok::<_, ()>(())
                    })
                    .unwrap();
                    assert_eq!(actual.len(), oracle.len());
                    for (a, e) in actual.iter().zip(oracle) {
                        assert!(a.iter().zip(e).all(|(a, e)| (a - e).abs() <= 1.0 / 255.0), "{mode:?}, {depth:?}, {gray:?}, {layers} layers: {a:?} vs {e:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn native_gray_render_preserves_sink_failure() {
    let mut doc = Document::new("Native", Size::new(8, 8), ColorMode::Cmyk, SampleType::U16);
    let mut layer = Layer::raster("Inks", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(doc.bounds(), &[0.7, 0.2, 0.1, 0.15, 1.0]);
    doc.layers.push(layer);
    let transform = Transform::new(Builtin::CoatedCmyk.profile(), Builtin::DotGain20Compat.profile(), Intent::RelativeColorimetric, true).unwrap();
    assert!(matches!(render(&doc, doc.bounds(), 0, &transform, |_| Err("sink stopped")), Err(Error::Sink("sink stopped"))));
}

#[test]
fn unsupported_style_sources_refuse_before_delivering_a_wrong_gray_band() {
    let mut doc = Document::new("Native fill", Size::new(8, 8), ColorMode::Cmyk, SampleType::U8);
    doc.layers.push(Layer::new(
        "Fill",
        LayerContent::Fill(Fill::gradient(vec![(0.0, Color::rgb(0.2, 0.3, 0.4)), (1.0, Color::rgb(0.5, 0.6, 0.7))], 0.0, 100.0, GradientStyle::Linear, false)),
    ));
    let transform = Transform::new(Builtin::CoatedCmyk.profile(), Builtin::DotGain20Compat.profile(), Intent::RelativeColorimetric, true).unwrap();
    let mut bands = 0;
    let result = render(&doc, doc.bounds(), 0, &transform, |_| {
        bands += 1;
        Ok::<_, ()>(())
    });
    assert!(matches!(result, Err(Error::Source(_))));
    assert_eq!(bands, 0);
}
