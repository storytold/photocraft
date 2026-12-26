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
            assert!(moves.iter().any(|m| *m != moves[0]), "rows move by different distances");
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
    }
}
