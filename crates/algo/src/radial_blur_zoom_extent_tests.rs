//! Zoom spreads a detail along its ray on both sides of the original position (#30121).

use crate::{Ctx, Image, RadialMethod, RadialQuality, blur};
use photocraft_color::ColorMode;
use photocraft_geom::Rect;
use photocraft_raster::Interrupt;

#[test]
fn zoom_reaches_inward_and_a_little_farther_outward() {
    let bounds = Rect::new(0, 0, 200, 200);
    let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
    let mut image = Image::new(bounds, 1);
    image.data[100 * 200 + 100] = 1.0;
    image.data[100 * 200 + 170] = 1.0;
    let out = Rect::new(100, 100, 200, 101);
    let (method, quality, centre) = (RadialMethod::Zoom, RadialQuality::Good, (0.5, 0.5));
    for (amount, first, last) in [(10.0, 68, 72), (50.0, 63, 79), (100.0, 57, 90)] {
        let plan = blur::radial::Plan::for_area(bounds, amount, method, quality, centre, out, &Interrupt::NONE).unwrap();
        let row = plan.filter(&image, out, &ctx, &Interrupt::NONE).unwrap();
        assert_eq!(row, blur::radial(&image, out, &ctx, amount, method, quality, centre));
        // Ignore the centre dot and count samples visible at 8 bits.
        let mut lit = (35..row.len()).filter(|&x| row[x] * 255.0 >= 0.5);
        let (lo, hi) = (lit.next().unwrap(), lit.next_back().unwrap());
        assert!(lo < 70 && hi > 70 && lo.abs_diff(first) <= 3 && hi.abs_diff(last) <= 3, "amount {amount}: {lo}..={hi}");
        if amount > 10.0 {
            assert!(hi - 70 > 70 - lo, "amount {amount}: {lo}..={hi}");
        } else {
            assert!(row[0] > 0.95, "the centre faded to {}", row[0]);
        }
    }
}

#[test]
fn zoom_keeps_a_white_pixel_white_for_extreme_finite_centres() {
    let bounds = Rect::new(0, 0, 1, 1);
    let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
    let mut image = Image::new(bounds, 1);
    image.data[0] = 1.0;
    let (method, quality) = (RadialMethod::Zoom, RadialQuality::Draft);
    for centre in [(f32::MIN, 0.5), (f32::MAX, 0.5), (0.5, f32::MIN), (0.5, f32::MAX), (f32::MIN, f32::MAX), (f32::MAX, f32::MIN)] {
        for amount in [50.0, 100.0] {
            let plan = blur::radial::Plan::for_area(bounds, amount, method, quality, centre, bounds, &Interrupt::NONE).unwrap();
            let prepared = plan.filter(&image, bounds, &ctx, &Interrupt::NONE).unwrap();
            let fallback = blur::radial(&image, bounds, &ctx, amount, method, quality, centre);
            for v in prepared.iter().chain(&fallback) {
                assert!((v - 1.0).abs() < 1e-5, "centre {centre:?} amount {amount}: {prepared:?} {fallback:?}");
            }
        }
    }
}
