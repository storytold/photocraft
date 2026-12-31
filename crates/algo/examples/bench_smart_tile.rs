//! Smart object tiling: the time to prepare a source and to cover a canvas with it, the part a move repeats.
//! cargo run --release -p photocraft-algo --example bench_smart_tile
//! Optional positional arguments: canvas width, canvas height.

fn main() {
    use photocraft_algo::smart_tile::{fill, plan, prepare};
    use photocraft_algo::transform::Interp;
    use photocraft_color::PixelFormat;
    use photocraft_geom::{Affine, Rect, TileRepeat};
    use photocraft_raster::Surface;
    use std::time::Instant;

    let size: Vec<i32> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let canvas = Rect::new(0, 0, size.first().copied().unwrap_or(4000), size.get(1).copied().unwrap_or(3000));
    let area = u64::from(canvas.width()) * u64::from(canvas.height());
    for (name, side, scale, degrees) in [
        ("4000 px at 10 %", 4000, 0.1, 0.0f64),
        ("4000 px at 10 %, turned", 4000, 0.1, 30.0),
        ("1000 px at 100 %", 1000, 1.0, 0.0),
        ("1000 px at 100 %, turned", 1000, 1.0, 30.0),
        ("5000 px at 90 %, turned", 5000, 0.9, 30.0),
        ("400 px at 1 %", 400, 0.01, 0.0),
        ("400 px at 1 %, turned", 400, 0.01, 30.0),
    ] {
        let rect = Rect::new(0, 0, side, side);
        let mut src = Surface::new(PixelFormat::RGBA8);
        let bytes: Vec<u8> = (0..side).flat_map(|y| (0..side).flat_map(move |x| [(x / 3) as u8, (y / 5) as u8, (x ^ y) as u8, 255])).collect();
        src.write_interleaved(rect, &bytes);
        let (s, c) = degrees.to_radians().sin_cos();
        let t = Affine { m: [c * scale, s * scale, -s * scale, c * scale, 700.0, 500.0] };
        let interp = Interp::BicubicAutomatic;
        let Some(plan) = plan(rect, &t, [TileRepeat::Repeat; 2], interp, area) else { continue };
        let start = Instant::now();
        let Ok(ready) = prepare(&src, rect, plan, [TileRepeat::Repeat; 2], interp) else { continue };
        let prepared = start.elapsed();
        let start = Instant::now();
        let out = (0..5).filter_map(|i| fill(&ready, rect, &Affine::translate(f64::from(i), 0.0).mul(&t), canvas).ok()).last();
        let filled = start.elapsed() / 5;
        println!(
            "{name:<26} prepare {:>7.1} ms  fill {:>7.1} ms  ({} tiles)",
            prepared.as_secs_f64() * 1e3,
            filled.as_secs_f64() * 1e3,
            out.map_or(0, |s| s.tile_count())
        );
    }
}
