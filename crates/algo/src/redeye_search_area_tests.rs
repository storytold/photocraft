//! Red Eye click search and skin fallback (#12568).
use super::*;

const SKIN: [f32; 4] = [200.0 / 255.0, 150.0 / 255.0, 120.0 / 255.0, 1.0];
const RED: [f32; 4] = [210.0 / 255.0, 40.0 / 255.0, 40.0 / 255.0, 1.0];

#[test]
fn a_shaded_red_disc_wider_than_the_search_area_is_left_alone() {
    for rim_green in [0.5, 0.85] {
        let mut px = vec![[1.0; 4]; 201 * 201];
        for (i, p) in px.iter_mut().enumerate() {
            let distance = ((i % 201) as f32 - 100.0).hypot((i / 201) as f32 - 100.0);
            if distance <= 90.0 {
                let green = 0.1 + (rim_green - 0.1) * distance / 90.0;
                *p = [1.0, green, green, 1.0];
            }
        }
        let before = px.clone();
        let changed = apply_in_window(&mut px, (201, 201), (100, 100), (0, 0), search_radius(800, 600), 50.0, 50.0);
        assert_eq!(changed, 0);
        assert!(px == before);
    }
}

#[test]
fn nearer_skin_does_not_hide_the_pupil_and_blue_is_untouched() {
    let mut src = vec![SKIN; 800 * 600];
    for (cy, colour) in [(200, RED), (450, [40.0 / 255.0, 60.0 / 255.0, 120.0 / 255.0, 1.0])] {
        for y in cy - 40..cy + 40 {
            for x in 160..240 {
                let d = (x as f32 + 0.5 - 200.0).hypot(y as f32 + 0.5 - cy as f32);
                if d < 40.0 {
                    src[y * 800 + x] = if d < 18.0 { colour } else { [1.0; 4] };
                }
            }
        }
    }
    let click = |at| {
        let mut px = src.clone();
        apply_in_window(&mut px, (800, 600), at, (0, 0), search_radius(800, 600), 50.0, 50.0);
        px
    };
    let centre = click((200, 200));
    assert!(centre == click((230, 200)));
    assert!(src == click((200, 450)));
    for (&before, after) in src.iter().zip(centre) {
        assert_eq!(before != after, before == RED);
    }
}

#[test]
fn a_dim_red_pupil_is_corrected_instead_of_a_brighter_patch_nearby() {
    for [r, g, b] in [[100.0, 40.0, 35.0], [95.0, 35.0, 30.0]] {
        let pupil = [r / 255.0, g / 255.0, b / 255.0, 1.0];
        let mut px = vec![SKIN; 81 * 81];
        let (rows, _) = px.as_chunks_mut::<81>();
        for row in &mut rows[36..45] {
            row[36..45].fill(pupil);
            row[60..69].fill(RED);
        }
        let before = px.clone();
        apply_in_window(&mut px, (81, 81), (40, 40), (0, 0), 32.0, 50.0, 50.0);
        for (old, new) in before.into_iter().zip(px) {
            if old == pupil {
                assert!(new[0] < old[0] && new[0] == new[1] && new[1] == new[2], "{old:?} became {new:?}");
            } else {
                assert_eq!(new, old);
            }
        }
    }
}

#[test]
fn a_square_corner_is_in_reach_but_pixels_beyond_the_box_are_not() {
    let mut px = vec![[1.0; 4]; 201 * 201];
    for y in 160..170 {
        for x in 160..170 {
            px[y * 201 + x] = RED;
        }
        px[y * 201 + 180] = RED;
    }
    let n = apply_in_window(&mut px, (201, 201), (100, 100), (0, 0), search_radius(800, 600), 50.0, 50.0);
    assert_eq!(n, 100);
    assert_eq!(px[165 * 201 + 180], RED);
}

#[test]
fn plain_skin_fades_smoothly_with_document_size_independently_of_tool_settings() {
    for (width, height, expected, tolerance) in [(800, 600, 149, 4), (1800, 2400, 453, 8)] {
        let radius = search_radius(width, height);
        let mid = radius as usize + 1;
        let side = 2 * mid + 1;
        let click = |size, darken| {
            let mut px = vec![SKIN; side * side];
            apply_in_window(&mut px, (side, side), (0, 0), (-(mid as i32), -(mid as i32)), radius, size, darken);
            px
        };
        let px = click(50.0, 50.0);
        for (size, darken) in [(1.0, 50.0), (100.0, 50.0), (50.0, 1.0), (50.0, 100.0)] {
            assert!(click(size, darken) == px);
        }
        let row = &px[mid * side..(mid + 1) * side];
        let changed = row.iter().filter(|p| (p[0] * 255.0).round() != 200.0).count();
        assert!(changed.abs_diff(expected) <= tolerance, "{changed}");
        for c in 0..3 {
            assert!((row[mid][c] * 255.0 - [170.0, 159.0, 152.0][c]).abs() < 3.0);
            assert!(row.windows(2).all(|p| (p[0][c] - p[1][c]).abs() * 255.0 <= 6.0));
            assert!(px.iter().all(|p| (p[c] - SKIN[c]).abs() * 255.0 <= 40.0));
        }
        assert_eq!(row[0], SKIN);
        assert_eq!(row[side - 1], SKIN);
    }
    assert!(2 * (search_radius(u32::MAX, u32::MAX) as u32 + halo_radius() as u32) < MAX_WINDOW);
}
