use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: usize = 256;

/// Unlit Stained Glass, black borders, over a flat 256 x 256 picture, as RGBA samples.
fn glass(px: [f32; 4], cell: f32) -> Vec<f32> {
    let b = Rect::new(0, 0, SIDE as i32, SIDE as i32);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.write_region(b, &px.repeat(SIDE * SIDE));
    let mut e = GalleryEffect::new(GalleryFilter::StainedGlass);
    e.set("lightIntensity", 0.0);
    e.set("cellSize", cell);
    apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, b, b, None, 256, Some(b)).read_region(b)
}

fn gray(v: f32) -> [f32; 4] {
    [v / 255.0, v / 255.0, v / 255.0, 1.0]
}

/// The 4-connected areas where more than half of the cell colour `full` is left.
fn cells(out: &[f32], full: f32) -> usize {
    let mut open: Vec<bool> = out.chunks(4).map(|p| p[0] > full / 2.0).collect();
    let mut count = 0;
    for start in 0..open.len() {
        if !open[start] {
            continue;
        }
        count += 1;
        let mut todo = vec![start];
        while let Some(i) = todo.pop() {
            if !open[i] {
                continue;
            }
            open[i] = false;
            let (x, y) = (i % SIDE, i / SIDE);
            if x > 0 {
                todo.push(i - 1);
            }
            if x + 1 < SIDE {
                todo.push(i + 1);
            }
            if y > 0 {
                todo.push(i - SIDE);
            }
            if y + 1 < SIDE {
                todo.push(i + SIDE);
            }
        }
    }
    count
}

#[test]
fn cells_are_large_evenly_bordered_and_framed() {
    let full = 128.0 / 255.0;
    let out = glass(gray(128.0), 10.0);
    let count = cells(&out, full);
    assert!((90..=140).contains(&count), "{count} cells");
    let border = out.chunks(4).map(|p| 1.0 - p[0] / full).sum::<f32>() / (SIDE * SIDE) as f32;
    assert!(border < 0.25, "border covers {border}");
    for i in 0..SIDE {
        for (x, y) in [(i, 0), (i, SIDE - 1), (0, i), (SIDE - 1, i)] {
            assert!(out[(y * SIDE + x) * 4] < 1e-3, "no frame at ({x}, {y})");
        }
    }
    let large = cells(&glass(gray(128.0), 50.0), full);
    assert!((1..=2).contains(&large), "{large} cells at size 50");
    let small = glass(gray(128.0), 2.0);
    let colour = small.chunks(4).map(|p| p[0] / full).sum::<f32>() / (SIDE * SIDE) as f32;
    assert!(colour > 0.25, "cell colour covers {colour}");
}

#[test]
fn cell_colour_gains_contrast_and_keeps_its_hue() {
    let top = |out: &[f32], c: usize| out.chunks(4).map(|p| p[c]).fold(0.0, f32::max) * 255.0;
    let became = |v: f32| top(&glass(gray(v), 10.0), 0);
    let (dark, middle, light) = (became(64.0), became(128.0), became(200.0));
    assert!(dark < 60.0, "dark gray became {dark}");
    assert!((middle - 128.0).abs() < 0.5, "middle gray became {middle}");
    assert!(light > 204.0, "light gray became {light}");
    let red = glass([200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 0.5], 10.0);
    let (r, g, b) = (top(&red, 0), top(&red, 1), top(&red, 2));
    assert!(r > 204.0 && (r - 4.0 * g).abs() < 0.5 && (g - b).abs() < 0.5, "red became {r}, {g}, {b}");
    assert!(red.chunks(4).all(|p| (p[3] - 0.5).abs() < 1e-6), "transparency changed");
}
