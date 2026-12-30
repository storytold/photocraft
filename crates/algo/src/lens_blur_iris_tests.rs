//! Check the light cast by one bright point, including the reflection from gathering samples.
use super::*;

fn spot(blades: u32, rotation: f32, curvature: f32) -> Image {
    let rect = Rect::new(-14, -14, 15, 15);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Grayscale, alpha: false };
    let mut source = Image::new(rect, 1);
    let center = source.data.len() / 2;
    source.data[center] = 1.0;
    let params = FilterParams::LensBlur {
        radius: 13.25,
        blades,
        curvature,
        rotation,
        depth: DepthSource::None,
        focal_distance: 0.0,
        invert_depth: false,
        brightness: 0.0,
        threshold: 255.0,
        noise: 0.0,
        distribution: Distribution::Uniform,
        monochromatic: false,
        seed: 0,
        depth_map: None,
    };
    Image { rect, ch: 1, data: kernel(&params, &source, rect, &ctx) }
}

#[test]
fn lens_blur_iris_starts_with_a_left_corner_and_turns_counterclockwise() {
    let reach = |s: &Image, dx, dy| (1..s.rect.x1).rev().find(|&r| s.get(dx * r, dy * r, 0) > 0.0).unwrap();
    for blades in 3..=8 {
        let start = spot(blades, 0.0, 0.0);
        // Half a blade spacing puts a flat side where the left corner was.
        let turned = spot(blades, 180.0 / blades as f32, 0.0);
        assert!(reach(&start, -1, 0) > reach(&turned, -1, 0), "{blades} blades");
        if blades == 6 {
            assert!(reach(&turned, 0, 1) > reach(&turned, 1, 0));
        }
    }
    let down = spot(3, 90.0, 0.0);
    assert!(reach(&down, 0, 1) > reach(&down, 0, -1));
    // A scripted angle outside the dial's range keeps the old orientation.
    let legacy = spot(3, -360.0, 0.0);
    assert!(reach(&legacy, 0, 1) > reach(&legacy, 0, -1));
    let circle = spot(3, 90.0, 100.0);
    assert_eq!(reach(&circle, 0, -1), reach(&circle, 0, 1));
}
