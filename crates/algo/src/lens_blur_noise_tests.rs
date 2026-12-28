use super::*;

fn flat_gray(radius: f32, noise: f32, distribution: Distribution, monochromatic: bool) -> Vec<f32> {
    let area = Rect::new(0, 0, 200, 200);
    let mut source = Surface::new(photocraft_color::PixelFormat::RGBA8);
    let gray = 128.0 / 255.0;
    source.fill_rect(area, &[gray, gray, gray, 1.0]);
    let params = FilterParams::LensBlur {
        radius,
        blades: 6,
        curvature: 0.0,
        rotation: 0.0,
        depth: DepthSource::None,
        focal_distance: 0.0,
        invert_depth: false,
        brightness: 0.0,
        threshold: 255.0,
        noise,
        distribution,
        monochromatic,
        seed: 27,
        depth_map: None,
    };
    apply_in(&source, &params, area, area, None, area).read_region(area)
}

#[test]
fn lens_blur_noise_matches_the_measured_spread_after_clipping() {
    for (distribution, amount, expected) in [
        (Distribution::Uniform, 10.0, 14.4),
        (Distribution::Uniform, 50.0, 72.0),
        (Distribution::Uniform, 100.0, 103.0),
        (Distribution::Gaussian, 50.0, 91.0),
        (Distribution::Gaussian, 100.0, 110.0),
    ] {
        let pixels = flat_gray(0.0, amount, distribution, false);
        for channel in 0..3 {
            let samples = pixels.as_chunks::<4>().0.iter().map(|p| f64::from(p[channel]) * 255.0);
            let count = samples.len() as f64;
            let mean = samples.clone().sum::<f64>() / count;
            let spread = (samples.map(|v| (v - mean).powi(2)).sum::<f64>() / count).sqrt();
            assert!((spread - expected).abs() <= expected * 0.05, "{distribution:?} {amount} channel {channel}: {spread}");
        }
        assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[0] != p[1]));
    }
}

#[test]
fn lens_blur_adds_seeded_monochromatic_noise_after_the_blur() {
    let draw = |radius| flat_gray(radius, 50.0, Distribution::Uniform, true);
    let pixels = draw(0.0);
    assert_eq!(pixels, draw(0.0));
    assert_eq!(pixels, draw(15.0));
    assert!(pixels.as_chunks::<4>().0.iter().all(|p| p[0] == p[1] && p[1] == p[2] && p[3] == 1.0));
    let gray = 128.0 / 255.0;
    assert!(flat_gray(0.0, 0.0, Distribution::Gaussian, false).as_chunks::<4>().0.iter().all(|p| *p == [gray, gray, gray, 1.0]));
}

fn flat_spread(format: photocraft_color::PixelFormat, distribution: Distribution) -> f64 {
    let area = Rect::new(0, 0, 100, 100);
    let mut source = Surface::new(format);
    let gray = 128.0 / 255.0;
    let channels = format.channels();
    let mut sample = vec![gray; channels];
    if format.alpha {
        sample[channels - 1] = 1.0;
    }
    source.fill_rect(area, &sample);
    let params = FilterParams::LensBlur {
        radius: 0.0,
        blades: 6,
        curvature: 0.0,
        rotation: 0.0,
        depth: DepthSource::None,
        focal_distance: 0.0,
        invert_depth: false,
        brightness: 0.0,
        threshold: 255.0,
        noise: 50.0,
        distribution,
        monochromatic: false,
        seed: 27,
        depth_map: None,
    };
    let pixels = apply_in(&source, &params, area, area, None, area).read_region(area);
    let samples = pixels.chunks_exact(channels).map(|p| f64::from(p[0]) * 255.0);
    let count = samples.len() as f64;
    let mean = samples.clone().sum::<f64>() / count;
    (samples.map(|v| (v - mean).powi(2)).sum::<f64>() / count).sqrt()
}

#[test]
fn lens_blur_noise_keeps_the_weaker_scaling_outside_8_bit_rgb() {
    use photocraft_color::PixelFormat;
    for distribution in [Distribution::Uniform, Distribution::Gaussian] {
        let measured = flat_spread(PixelFormat::RGBA8, distribution);
        for format in [PixelFormat::RGBA16, PixelFormat::RGBA32F, PixelFormat::CMYKA8] {
            let spread = flat_spread(format, distribution);
            assert!(spread > 0.0 && spread < measured * 0.5, "{distribution:?} {format:?}: {spread} against {measured}");
        }
    }
}
