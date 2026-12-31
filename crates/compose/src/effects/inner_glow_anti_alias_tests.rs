//! Original synthetic quadrilateral and contour; generated parameters only.
use super::*;

fn polygon() -> Map {
    let mut m = Map::new(33, 29, 0.0);
    for y in 0..m.h {
        for x in 0..m.w {
            let n = (0..16)
                .flat_map(|dy| (0..16).map(move |dx| (16 * x + dx, 16 * y + dy)))
                .filter(|&(u, v)| (96..352).contains(&v) && u * 3 >= 80 + v && u * 4 + v < 1840)
                .count();
            m.v[y * m.w + x] = n as f32 / 256.0;
        }
    }
    m
}

fn effect(anti_alias: bool) -> Glow {
    // A synthetic nonlinear curve; only the preset identifier is real.
    let points = [(0.0, 0.0), (0.25, 0.125), (0.5, 0.75), (1.0, 1.0)];
    Glow {
        common: photocraft_doc::FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
        paint: FxPaint::Color(photocraft_color::Color::BLACK),
        technique: GlowTechnique::Softer,
        spread: 0.0,
        size: 3.0,
        contour: Contour::Custom {
            name: "Gaussian".into(),
            points: points.into_iter().map(|(input, output)| photocraft_doc::adjust::CurvePoint { input, output }).collect(),
            corners: vec![false, true, true, false],
        },
        anti_alias,
        range: 1.0,
        jitter: 0.0,
        noise: 0.0,
        source: GlowSource::Edge,
        interpolation: None,
    }
}

fn reference_point(shape: &Map, x: i64, y: i64) -> f32 {
    // Evaluate two width-three box passes directly, then the synthetic polyline.
    let mut a = 0.0;
    for j in -1..=1 {
        for i in -1..=1 {
            for v in -1..=1 {
                for u in -1..=1 {
                    a += 1.0 - shape.get(x + i + u, y + j + v);
                }
            }
        }
    }
    let v = a / 81.0;
    if v < 0.25 {
        0.5 * v
    } else if v < 0.5 {
        0.125 + 2.5 * (v - 0.25)
    } else {
        0.75 + 0.5 * (v - 0.5)
    }
}

fn reference_area(centers: &Map, x: i64, y: i64) -> f64 {
    // Fine midpoint integration as an oracle independent of the analytic filter weights.
    let mid = |i| f64::from(2 * i + 1) / 32.0 - 0.5;
    let mut area = 0.0;
    for j in 0..16 {
        for i in 0..16 {
            let sx = x as f64 + mid(i);
            let sy = y as f64 + mid(j);
            let (ix, iy) = (sx.floor() as i64, sy.floor() as i64);
            for v in 0..=1 {
                for u in 0..=1 {
                    area += f64::from(centers.get(ix + u, iy + v)) * (1.0 - (sx - (ix + u) as f64).abs()) * (1.0 - (sy - (iy + v) as f64).abs());
                }
            }
        }
    }
    area / 256.0
}

#[test]
fn checked_inner_glow_approaches_pixel_area_coverage_without_painting_outside_the_polygon() {
    let shape = polygon();
    let mut centers = shape.clone();
    for y in 0..shape.h {
        for x in 0..shape.w {
            centers.v[y * shape.w + x] = reference_point(&shape, x as i64, y as i64);
        }
    }
    let off = glow_map(&shape, &effect(false), true, (0, 0));
    let on = glow_map(&shape, &effect(true), true, (0, 0));
    let mut point_error = 0.0;
    let mut filtered_error = 0.0;
    for y in 0..shape.h as i64 {
        for x in 0..shape.w as i64 {
            let a = shape.get(x, y);
            let disabled = off.get(x, y);
            let enabled = on.get(x, y);
            assert!((0.0..=a).contains(&enabled), "coverage escapes the shape at {x},{y}");
            if a > 0.0 {
                assert!((disabled - a * centers.get(x, y)).abs() < 1.0 / 1024.0, "unchecked glow must still sample the pixel centre at {x},{y}");
                let target = f64::from(a) * reference_area(&centers, x, y);
                point_error += (f64::from(disabled) - target).abs();
                filtered_error += (f64::from(enabled) - target).abs();
            }
        }
    }
    assert!(point_error > 0.1, "the polygon must distinguish point sampling from area coverage");
    assert!(filtered_error < point_error / 8.0, "area integration must improve the edge: {filtered_error} vs {point_error}");
}

#[test]
fn the_checkbox_does_not_filter_linear_or_precise_inner_glow() {
    let shape = polygon();
    for disabled in [Glow { contour: Contour::Linear, ..effect(false) }, Glow { technique: GlowTechnique::Precise, ..effect(false) }] {
        let on = glow_map(&shape, &Glow { anti_alias: true, ..disabled.clone() }, true, (0, 0));
        let off = glow_map(&shape, &disabled, true, (0, 0));
        assert!(on.v.iter().zip(&off.v).all(|(a, b)| a.to_bits() == b.to_bits()));
    }
}
