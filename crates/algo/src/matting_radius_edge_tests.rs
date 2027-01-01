//! #31854: Select and Mask's Radius moves the selection edge onto a colour edge in the picture
//! within the radius instead of blurring it. The test document is the issue's: an 800 × 600 layer
//! "Subject" and the selection 140..360 × 140..360, 10 px outside the red square.

use super::*;
use crate::segment::Sampler;

/// The layer "Subject": transparent, a grey floor over y 300..600, a red square at 150..350 and a
/// blue circle in the box 450..650 × 150..350.
struct Subject;

impl Sampler for Subject {
    fn rgba(&self, r: Rect) -> Vec<[f32; 4]> {
        let mut v = Vec::with_capacity(r.width() as usize * r.height() as usize);
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let c = if (150..350).contains(&x) && (150..350).contains(&y) {
                    [220.0, 30.0, 30.0, 255.0]
                } else if (fx - 550.0).powi(2) + (fy - 250.0).powi(2) <= 100.0 * 100.0 {
                    [30.0, 60.0, 220.0, 255.0]
                } else if y >= 300 {
                    [128.0, 128.0, 128.0, 255.0]
                } else {
                    [0.0; 4]
                };
                v.push(c.map(|c| c / 255.0));
            }
        }
        v
    }
}

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 800, y1: 600 };

fn refined_from(sel: Rect, p: &RefineParams) -> Option<Surface> {
    let mut mask = Surface::new(PixelFormat::GRAY8);
    mask.fill_rect(sel, &[1.0]);
    refine_surface(&Subject, &mask, CANVAS, p, None).expect("refined")
}

fn refined(p: &RefineParams) -> Option<Surface> {
    refined_from(Rect::new(140, 140, 360, 360), p)
}

fn at(s: &Option<Surface>, x: i32, y: i32) -> u8 {
    s.as_ref().map_or(0, |s| (s.sample_channel(x, y, 0) * 255.0).round() as u8)
}

fn row(s: &Option<Surface>, xs: Range<i32>, y: i32) -> Vec<u8> {
    xs.map(|x| at(s, x, y)).collect()
}

fn radius(r: f32, smart: bool) -> RefineParams {
    RefineParams { radius: r, smart_radius: smart, ..RefineParams::default() }
}

/// FNV-1a over the whole refined canvas, row by row.
fn digest(s: &Option<Surface>) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for y in CANVAS.y0..CANVAS.y1 {
        for x in CANVAS.x0..CANVAS.x1 {
            hash = (hash ^ u64::from(at(s, x, y))).wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// The largest value in `xs` along `y`, and the smallest in `full` along `y`.
fn margin_and_inside(s: &Option<Surface>, margin: Range<i32>, full: Range<i32>, y: i32) -> (u8, u8) {
    (row(s, margin, y).into_iter().max().unwrap_or(0), row(s, full, y).into_iter().min().unwrap_or(255))
}

/// Done when 1 and 2: Radius 10 and 30 leave the margin outside the red square unselected and
/// reach full selection at the colour edge, on every side. The reference leaves 0 up to x 142
/// (Radius 10) and x 147 (Radius 30), and 255 from x 150.
#[test]
fn radius_10_and_30_move_the_edge_onto_the_colour_edge() {
    for (r, clear_to) in [(10.0, 143), (30.0, 148)] {
        let s = refined(&radius(r, false));
        let (margin, inside) = margin_and_inside(&s, 120..clear_to, 150..200, 250);
        assert!(margin <= 8 && inside >= 247, "radius {r}, y 250: margin up to {margin}, colour edge from {inside}: {:?}", row(&s, 120..160, 250));
        // The right edge (red to 350, selection to 360) and, by columns, the top and bottom.
        let right: Vec<u8> = (360 - (clear_to - 140)..380).map(|x| at(&s, x, 250)).collect();
        let top: Vec<u8> = (120..clear_to).map(|y| at(&s, 250, y)).collect();
        let bottom: Vec<u8> = (360 - (clear_to - 140)..380).map(|y| at(&s, 250, y)).collect();
        for (side, v) in [("right", &right), ("top", &top), ("bottom", &bottom)] {
            assert!(v.iter().all(|v| *v <= 8), "radius {r}, {side} margin: {v:?}");
        }
        let full = [at(&s, 349, 250), at(&s, 250, 150), at(&s, 250, 349)];
        assert!(full.iter().all(|v| *v >= 247), "radius {r}: the square's other edges {full:?}");
        // The top left corner, on the diagonal: the reference has 0 up to 148 at Radius 30.
        let diag: Vec<u8> = (120..clear_to).map(|d| at(&s, d, d)).collect();
        assert!(diag.iter().all(|v| *v <= 8) && at(&s, 150, 150) >= 247, "radius {r}, diagonal: {:?}", (120..160).map(|d| at(&s, d, d)).collect::<Vec<_>>());
    }
}

/// The edge also moves out to a colour edge outside the selection.
#[test]
fn radius_grows_the_selection_out_to_a_colour_edge() {
    let s = refined_from(Rect::new(160, 160, 340, 340), &radius(15.0, false));
    let (margin, inside) = margin_and_inside(&s, 120..150, 150..170, 250);
    assert!(margin <= 8 && inside >= 247, "{:?}", row(&s, 140..170, 250));
}

/// Done when 2, with Smart Radius: the reference's ramp runs from x 128 to 143 (0 before, 255
/// from 144). It does not move onto the colour edge, and neither does ours (today's result).
#[test]
fn smart_radius_10_stays_within_the_reference_ramp() {
    let s = refined(&radius(10.0, true));
    let (outside, inside) = margin_and_inside(&s, 100..128, 144..200, 250);
    assert!(outside <= 8 && inside >= 247, "{:?}", row(&s, 120..150, 250));
    assert_eq!(row(&s, 136..144, 250), [0, 46, 102, 113, 125, 137, 148, 255], "today's Smart Radius row");
}

/// Done when 3: Radius 0 leaves the selection unchanged.
#[test]
fn radius_0_leaves_the_selection_unchanged() {
    let s = refined(&radius(0.0, false));
    for y in [130, 140, 250, 359, 360] {
        assert_eq!(
            row(&s, 100..400, y),
            (100..400).map(|x| if (140..360).contains(&x) && (140..360).contains(&y) { 255 } else { 0 }).collect::<Vec<u8>>(),
            "y {y}"
        );
    }
}

/// Done when 4: with no colour edge within the radius the edge is not moved. Radius 3 at x 140
/// (the colour edge is 10 px away) and Radius 10 around a selection on a flat area keep today's
/// ramp, centred on the old edge.
#[test]
fn an_edge_with_no_colour_edge_within_the_radius_stays_put() {
    let s = refined(&radius(3.0, false));
    assert_eq!(row(&s, 135..145, 250), [0, 31, 52, 78, 109, 146, 177, 203, 224, 255]);
    let flat = refined_from(Rect::new(20, 20, 100, 100), &radius(10.0, false));
    let ramp = row(&flat, 5..36, 60);
    assert_eq!(ramp.iter().position(|v| *v >= 128), Some(15), "the edge at x 20: {ramp:?}");
    assert_eq!(row(&flat, 9..32, 60), [33, 38, 45, 53, 61, 69, 79, 88, 99, 110, 121, 134, 145, 156, 167, 176, 186, 194, 202, 210, 217, 223, 255]);
}

/// A colour edge just beyond the radius does not move the edge either: Radius 3 with the edge at
/// x 140 and red on black from x 148 (within the sampling window) or from x 144 (one pixel past the
/// radius) keeps today's ramp.
#[test]
fn a_colour_edge_beyond_the_radius_does_not_move_the_edge() {
    struct RedFrom(i32);
    impl Sampler for RedFrom {
        fn rgba(&self, r: Rect) -> Vec<[f32; 4]> {
            (r.y0..r.y1)
                .flat_map(|_| r.x0..r.x1)
                .map(|x| if x >= self.0 { [220.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0] } else { [0.0, 0.0, 0.0, 1.0] })
                .collect()
        }
    }
    let mut mask = Surface::new(PixelFormat::GRAY8);
    mask.fill_rect(Rect::new(140, 140, 360, 360), &[1.0]);
    for (from, today) in [(148, RED_FROM_148_TODAY), (144, RED_FROM_144_TODAY)] {
        let s = refine_surface(&RedFrom(from), &mask, CANVAS, &radius(3.0, false), None).expect("refined");
        assert_eq!(row(&s, 134..150, 250), today, "red from x {from}");
    }
}

const RED_FROM_148_TODAY: [u8; 16] = [0, 0, 31, 52, 78, 109, 146, 177, 203, 224, 255, 255, 255, 255, 255, 255];
/// Without the colour matte (as before #31854): the image guide bends the ramp slightly towards the red.
const RED_FROM_144_TODAY: [u8; 16] = [0, 0, 31, 52, 76, 105, 142, 173, 199, 220, 255, 255, 255, 255, 255, 255];

/// Done when 5: the preview and OK run the same refinement on tiles with a halo; the result must
/// not depend on the tiling. The whole canvas as one buffer gives the same mask.
#[test]
fn tiled_result_matches_one_buffer() {
    let img = Subject.rgb(CANVAS);
    let (w, h) = (CANVAS.width() as usize, CANVAS.height() as usize);
    let m: Vec<f32> = (0..w * h).map(|i| if (140..360).contains(&(i % w)) && (140..360).contains(&(i / w)) { 1.0 } else { 0.0 }).collect();
    for p in [radius(10.0, false), radius(30.0, false), RefineParams { feather: 2.0, smooth: 20.0, ..radius(6.0, false) }] {
        let whole = refine_buffer(Some(&img), &m, w, h, &p);
        let tiled = refined(&p);
        let worst = (0..w * h)
            .map(|i| (i32::from(at(&tiled, (i % w) as i32, (i / w) as i32)) - i32::from((whole[i].clamp(0.0, 1.0) * 255.0).round() as u8)).abs())
            .max();
        assert!(worst.is_some_and(|d| d <= 1), "{p:?}: tiles differ from one buffer by {worst:?}");
    }
}

/// Done when 6: Quick Selection's Enhance Edge and Remove Background refine with Smart Radius
/// and keep today's result (digests of the whole mask, recorded before #31854).
#[test]
fn enhance_edge_and_remove_background_settings_keep_their_results() {
    let enhance = RefineParams { radius: 4.0, smart_radius: true, smooth: 10.0, feather: 0.0, contrast: 25.0, shift_edge: 0.0 };
    let remove_background = RefineParams { radius: 2.0, smart_radius: true, smooth: 10.0, feather: 0.5, contrast: 10.0, shift_edge: 0.0 };
    assert_eq!(digest(&refined(&enhance)), ENHANCE_DIGEST);
    assert_eq!(digest(&refined(&remove_background)), REMOVE_BACKGROUND_DIGEST);
}

const ENHANCE_DIGEST: u64 = 0x060e_8f67_6b68_6095;
const REMOVE_BACKGROUND_DIGEST: u64 = 0xe109_4133_05a5_88f1;
