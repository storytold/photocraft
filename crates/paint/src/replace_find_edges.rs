//! Color Replacement with Limits on Find Edges and Anti-alias on (#33286): the replacement fades
//! with the colour distance, and every sharp step it has to cross weakens what lies past it by the
//! step's height. Large steps inside the Tolerance stop it, small ones weaken it.

use std::collections::BinaryHeap;

/// Changes of a channel up to this height are grain or the rounding of a ramp, not an edge. Fitted to three
/// drags over a grainy picture: at 4 levels far less is replaced than in the reference, at 6 more.
const GRAIN: f32 = 5.01 / 255.0;

/// Colours this close to the sample are replaced fully: a tenth of the Tolerance, at most 8 levels.
/// Fitted to the reference's single clicks at Tolerance 30.
fn full_strength_distance(tol: f32) -> f32 {
    (tol / 10.0).min(8.0 / 255.0)
}

/// The strength for a colour `d` away from the sampled one: linear from full to none at `tol`.
pub(super) fn strength(d: f32, tol: f32) -> f32 {
    let full = full_strength_distance(tol);
    if d > tol {
        0.0
    } else if d <= full {
        1.0
    } else {
        (1.0 - (d - full) / (tol - full)).max(0.0)
    }
}

/// How much sharper the colour changes `from` one pixel `to` the next than over the pair of pixels
/// `slope` beside them: the largest rise plus the largest drop of the channels. An even ramp gives
/// 0, a step off a flat area its whole height.
fn step_height(slope: Option<([f32; 4], [f32; 4])>, from: [f32; 4], to: [f32; 4]) -> f32 {
    // A transparent or missing pixel says nothing about a ramp.
    let (a, b) = slope.filter(|(a, b)| a[3] > 0.0 && b[3] > 0.0).unwrap_or((from, from));
    let (mut rise, mut drop) = (0.0f32, 0.0f32);
    for c in 0..3 {
        let (before, ahead) = (b[c] - a[c], to[c] - from[c]);
        let same_way = before * ahead > 0.0;
        let extra = if same_way { (ahead.abs() - before.abs()).max(0.0) } else { ahead.abs() };
        if extra > GRAIN {
            if ahead > 0.0 {
                rise = rise.max(extra);
            } else {
                drop = drop.max(extra);
            }
        }
    }
    rise + drop
}

/// Limits `weight` (each pixel's own [`strength`], in rows of `w`) to what gets there from the
/// pixel `start`: at most the strength of the pixels on the best way, less what the steps on it
/// cost. `px` holds the colours before the stroke.
pub(super) fn limit_by_edges(weight: &mut [f32], px: &[[f32; 4]], w: usize, start: usize, tol: f32) {
    let h = weight.len() / w;
    let range = tol - full_strength_distance(tol);
    let mut limited = vec![0.0f32; weight.len()];
    // The strength left to pass on from each pixel, strongest first. Strengths are never negative,
    // so their bit patterns sort like their values. Pixels as strong as the one being visited go on
    // a plain stack: in an even area that is nearly every pixel, so the heap stays small.
    let mut left = vec![0.0f32; weight.len()];
    let mut done = vec![false; weight.len()];
    let mut heap = BinaryHeap::new();
    let mut stack = Vec::new();
    if weight[start] > 0.0 {
        // The pixel under the pointer is no barrier itself, also when it only partly matches a swatch.
        limited[start] = weight[start];
        left[start] = 1.0;
        heap.push((1.0f32.to_bits(), start));
    }
    while let Some((_, i)) = heap.pop() {
        stack.push(i);
        while let Some(i) = stack.pop() {
            if std::mem::replace(&mut done[i], true) {
                continue;
            }
            let (x, y) = (i % w, i / w);
            // Each neighbour, with the slope to compare the step with: from two pixels back to one
            // pixel back, so that both halves of an edge softened over one pixel count; at the border
            // of the dab the slope past the neighbour.
            let slope = |back: usize, ahead: usize, stride: usize, forward: bool| {
                let at = |n: usize, forward: bool| if forward { i + n * stride } else { i - n * stride };
                if back >= 2 {
                    Some((px[at(2, !forward)], px[at(1, !forward)]))
                } else if ahead >= 2 {
                    Some((px[at(1, forward)], px[at(2, forward)]))
                } else {
                    None
                }
            };
            let (right, below) = (w - 1 - x, h - 1 - y);
            let around = [
                (x > 0).then(|| (i - 1, slope(right, x, 1, false))),
                (right > 0).then(|| (i + 1, slope(x, right, 1, true))),
                (y > 0).then(|| (i - w, slope(below, y, w, false))),
                (below > 0).then(|| (i + w, slope(y, below, w, true))),
            ];
            for (j, slope) in around.into_iter().flatten() {
                let reached = left[i].min(weight[j]);
                if reached <= 0.0 {
                    continue;
                }
                // The step itself weakens only what lies past it: the first pixel after an edge is
                // still replaced, as the reference does.
                limited[j] = limited[j].max(reached);
                if done[j] {
                    continue;
                }
                let step = step_height(slope, px[i], px[j]);
                let rest = if step > 0.0 { reached - step / range } else { reached };
                if rest > left[j] {
                    left[j] = rest;
                    if rest >= left[i] {
                        stack.push(j);
                    } else {
                        heap.push((rest.to_bits(), j));
                    }
                }
            }
        }
    }
    weight.copy_from_slice(&limited);
}

#[cfg(test)]
#[path = "replace_find_edges_tests.rs"]
mod tests;
