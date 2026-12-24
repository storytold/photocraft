//! #27670: Crystallize makes about twice as many cells as there are Cell Size squares.

use std::collections::HashSet;

use photocraft_color::ColorMode;

use super::*;

#[test]
fn crystallize_packs_about_two_cells_into_each_cell_size_square() {
    let rect = Rect::new(0, 0, 280, 280);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: false };
    // Every pixel has its own colour, so a cell's colour names the pixel its point is in.
    let mut src = Image::new(rect, 3);
    for (i, px) in src.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = xy(rect, i);
        *px = [x as f32 / 1024.0, y as f32 / 1024.0, 0.0];
    }
    // Count only points well inside the image, where no cell is cut off.
    let inner = 40.0 / 1024.0..240.0 / 1024.0;
    for size in [10.0f32, 20.0] {
        let mut cells = 0;
        for seed in 0..5 {
            let out = crystallize(&src, rect, &ctx, size, seed);
            let points: HashSet<(u32, u32)> =
                out.as_chunks::<3>().0.iter().filter(|p| inner.contains(&p[0]) && inner.contains(&p[1])).map(|p| (p[0].to_bits(), p[1].to_bits())).collect();
            cells += points.len();
        }
        let per_square = cells as f32 / 5.0 / (200.0 / size).powi(2);
        assert!((1.7..2.4).contains(&per_square), "size {size}: {per_square} cells per square");
    }
}
