//! #26049: Localized Color Clusters in Image > Adjustments > Replace Color changes how colours match, not where. A
//! matching patch far from the click changes as much as the clicked one, `range` from an old recording is accepted and
//! ignored, and the weights of a gray sample follow the reference application's measurements.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const REPLACE_COLOR: &str = "image.adjustments.replaceColor";

fn pixel(s: &Session, x: i32, y: i32) -> [f32; 4] {
    s.active().unwrap().doc.layers[0].surface().unwrap().rgba(x, y)
}

/// A white 8-bit RGB document `w` × `h` with the rectangles of `cells` filled with their 8-bit colours.
fn document(w: u32, h: u32, cells: &[(Rect, [u8; 3])]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "mode": "rgb", "depth": 8, "background": "#ffffff"})).unwrap();
    s.edit("paint cells", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        for (rect, rgb) in cells {
            surf.fill_rect(*rect, &[f32::from(rgb[0]) / 255.0, f32::from(rgb[1]) / 255.0, f32::from(rgb[2]) / 255.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// How far Lightness -100 took the pixel at (`x`, `y`) to black: 1 - out/in on the brightest channel, the selection
/// weight the reference application's measurements read.
fn weight(before: [f32; 4], after: [f32; 4]) -> f32 {
    let brightest = (0..3).max_by(|&a, &b| before[a].total_cmp(&before[b])).unwrap_or(0);
    1.0 - after[brightest] / before[brightest]
}

/// The three patches: red squares near the left edge, in the middle and near the right edge of a wide white document.
const PATCHES: [i32; 3] = [10, 480, 950];

fn three_patches() -> Session {
    let cells: Vec<(Rect, [u8; 3])> = PATCHES.iter().map(|&x| (Rect::new(x, 80, x + 40, 120), [255, 0, 0])).collect();
    document(1000, 200, &cells)
}

/// The patches' centres after one click on the left patch with Localized Color Clusters on, Lightness -100, and
/// `range` when given.
fn after_one_click(range: Option<u32>) -> Vec<[f32; 4]> {
    let mut s = three_patches();
    let mut p = json!({"localized": true, "color": "#ff0000", "points": [[30, 100]], "fuzziness": 40, "lightness": -100});
    if let Some(range) = range {
        p["range"] = json!(range);
    }
    s.execute(REPLACE_COLOR, p).unwrap();
    assert_eq!(pixel(&s, 500, 20), [1.0, 1.0, 1.0, 1.0], "white is not red: it stays");
    PATCHES.iter().map(|&x| pixel(&s, x + 20, 100)).collect()
}

#[test]
fn the_three_patches_change_alike_whatever_their_distance_from_the_click() {
    let patches = after_one_click(Some(100));
    assert!(patches[0][0] < 0.1, "the clicked patch goes dark: {:?}", patches[0]);
    assert!(patches.iter().all(|p| *p == patches[0]), "the far patches change as the clicked one does: {patches:?}");
}

#[test]
fn range_from_an_old_recording_is_accepted_and_ignored() {
    let without = after_one_click(None);
    for range in [10, 100] {
        assert_eq!(after_one_click(Some(range)), without, "Range {range} makes no difference");
    }
    // Range 10 left the two far patches red before.
    assert!(without[2][0] < 0.1, "the far patch changes at Range 10 too");
}

/// The cells of the weight measurements, 8 px wide in one row: the gray sample, then the measured colours, then red.
const GRAY: [u8; 3] = [128, 128, 128];
const CELLS: [[u8; 3]; 7] = [GRAY, [120, 128, 140], [150, 120, 120], [192, 192, 192], [64, 64, 64], [255, 255, 255], [255, 0, 0]];

fn cell_x(rgb: [u8; 3]) -> i32 {
    8 * CELLS.iter().position(|c| *c == rgb).unwrap() as i32 + 4
}

/// The weight of every cell with Localized Color Clusters on, the sample `sample` clicked on its own cell, at
/// `fuzziness`.
fn weights(sample: [u8; 3], fuzziness: u32, localized: bool) -> Vec<([u8; 3], f32)> {
    let cells: Vec<(Rect, [u8; 3])> = CELLS.iter().enumerate().map(|(i, c)| (Rect::new(8 * i as i32, 0, 8 * i as i32 + 8, 8), *c)).collect();
    let mut s = document(8 * CELLS.len() as u32, 8, &cells);
    let before: Vec<[f32; 4]> = CELLS.iter().map(|c| pixel(&s, cell_x(*c), 4)).collect();
    let hex = format!("#{:02x}{:02x}{:02x}", sample[0], sample[1], sample[2]);
    let p: Value = json!({"localized": localized, "color": hex, "points": [[cell_x(sample), 4]], "fuzziness": fuzziness, "lightness": -100});
    s.execute(REPLACE_COLOR, p).unwrap();
    CELLS.iter().zip(before).map(|(c, b)| (*c, weight(b, pixel(&s, cell_x(*c), 4)))).collect()
}

fn weight_of(list: &[([u8; 3], f32)], rgb: [u8; 3]) -> f32 {
    list.iter().find(|(c, _)| *c == rgb).map(|(_, w)| *w).unwrap()
}

#[test]
fn gray_sample_weights_follow_the_reference() {
    // (fuzziness, colour, the reference application's weight)
    let measured: [(u32, [u8; 3], f32); 5] =
        [(40, [120, 128, 140], 0.52), (40, [150, 120, 120], 0.11), (80, [192, 192, 192], 0.31), (80, [64, 64, 64], 0.23), (160, [255, 255, 255], 0.33)];
    for (fuzziness, rgb, reference) in measured {
        let got = weight_of(&weights(GRAY, fuzziness, true), rgb);
        assert!((got - reference).abs() <= 0.05, "{rgb:?} at Fuzziness {fuzziness}: {got} (reference {reference})");
        // With Localized Color Clusters off the reference application takes 0.34 of (120,128,140) at Fuzziness 40:
        // within 0.05 of 0.52 is above that.
    }
}

#[test]
fn a_red_sample_takes_its_own_cell_and_nothing_else() {
    let list = weights([255, 0, 0], 40, true);
    assert!(weight_of(&list, [255, 0, 0]) > 0.93, "{list:?}");
    for (rgb, w) in list.iter().filter(|(c, _)| *c != [255, 0, 0]) {
        assert!(w.abs() < 1e-6, "{rgb:?} is left alone: {w}");
    }
}

/// Several samples have no distance fade either (not measured: they keep their colour match).
#[test]
fn several_samples_with_localized_clusters_change_a_far_patch_too() {
    let mut s = three_patches();
    let p = json!({"localized": true, "range": 1, "points": [[30, 100], [32, 100]], "fuzziness": 40, "lightness": -100});
    s.execute(REPLACE_COLOR, p).unwrap();
    let (near, far) = (pixel(&s, 30, 100), pixel(&s, 970, 100));
    assert!(near[0] < 0.5, "near the samples: {near:?}");
    assert_eq!(far, near, "far from them: the same change");
}
