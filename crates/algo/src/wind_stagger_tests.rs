use super::*;

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f32; 4] = [1.0; 4];
const CLEAR: [f32; 4] = [0.0; 4];
const ROWS: usize = 32;

/// Stagger on `ROWS` rows that hold `row` read downwind; the result is read downwind too.
fn stagger(row: &[[f32; 4]], from_right: bool) -> Vec<Vec<[f32; 4]>> {
    let bounds = Rect::new(-7, 3, row.len() as i32 - 7, 3 + ROWS as i32);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
    let mut line = row.to_vec();
    if from_right {
        line.reverse();
    }
    let mut src = Image::new(bounds, 4);
    src.data = line.as_flattened().repeat(ROWS);
    let filter = FilterParams::Wind { method: WindMethod::Stagger, from_right, seed: 1 };
    assert_eq!(filter.halo(), Halo::Bounds, "a tile needs its whole rows");
    let whole = kernel(&filter, &src, bounds, &ctx);
    // Tiles, also where only turned pixels land, show the same as the whole.
    let mut tiles = src.clone();
    for x0 in (bounds.x0..bounds.x1).step_by(37) {
        let tile = Rect::new(x0, bounds.y0, (x0 + 37).min(bounds.x1), bounds.y1);
        let part = kernel(&filter, &src, tile, &ctx);
        for (from, to) in part.chunks_exact(tile.width() as usize * 4).zip(tiles.data.chunks_exact_mut(line.len() * 4)) {
            let at = (x0 - bounds.x0) as usize * 4;
            to[at..at + from.len()].copy_from_slice(from);
        }
    }
    assert_eq!(tiles.data, whole);
    let mut rows: Vec<Vec<[f32; 4]>> = whole.as_chunks::<4>().0.chunks_exact(line.len()).map(<[_]>::to_vec).collect();
    if from_right {
        rows.iter_mut().for_each(|row| row.reverse());
    }
    rows
}

/// #32458: the reference application turns the row up to the end of a dark run by about 0.63 of
/// that run, at any width; a pixel near the upwind end moves far, one near the other end hardly.
#[test]
fn stagger_turns_a_row_by_the_dark_run_after_a_drop() {
    for from_right in [false, true] {
        for (width, spot) in [(100, 50), (400, 200), (1000, 500), (300, 20), (300, 279)] {
            let mut row = vec![BLACK; width];
            row[spot] = WHITE;
            let dark = (width - 1 - spot) as f32;
            let mut moves = Vec::new();
            for out in stagger(&row, from_right) {
                assert_eq!(out.iter().filter(|px| **px == WHITE).count(), 1);
                moves.push(out.iter().position(|px| *px == WHITE).unwrap() as f32 - spot as f32);
            }
            let mean = moves.iter().sum::<f32>() / moves.len() as f32 / dark;
            assert!((0.6..0.68).contains(&mean), "width {width}, spot {spot}: {mean}");
            let (least, most) = moves.iter().fold((f32::MAX, 0.0f32), |(a, b), m| (a.min(*m), b.max(*m)));
            assert!(least >= 0.55 * dark - 1.0 && most <= 0.72 * dark + 1.0, "{least} to {most} of {dark}");
            assert!(dark < 400.0 || most - least > 0.05 * dark, "rows move by different distances: {least} to {most}");
        }
        // Brighter downwind only: nothing turns.
        let rising = [vec![BLACK; 50], vec![WHITE; 50]].concat();
        assert!(stagger(&rising, from_right).iter().all(|out| *out == rising));
        // Black on a clear layer is a drop: the row turns up to its far edge and no further.
        let shape = [vec![CLEAR; 80], vec![BLACK; 40], vec![CLEAR; 80]].concat();
        for out in stagger(&shape, from_right) {
            assert_eq!(out.iter().filter(|px| **px == BLACK).count(), 40);
            assert!(out[0] == BLACK && out[119] == BLACK && out[80] == CLEAR && out[120..].iter().all(|px| *px == CLEAR));
        }
        // A soft edge lies between clear and black: the body still turns, its far edge stays.
        let half = vec![[0.0, 0.0, 0.0, 0.5]];
        let soft = [vec![CLEAR; 80], half.clone(), vec![BLACK; 38], half.clone(), vec![CLEAR; 80]].concat();
        for out in stagger(&soft, from_right) {
            assert!(out[..2].contains(&BLACK) && out[118] == BLACK && out[119] == half[0], "the black body turned to the row's start");
        }
        // Two drops: the white start moves by both turns.
        let steps = [vec![WHITE; 100], vec![[0.5, 0.5, 0.5, 1.0]; 100], vec![BLACK; 100]].concat();
        for out in stagger(&steps, from_right) {
            let start = out.iter().position(|px| *px == WHITE).unwrap();
            assert!((109..=146).contains(&start), "{start}");
        }
        // The same levels in another order are as bright: nothing turns.
        for k in 1..60u8 {
            let [a, b, c, alpha] = [k, 3 * k, 4 * k + 7, 255 - k % 2 * 4 * k].map(|v| f32::from(v) / 255.0);
            let equal = [vec![[a, b, c, alpha]; 50], vec![[c, a, b, alpha]; 50], vec![[b, c, a, alpha]; 50]].concat();
            assert!(stagger(&equal, from_right).iter().all(|out| *out == equal), "{k}");
        }
    }
}

/// Stagger admits each active worker's two bounds-wide row buffers beside the float windows.
#[test]
fn stagger_admission_counts_each_workers_row_buffers() {
    let stagger = FilterParams::Wind { method: WindMethod::Stagger, from_right: false, seed: 1 };
    let wind = FilterParams::Wind { method: WindMethod::Wind, from_right: false, seed: 1 };
    let entry = (std::mem::size_of::<i64>() + std::mem::size_of::<usize>()) as u64;
    let narrow = Rect::new(0, 0, 64, 1);
    assert_eq!(stagger_bytes(&stagger, narrow, 1), 64 * entry);
    assert_eq!(stagger_bytes(&stagger, narrow, 8), 8 * 64 * entry);
    assert_eq!(stagger_bytes(&wind, narrow, 8), 0);
    // A very wide, one-row frame holds one tile row of work per worker, far above its float windows.
    let wide = Rect::new(0, 0, 300_000, 1);
    let tiles = u64::from(wide.width()).div_ceil(auto_tile(&stagger, wide).max(1) as u64);
    let workers = (rayon::current_num_threads().max(1) as u64).min(tiles);
    // The shared source (one float per column) and the row buffers of every active worker.
    assert!(working_bytes(&stagger, wide, wide, 1) >= 300_000 * 4 + 300_000 * entry * workers);
}
