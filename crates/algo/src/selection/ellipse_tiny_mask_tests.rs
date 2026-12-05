//! The verified one-pixel boundary of #18105. The remaining tiny anti-aliased weights and
//! hard-edge shapes are deliberately unchanged until their rasterization rule is understood.

use super::{Rect, ellipse_surface, tests::old_ellipse};

#[test]
fn a_one_pixel_axis_is_empty_in_both_modes() {
    let clip = Rect::new(-512, -512, 512, 512);
    for (x, y) in [(3, 3), (-1, -1), (255, 255)] {
        for length in [1, 2, 3, 4, 8, 200] {
            for (w, h) in [(1, length), (length, 1)] {
                let rect = Rect::from_xywh(x, y, w, h);
                for aa in [false, true] {
                    let mask = ellipse_surface(rect, clip, aa);
                    assert_eq!(mask.tiles().count(), 0, "{rect:?}, aa={aa}: no stored selection");
                    assert!(mask.read_region(rect).iter().all(|v| *v == 0.0), "{rect:?}, aa={aa}");
                }
            }
        }
    }
}

#[test]
fn clipping_a_wider_ellipse_to_one_pixel_does_not_erase_it() {
    let rect = Rect::from_xywh(3, 3, 8, 8);
    for aa in [false, true] {
        for clip in [Rect::new(6, 3, 7, 11), Rect::new(3, 6, 11, 7), Rect::new(6, 6, 7, 7)] {
            let mask = ellipse_surface(rect, clip, aa);
            let legacy = old_ellipse(rect, clip, aa);
            assert_eq!(mask.read_region(clip), legacy.read_region(clip), "{clip:?}, aa={aa}");
            assert!(mask.read_region(clip).iter().any(|v| *v > 0.0), "{clip:?}, aa={aa}");
        }
    }
}

#[test]
fn wider_ellipses_keep_the_previous_coverage() {
    let clip = Rect::new(-16, -16, 300, 300);
    // Includes the unresolved measured tiny masks, every 5–8 px dimension pairing,
    // long narrow shapes, and the existing large-edge fixture's dimensions.
    for (w, h) in (2..=8).flat_map(|w| (2..=8).map(move |h| (w, h))).chain([(2, 200), (200, 2), (200, 150)]) {
        for (x, y) in [(3, 3), (-3, -3), (255, 255)] {
            let rect = Rect::from_xywh(x, y, w, h);
            let area = rect.intersect(&clip);
            for aa in [false, true] {
                let mask = ellipse_surface(rect, clip, aa);
                let legacy = old_ellipse(rect, clip, aa);
                assert_eq!(mask.read_region(area), legacy.read_region(area), "{rect:?}, aa={aa}");
            }
        }
    }
}

#[test]
fn empty_or_inverted_bounds_remain_empty() {
    let clip = Rect::new(0, 0, 16, 16);
    for rect in [Rect::EMPTY, Rect::new(3, 3, 3, 8), Rect::new(3, 3, 8, 3), Rect::new(8, 8, 3, 3), Rect::new(20, 20, 21, 24)] {
        for aa in [false, true] {
            assert_eq!(ellipse_surface(rect, clip, aa).tiles().count(), 0, "{rect:?}, aa={aa}");
        }
    }
}
