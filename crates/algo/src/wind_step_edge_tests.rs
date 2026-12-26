use super::*;

#[test]
fn wind_and_blast_carry_the_bright_side_into_a_darker_step() {
    let bounds = Rect::new(0, 0, 80, 32);
    let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
    for method in [WindMethod::Wind, WindMethod::Blast] {
        for from_right in [false, true] {
            let filter = FilterParams::Wind { method, from_right, seed: 1 };
            for (bright, dark, streaks) in [(255, 0, true), (0, 255, false), (128, 126, true), (128, 127, method == WindMethod::Blast)] {
                let mut src = Image::new(bounds, 1);
                for row in src.data.chunks_exact_mut(80) {
                    row[..40].fill(bright as f32 / 255.0);
                    row[40..].fill(dark as f32 / 255.0);
                    if from_right {
                        row.reverse();
                    }
                }
                let result = kernel(&filter, &src, bounds, &ctx);
                assert_eq!(result != src.data, streaks);
                for (row, original) in result.chunks_exact(80).zip(src.data.chunks_exact(80)) {
                    let upstream = if from_right { 40..80 } else { 0..40 };
                    assert_eq!(row[upstream.clone()], original[upstream]);
                }
                let tile = Rect::new(37, 0, 43, 32);
                let partial = kernel(&filter, &src, tile, &ctx);
                for (row, full) in partial.chunks_exact(6).zip(result.chunks_exact(80)) {
                    assert_eq!(row, &full[37..43]);
                }
            }
            let mut src = Image::new(bounds, 1);
            for row in src.data.chunks_exact_mut(80) {
                row.fill(1.0);
                row[40] = 0.0;
            }
            let result = kernel(&filter, &src, bounds, &ctx);
            assert!(result.chunks_exact(80).all(|row| row[..40].iter().chain(&row[41..]).all(|&v| v == 1.0)));
        }
    }
}
