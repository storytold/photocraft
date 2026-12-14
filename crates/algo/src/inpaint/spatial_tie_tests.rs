//! Independent exhaustive oracle for the opt-in, exact-score spatial order.
use super::{onion_peel, preferred_source, source_rank};
use crate::inpaint::CompleteParams;
use crate::inpaint::common::{Bounds, Px};
use crate::inpaint::sources::valid_sources;
use photocraft_raster::Interrupt;

/// Deliberately plain, exhaustive ring fill, with an independent wide-integer distance key.
fn nearest_plain(w: usize, h: usize, ch: usize, r: i32, mut img: Vec<f32>, px: &[Px], sources: &[(i32, i32)]) -> Option<Vec<f32>> {
    let mut known: Vec<bool> = px.iter().map(|p| matches!(p, Px::Known | Px::Source)).collect();
    loop {
        let front: Vec<usize> = (0..w * h)
            .filter(|&i| {
                if known[i] || px[i] != Px::Hole {
                    return false;
                }
                let (x, y) = ((i % w) as i32, (i / w) as i32);
                (-1..=1).any(|dy| {
                    (-1..=1).any(|dx| {
                        let (nx, ny) = (x + dx, y + dy);
                        nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h && known[ny as usize * w + nx as usize]
                    })
                })
            })
            .collect();
        if front.is_empty() {
            return Some(img);
        }
        let mut values = Vec::new();
        for &i in &front {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            let mut best = (f32::INFINITY, u128::MAX, usize::MAX);
            for (j, &(sx, sy)) in sources.iter().enumerate() {
                let (mut error, mut count) = (0.0f32, 0usize);
                for dy in -r..=r {
                    for dx in -r..=r {
                        let (tx, ty) = (x + dx, y + dy);
                        if tx < 0 || ty < 0 || tx as usize >= w || ty as usize >= h || !known[ty as usize * w + tx as usize] {
                            continue;
                        }
                        let (target, source) = ((ty as usize * w + tx as usize) * ch, ((sy + dy) as usize * w + (sx + dx) as usize) * ch);
                        for c in 0..ch {
                            let d = img[target + c] - img[source + c];
                            error += d * d;
                        }
                        count += 1;
                    }
                }
                if count == 0 {
                    continue;
                }
                let score = error / count as f32;
                let (dx, dy) = (i128::from(x) - i128::from(sx), i128::from(y) - i128::from(sy));
                let distance = (dx * dx + dy * dy) as u128;
                if score < best.0 || (score == best.0 && (distance, j) < (best.1, best.2)) {
                    best = (score, distance, j);
                }
            }
            let &(sx, sy) = sources.get(best.2)?;
            let start = (sy as usize * w + sx as usize) * ch;
            values.push(img.get(start..start + ch)?.to_vec());
        }
        for (&i, value) in front.iter().zip(values) {
            img[i * ch..(i + 1) * ch].copy_from_slice(&value);
            known[i] = true;
        }
    }
}

fn edge(w: usize, h: usize, ch: usize, mirror: bool) -> (Vec<f32>, Vec<Px>) {
    let mut img = Vec::new();
    let mut px = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let hole = (w / 2 - 3..w / 2 + 3).contains(&x) && (5..h - 5).contains(&y);
            let left = if mirror { x >= w / 2 } else { x < w / 2 };
            px.push(if hole { Px::Hole } else { Px::Source });
            for c in 0..ch {
                img.push(if hole {
                    0.5
                } else if c == 3 {
                    1.0
                } else if left {
                    0.125
                } else {
                    0.875
                });
            }
        }
    }
    (img, px)
}

#[test]
fn optimized_spatial_ties_match_an_independent_exhaustive_oracle() {
    let (w, h, r) = (24, 20, 1);
    for ch in [1, 3, 4, 5] {
        for reverse in [false, true] {
            let (img, px) = edge(w, h, ch, false);
            let valid = valid_sources(w, h, r, &px, &Interrupt::NONE).unwrap();
            let mut sources: Vec<_> = (0..w * h).filter(|&i| valid[i]).map(|i| ((i % w) as i32, (i / w) as i32)).collect();
            if reverse {
                sources.reverse();
            }
            let expected = nearest_plain(w, h, ch, r as i32, img.clone(), &px, &sources).unwrap();
            let mut actual = img.clone();
            onion_peel(w, h, ch, r as i32, &mut actual, &px, Bounds { x0: 0, y0: 0, x1: w, y1: h }, &sources, true, &Interrupt::NONE).unwrap();
            assert_eq!(actual, expected, "{ch} channels, reverse={reverse}");
            for (i, role) in px.iter().enumerate() {
                if *role != Px::Hole {
                    assert_eq!(actual[i * ch..(i + 1) * ch], img[i * ch..(i + 1) * ch]);
                }
            }
        }
    }
}

#[test]
fn equal_score_spatial_fill_keeps_both_sides_of_a_mirrored_edge() {
    let (w, h, ch) = (24, 20, 3);
    let mut results = Vec::new();
    for mirror in [false, true] {
        let (mut img, px) = edge(w, h, ch, mirror);
        let valid = valid_sources(w, h, 1, &px, &Interrupt::NONE).unwrap();
        let sources: Vec<_> = (0..w * h).filter(|&i| valid[i]).map(|i| ((i % w) as i32, (i / w) as i32)).collect();
        onion_peel(w, h, ch, 1, &mut img, &px, Bounds { x0: 0, y0: 0, x1: w, y1: h }, &sources, true, &Interrupt::NONE).unwrap();
        for y in 5..h - 5 {
            for x in w / 2 - 3..w / 2 + 3 {
                let left = if mirror { x >= w / 2 } else { x < w / 2 };
                assert_eq!(img[(y * w + x) * ch], if left { 0.125 } else { 0.875 }, "{x},{y}, mirror={mirror}");
            }
        }
        results.push(img);
    }
    for y in 0..h {
        for x in 0..w {
            assert_eq!(results[0][(y * w + x) * ch], results[1][(y * w + w - 1 - x) * ch]);
        }
    }
}

#[test]
fn lower_patch_error_always_beats_a_nearer_source() {
    let (w, h) = (17, 11);
    let mut img = vec![0.0; w * h];
    let mut px = vec![Px::Source; w * h];
    let target = 5 * w + 8;
    px[target] = Px::Hole;
    img[target] = 0.5;
    for y in 1..=3 {
        for x in 7..=9 {
            img[y * w + x] = 0.1;
        }
    }
    img[2 * w + 8] = 0.2;
    img[2 * w + 2] = 0.8;
    for sources in [[(8, 2), (2, 2)], [(2, 2), (8, 2)]] {
        let mut actual = img.clone();
        onion_peel(w, h, 1, 1, &mut actual, &px, Bounds { x0: 8, y0: 5, x1: 9, y1: 6 }, &sources, true, &Interrupt::NONE).unwrap();
        assert_eq!(actual[target], 0.8, "strictly better distant context beats the nearer mismatch");
    }
}

#[test]
fn spatial_ties_are_default_off_and_last_ties_keep_legacy_source_order() {
    assert!(!CompleteParams::default().spatial_ties);
    let sources = [(-2, 0), (2, 0)];
    assert!(preferred_source((0, 0), &sources, 0, 1, true));
    assert!(!preferred_source((0, 0), &sources, 1, 0, true));
    assert!(preferred_source((100, 0), &sources, 0, 1, false));
    assert_eq!(source_rank((i32::MIN, i32::MIN), &[(i32::MAX, i32::MAX)], 0).0, u64::MAX);
    let bound = i32::MAX as u64;
    assert_eq!(source_rank((0, 0), &[(i32::MAX, i32::MAX)], 0).0, 2 * bound * bound);
}
