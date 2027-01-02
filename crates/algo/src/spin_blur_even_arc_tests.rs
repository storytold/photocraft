//! #32081: Spin Blur gives every pixel the even average along its arc, however long that is.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::fxutil::add_sample_premul;
use crate::image::Image;
use crate::{FilterParams, SpinPin, apply};

/// A layer in one opaque grey.
fn grey(area: Rect, level: f32) -> Surface {
    let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    layer.fill_rect(area, &[level, level, level, 1.0]);
    layer
}

/// The pixels of `area` after a single spin on a layer as large as `bounds`.
fn spun(layer: &Surface, area: Rect, bounds: Rect, pin: SpinPin) -> Surface {
    apply(layer, &FilterParams::SpinBlur { pins: vec![pin] }, area, bounds, None)
}

fn round(radius: f32, blur_angle: f32) -> SpinPin {
    SpinPin { radius_x: radius, radius_y: radius, blur_angle, ..SpinPin::default() }
}

#[test]
fn stripes_come_close_to_the_calculated_average() {
    let bounds = Rect::new(0, 0, 400, 300);
    let mut layer = grey(bounds, 128.0 / 255.0);
    for x in (0..400).step_by(16) {
        layer.fill_rect(Rect::new(x, 0, x + 8, 150), &[0.0, 0.0, 0.0, 1.0]);
        layer.fill_rect(Rect::new(x + 8, 0, x + 16, 150), &[1.0; 4]);
    }
    let column = spun(&layer, Rect::new(200, 100, 201, 141), bounds, round(0.2, 15.0));
    for (y, average) in (100..=140).step_by(5).zip([137.0, 138.0, 140.0, 142.0, 144.0, 147.0, 152.0, 161.0, 179.0]) {
        let level = column.pixel(200, y)[0] * 255.0;
        assert!((level - average).abs() <= 10.0, "y {y}: {level}, not {average}");
    }
}

/// A dot 50 px to the right of the centre gives an arc from 45 degrees above to 45 degrees below, and each row crosses a part
/// of it.
#[test]
fn a_dot_spreads_evenly_along_its_arc() {
    let bounds = Rect::new(0, 0, 160, 160);
    let mut layer = grey(bounds, 0.0);
    layer.fill_rect(Rect::new(130, 80, 131, 81), &[1.0; 4]);
    let out = spun(&layer, bounds, bounds, round(75.0 / 160.0, 90.0));
    let light: Vec<f32> = (50..=110)
        .map(|y| {
            let slant = (y as f32 + 0.5 - 80.0) / 50.5;
            (80..160).map(|x| out.pixel(x, y)[0]).sum::<f32>() * (1.0 - slant * slant).sqrt()
        })
        .collect();
    let mean = light.iter().sum::<f32>() / light.len() as f32;
    assert!(mean > 0.0 && light.iter().all(|v| (v / mean - 1.0).abs() < 0.15), "{light:?}");
    assert!(out.pixel(80 - 50, 80)[0] == 0.0, "the other side stays black");
}

#[test]
fn a_long_arc_has_no_gaps() {
    let bounds = Rect::new(0, 0, 2000, 1500);
    let mut layer = grey(bounds, 0.0);
    layer.fill_rect(Rect::new(1498, 748, 1503, 753), &[1.0; 4]);
    // A tile the arc runs through, 30 degrees further.
    let tile = Rect::new(1410, 980, 1460, 1030);
    let out = spun(&layer, tile, bounds, round(0.5, 90.0));
    let (mut arc, mut beside) = (Vec::new(), Vec::new());
    for y in tile.y0..tile.y1 {
        for x in tile.x0..tile.x1 {
            let away = ((x as f32 + 0.5 - 1000.0).hypot(y as f32 + 0.5 - 750.0) - 500.5).abs();
            if away < 1.0 {
                arc.push(out.pixel(x, y)[0]);
            } else if away > 5.0 {
                beside.push(out.pixel(x, y)[0]);
            }
        }
    }
    let (low, high) = arc.iter().fold((f32::MAX, 0.0f32), |(low, high), v| (low.min(*v), high.max(*v)));
    assert!(arc.len() > 50 && low > 0.8 * high, "{low} to {high} in {} pixels", arc.len());
    assert!(beside.iter().all(|v| *v == 0.0), "the arc stays as wide as the square");
}

/// Short and long arcs in a turned ellipse that hangs over the edge of a partly transparent layer, against their average
/// over many places.
#[test]
fn an_ellipse_gives_every_pixel_the_average_of_its_arc() {
    let bounds = Rect::new(-20, 10, 220, 190);
    let mut data = Vec::new();
    for y in bounds.y0..bounds.y1 {
        for x in bounds.x0..bounds.x1 {
            let (x, y) = (x as f32, y as f32);
            data.extend([(x / 9.0).sin(), (y / 7.0).sin(), ((x + y) / 11.0).sin(), ((x - y) / 13.0).cos()].map(|v| 0.6 + 0.35 * v));
        }
    }
    let mut layer = grey(bounds, 0.0);
    layer.write_region(bounds, &data);
    let pin = SpinPin { x: 0.35, y: 0.4, radius_x: 0.8, radius_y: 0.3, angle: 25.0, blur_angle: 70.0, ..SpinPin::default() };
    assert_average_of_arcs(&layer, bounds, pin, 2.0);
}

/// Hard stripes across a narrow ellipse: at its two ends the detail lies along the long radius.
#[test]
fn a_narrow_ellipse_keeps_the_detail_at_its_ends() {
    let bounds = Rect::new(0, 0, 256, 256);
    let mut layer = grey(bounds, 0.0);
    for x in (8..256).step_by(16) {
        layer.fill_rect(Rect::new(x, 0, x + 8, 256), &[1.0; 4]);
    }
    let pin = SpinPin { radius_x: 100.0 / 256.0, radius_y: 20.0 / 256.0, blur_angle: 60.0, ..SpinPin::default() };
    assert_average_of_arcs(&layer, bounds, pin, 6.0);
}

/// Every pixel is within `levels` of the average over 1000 places along its arc.
fn assert_average_of_arcs(layer: &Surface, bounds: Rect, pin: SpinPin, levels: f32) {
    let out = spun(layer, bounds, bounds, pin.clone());
    let source = Image::read(layer, bounds);
    let (sin, cos) = pin.angle.to_radians().sin_cos();
    let (width, height) = (bounds.width() as f32, bounds.height() as f32);
    let centre = (bounds.x0 as f32 + pin.x * width, bounds.y0 as f32 + pin.y * height);
    let radii = (pin.radius_x * width.min(height), pin.radius_y * width.min(height));
    let mut checked = 0;
    for y in (bounds.y0..bounds.y1).step_by(3) {
        for x in (bounds.x0..bounds.x1).step_by(3) {
            let (dx, dy) = (x as f32 + 0.5 - centre.0, y as f32 + 0.5 - centre.1);
            let (u, v) = ((dx * cos + dy * sin) / radii.0, (dy * cos - dx * sin) / radii.1);
            // The blur fades out from here on.
            if u.hypot(v) > 0.85 {
                continue;
            }
            let mut sum = [0.0f32; 4];
            for i in 0..1000 {
                let (s, c) = (((i as f32 + 0.5) / 1000.0 - 0.5) * pin.blur_angle).to_radians().sin_cos();
                let (u, v) = ((u * c - v * s) * radii.0, (u * s + v * c) * radii.1);
                add_sample_premul(&source, centre.0 + u * cos - v * sin, centre.1 + u * sin + v * cos, bounds, true, &mut sum);
            }
            let want = [sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3], sum[3] / 1000.0];
            let got = out.pixel(x, y);
            assert!(got.iter().zip(want).all(|(got, want)| (got - want).abs() < levels / 255.0), "({x}, {y}): {got:?}, not {want:?}");
            checked += 1;
        }
    }
    assert!(checked > 400, "{checked}");
}

#[test]
fn an_even_area_does_not_change_in_any_spin() {
    let bounds = Rect::new(0, 0, 90, 70);
    let mut layer = grey(bounds, 0.0);
    let colour = [0.25, 0.5, 0.75, 0.6];
    layer.write_region(bounds, &colour.repeat(90 * 70));
    for (radius_x, radius_y, blur_angle) in [(1.0, 1.0, 360.0), (1.0, 0.01, 360.0), (0.3, 1e6, 90.0), (1e30, 1e30, 15.0), (0.0, 2.0, 200.0), (0.4, 0.4, 0.01)] {
        let pin = SpinPin { radius_x, radius_y, blur_angle, ..SpinPin::default() };
        let out = spun(&layer, bounds, bounds, pin.clone());
        for (x, y) in [(0, 0), (89, 69), (45, 35), (44, 35), (45, 60), (70, 36), (12, 50)] {
            let px = out.pixel(x, y);
            assert!(px.iter().zip(colour).all(|(v, want)| (v - want).abs() < 1e-4), "{pin:?}, ({x}, {y}): {px:?}");
        }
    }
}
