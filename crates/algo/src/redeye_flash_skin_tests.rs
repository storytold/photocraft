//! A pupil that touches flash-lit, pinkish skin (#25049).
use super::*;

/// Skin under a flash: red enough for `is_red_eye`, not for `skin_tone`.
const FLASH_SKIN: [f32; 4] = [225.0 / 255.0, 160.0 / 255.0, 150.0 / 255.0, 1.0];
const RED: [f32; 4] = [210.0 / 255.0, 40.0 / 255.0, 40.0 / 255.0, 1.0];
const IRIS: [f32; 4] = [110.0 / 255.0, 75.0 / 255.0, 50.0 / 255.0, 1.0];
const W: usize = 400;
const H: usize = 300;

/// An eye at (200,150): white r=40, brown iris r=30, red pupil r=16, with skin above `lid`. With
/// `patch`, the lid right above the pupil is redder skin (225,150,140), which still passes the
/// first redness bar.
fn eye(lid: usize, patch: bool) -> Vec<[f32; 4]> {
    let mut px = vec![FLASH_SKIN; W * H];
    if patch {
        for y in lid - 4..lid {
            for x in 194..206 {
                px[y * W + x] = [225.0 / 255.0, 150.0 / 255.0, 140.0 / 255.0, 1.0];
            }
        }
    }
    for y in lid..H {
        for x in 0..W {
            let d = (x as f32 + 0.5 - 200.0).hypot(y as f32 + 0.5 - 150.0);
            if d < 40.0 {
                px[y * W + x] = if d < 16.0 {
                    RED
                } else if d < 30.0 {
                    IRIS
                } else {
                    [235.0 / 255.0, 235.0 / 255.0, 230.0 / 255.0, 1.0]
                };
            }
        }
    }
    px
}

fn click(px: &mut [[f32; 4]]) -> u32 {
    apply_in_window(px, (W, H), (200, 150), (0, 0), search_radius(800, 600), 50.0, 50.0)
}

#[test]
fn a_pupil_under_an_eyelid_of_flash_lit_skin_is_corrected_and_the_skin_is_not() {
    for patch in [false, true] {
        // The lid covers the top 8 px of the pupil, so the pupil touches the skin.
        let before = eye(142, patch);
        let mut px = before.clone();
        assert!(click(&mut px) > 0);
        for (b, a) in before.iter().zip(&px) {
            if *b == RED {
                assert!(a[0] < b[0] && (a[0] - a[1]).abs() < 1e-5, "pupil {a:?}");
            } else {
                assert_eq!(a, b, "only the pupil changes (patch {patch})");
            }
        }
        // The corrected eye has no red left but the skin: a second click finds nothing.
        let once = px.clone();
        assert_eq!(click(&mut px), 0);
        assert!(px == once);
    }
}

#[test]
fn a_pupil_against_uniform_redder_skin_is_corrected() {
    for skin in [[225.0, 150.0, 140.0], [170.0, 105.0, 85.0]] {
        let skin = [skin[0] / 255.0, skin[1] / 255.0, skin[2] / 255.0, 1.0];
        let mut px = vec![skin; W * H];
        for row in &mut px.as_chunks_mut::<W>().0[140..160] {
            row[190..210].fill(RED);
        }
        let before = px.clone();
        assert!(click(&mut px) > 0);
        for (old, new) in before.iter().zip(&px) {
            if *old == RED {
                assert!(new[0] < old[0] && (new[0] - new[1]).abs() < 1e-5);
            } else {
                assert_eq!(old, new);
            }
        }
    }
}

#[test]
fn peeling_the_skin_between_two_red_blocks_corrects_only_the_clicked_one() {
    // S flash skin, R red, B redder skin, N grey; a click at (2,3). Peeling B leaves two blocks.
    let rows = ["SSSSSSSSSS", "SSSSSSSSSS", "SSRRBBRRSS", "NNRRNNRRNN", "NNNNNNNNNN", "NNNNNNNNNN"];
    let before: Vec<[f32; 4]> = rows
        .iter()
        .flat_map(|row| row.chars())
        .map(|c| match c {
            'S' => FLASH_SKIN,
            'R' => RED,
            'B' => [225.0 / 255.0, 150.0 / 255.0, 140.0 / 255.0, 1.0],
            _ => [0.5, 0.5, 0.5, 1.0],
        })
        .collect();
    let mut px = before.clone();
    assert!(apply_in_window(&mut px, (10, 6), (2, 3), (0, 0), 64.0, 50.0, 50.0) > 0);
    for y in 2..4 {
        assert!(px[y * 10 + 2] != before[y * 10 + 2], "the clicked block changes");
        for x in 4..8 {
            assert_eq!(px[y * 10 + x], before[y * 10 + x], "({x},{y}) stays");
        }
    }
}
