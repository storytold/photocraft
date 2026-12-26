use super::*;

#[test]
fn stagger_rotates_only_rows_with_a_downwind_drop() {
    for width in [100, 400, 1000] {
        let bounds = Rect::new(-7, 3, width - 7, 35);
        let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
        let width = width as usize;
        for from_right in [false, true] {
            let mut src = Image::new(bounds, 1);
            let spot = if from_right { 1 } else { width - 2 };
            for row in src.data.chunks_exact_mut(width) {
                row[spot] = 1.0;
            }
            let rising = &mut src.data[..width];
            if from_right {
                rising[..width / 2].fill(1.0);
            } else {
                rising[width / 2..].fill(1.0);
            }
            let filter = FilterParams::Wind { method: WindMethod::Stagger, from_right, seed: 1 };
            assert_eq!(filter.halo(), Halo::Bounds);
            let result = kernel(&filter, &src, bounds, &ctx);
            assert_eq!(result[..width], src.data[..width]);
            let mut distances = Vec::new();
            for row in result.chunks_exact(width).skip(1) {
                assert_eq!(row.iter().filter(|&&v| v == 1.0).count(), 1);
                let moved = row.iter().position(|&v| v == 1.0).expect("one white pixel");
                let distance = if from_right { spot + width - moved } else { moved + width - spot };
                distances.push(distance % width);
            }
            assert!(distances.iter().all(|&d| d > width / 5 && d < width / 2));
            assert!(distances.windows(2).any(|pair| pair[0] != pair[1]));
            let mean = distances.iter().sum::<usize>() as f32 / distances.len() as f32;
            assert!((mean / width as f32 - 0.31).abs() < 0.03);
            let tile = Rect::new(bounds.x0, bounds.y0, bounds.x0 + 13, bounds.y1);
            let part = kernel(&filter, &src, tile, &ctx);
            for (row, full) in part.chunks_exact(13).zip(result.chunks_exact(width)) {
                assert_eq!(row, &full[..13]);
            }
        }
    }
}
