//! The brush engine's pixels for one fixed stroke, as a digest a second platform can compare.
//!
//! RFC-0020's PhotoCraft adapter sends a stroke's changed pixels, so the author's view and every
//! replica agree by construction. That is not the whole story for a replica that renders a stroke
//! itself (a live preview, a replay, a future compact journal), and it says nothing about a stroke
//! whose bytes were produced on another OS: this example fixes the inputs and prints one digest,
//! so the same build on Linux, Windows and macOS can be compared byte for byte.
//!
//! The points are built from integer arithmetic only: a platform's `sin` is free to differ in the
//! last bit, and the probe must not be measuring libm instead of the brush.
//!
//! ```sh
//! cargo run --release -p photocraft-paint --example stroke_digest
//! cargo build --release -p photocraft-paint --example stroke_digest --target x86_64-pc-windows-gnu
//! wine target/x86_64-pc-windows-gnu/release/examples/stroke_digest.exe
//! ```
//!
//! A small round brush stays on the serial path; a 320 px tip crosses the renderer's
//! parallel threshold, so both the serial and the rayon paths have a digest. Each size runs twice —
//! the default pool and a one-thread pool — and the example fails if the two runs of one size
//! disagree. Two builds compare their `digest size=…` lines.

use photocraft_geom::Rect;
use photocraft_paint::{BrushSettings, StrokePoint, render_stroke};
use photocraft_raster::Surface;

const CANVAS: i32 = 2048;

/// A drag long enough to have hundreds of dabs, with pressure that changes along it.
fn points() -> Vec<StrokePoint> {
    (0..96)
        .map(|i| {
            let x = 200.0 + f64::from(i) * 17.0;
            let y = 600.0 + f64::from((i * 37) % 400);
            let pressure = 0.35 + (i % 13) as f32 / 20.0;
            StrokePoint::new(x, y, pressure)
        })
        .collect()
}

fn brush(size: f32) -> BrushSettings {
    BrushSettings {
        size,
        hardness: 0.7,
        spacing: 0.12,
        opacity: 0.9,
        flow: 0.65,
        pressure_size: true,
        pressure_opacity: true,
        color: [0.75, 0.19, 0.13, 1.0],
        ..BrushSettings::default()
    }
}

/// FNV-1a over the surface metadata and every allocated tile in coordinate order.
fn digest(surface: &Surface) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h = OFFSET;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(PRIME);
        }
    };
    mix(&surface.format().bytes_per_pixel().to_le_bytes());
    for (coord, tile) in surface.tiles() {
        mix(&coord.tx.to_le_bytes());
        mix(&coord.ty.to_le_bytes());
        mix(&tile.bytes());
    }
    h
}

fn run(size: f32) -> u64 {
    let mut surface = Surface::new(photocraft_color::PixelFormat::RGBA8);
    let b = brush(size);
    let p = points();
    let rect = Rect::new(0, 0, CANVAS, CANVAS);
    let damaged = render_stroke(&mut surface, &b, &p, None, false, 1.0);
    assert!(rect.contains_rect(&damaged), "the stroke stays inside the canvas");
    assert!(!damaged.is_empty(), "the stroke painted something");
    digest(&surface)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("stroke_digest {} {} rayon_threads={}", std::env::consts::OS, std::env::consts::ARCH, rayon::current_num_threads());
    let one = rayon::ThreadPoolBuilder::new().num_threads(1).build()?;
    let mut rows = Vec::new();
    for size in [48.0_f32, 320.0] {
        let default_pool = run(size);
        let serial = one.install(|| run(size));
        println!("size={size:>5} default=0x{default_pool:016x} serial=0x{serial:016x}");
        rows.push((size, default_pool, serial));
    }
    if rows.iter().any(|(_, default_pool, serial)| default_pool != serial) {
        return Err("the brush engine paints one stroke differently with one thread than with many".into());
    }
    for (size, digest, _) in &rows {
        println!("digest size={size:>5} 0x{digest:016x}");
    }
    Ok(())
}
