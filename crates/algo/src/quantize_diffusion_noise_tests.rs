use super::*;

const SIDE: usize = 64;

fn flat(gray: u8) -> Vec<f32> {
    flat_with(gray, BitmapMethod::GrainDiffusion)
}

fn flat_with(gray: u8, method: BitmapMethod) -> Vec<f32> {
    let mut plane = vec![f32::from(gray) / 255.0; SIDE * SIDE];
    to_bitmap(&mut plane, SIDE, method);
    plane
}

/// Share of the 2x2 blocks that form a checkerboard.
fn checker_share(plane: &[f32]) -> f32 {
    let mut count = 0;
    for y in 0..SIDE - 1 {
        for x in 0..SIDE - 1 {
            let at = |dx: usize, dy: usize| plane[(y + dy) * SIDE + x + dx];
            if at(0, 0) == at(1, 1) && at(1, 0) == at(0, 1) && at(0, 0) != at(1, 0) {
                count += 1;
            }
        }
    }
    count as f32 / ((SIDE - 1) * (SIDE - 1)) as f32
}

#[test]
fn grain_diffusion_breaks_up_the_mid_gray_checkerboard() {
    let share = checker_share(&flat(128));
    assert!(share < 0.6, "{share}");
}

#[test]
fn grain_diffusion_keeps_the_tone_and_solid_black_and_white() {
    for method in [BitmapMethod::GrainDiffusion, BitmapMethod::SeededGrainDiffusion(0), BitmapMethod::SeededGrainDiffusion(u32::MAX)] {
        for gray in [16u8, 48, 80, 112, 144, 176, 208, 240] {
            let mean = flat_with(gray, method).iter().sum::<f32>() / (SIDE * SIDE) as f32 * 255.0;
            assert!((mean - f32::from(gray)).abs() <= 3.0, "{method:?}, gray {gray}: mean {mean}");
        }
        assert!(flat_with(0, method).iter().all(|v| *v == 0.0), "{method:?}");
        assert!(flat_with(255, method).iter().all(|v| *v == 1.0), "{method:?}");
    }
    let mut near_white = vec![1.0 - 1e-6; SIDE * SIDE];
    to_bitmap(&mut near_white, SIDE, BitmapMethod::GrainDiffusion);
    assert!(near_white.iter().all(|v| *v == 1.0));
}

#[test]
fn grain_diffusion_in_strips_matches_the_whole_image() {
    let mut strips = vec![100.0 / 255.0; SIDE * SIDE];
    let mut converter = BitmapStrips::new(SIDE, BitmapMethod::GrainDiffusion);
    for strip in strips.chunks_mut(SIDE * 7) {
        converter.convert(strip);
    }
    assert_eq!(strips, flat(100));
}
