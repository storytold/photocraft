//! Reduce Lens Flare: a ghost inside the selection fades, the texture under it stays, and
//! nothing far outside the selection changes.

use super::*;

const W: usize = 160;
const H: usize = 120;
/// The ghost: a soft disc of added light, and the selection drawn around it.
const GHOST: (f32, f32, f32) = (80.0, 60.0, 16.0);
const SEL: f32 = 22.0;

fn dist(x: usize, y: usize) -> f32 {
    ((x as f32 - GHOST.0).powi(2) + (y as f32 - GHOST.1).powi(2)).sqrt()
}

/// A mid-blue sky with a fine 2-px checker texture (linear light), plus a greenish ghost.
fn scene(ghost: bool) -> Vec<[f32; 3]> {
    let mut px = Vec::with_capacity(W * H);
    for y in 0..H {
        for x in 0..W {
            let t = if (x / 2 + y / 2) % 2 == 0 { 0.02 } else { -0.02 };
            let sky = [0.10 + t, 0.20 + t, 0.45 + t];
            let g = if ghost { (1.0 - (dist(x, y) / GHOST.2).powi(2)).max(0.0) * 0.25 } else { 0.0 };
            px.push([sky[0] + 0.6 * g, sky[1] + g, sky[2] + 0.5 * g]);
        }
    }
    px
}

fn encoded(lin: &[[f32; 3]]) -> Vec<[f32; 4]> {
    lin.iter().map(|p| [linear_to_srgb(p[0]), linear_to_srgb(p[1]), linear_to_srgb(p[2]), 1.0]).collect()
}

fn selection() -> Vec<f32> {
    (0..W * H).map(|i| if dist(i % W, i / W) <= SEL { 1.0 } else { 0.0 }).collect()
}

fn diag() -> f32 {
    ((W * W + H * H) as f32).sqrt()
}

/// Mean distance from the clean sky inside the ghost, in linear light.
fn ghost_error(px: &[[f32; 4]], clean: &[[f32; 3]]) -> f32 {
    let inside: Vec<usize> = (0..W * H).filter(|&i| dist(i % W, i / W) <= GHOST.2).collect();
    inside.iter().map(|&i| (0..3).map(|c| (srgb_to_linear(px[i][c]) - clean[i][c]).abs()).sum::<f32>()).sum::<f32>() / inside.len() as f32
}

/// The checker's contrast inside the ghost: the mean difference between neighbouring 2-px cells.
fn texture(px: &[[f32; 4]]) -> f32 {
    let inside: Vec<usize> = (0..W * H).filter(|&i| dist(i % W, i / W) <= GHOST.2 - 2.0).collect();
    inside.iter().map(|&i| (srgb_to_linear(px[i][1]) - srgb_to_linear(px[i + 2][1])).abs()).sum::<f32>() / inside.len() as f32
}

#[test]
fn a_selected_ghost_fades_and_keeps_its_texture() {
    let clean = scene(false);
    let before = encoded(&scene(true));
    let mut px = before.clone();
    assert!(reduce(&mut px, &selection(), W, H, diag(), 1.0, 0.0));
    let (was, now) = (ghost_error(&before, &clean), ghost_error(&px, &clean));
    assert!(now < was * 0.5, "most of the ghost is gone ({was} → {now})");
    let (detail, kept) = (texture(&before), texture(&px));
    assert!(kept > detail * 0.8, "the texture under the ghost stays ({detail} → {kept})");
}

#[test]
fn a_higher_amount_fades_more() {
    let clean = scene(false);
    let run = |amount| {
        let mut px = encoded(&scene(true));
        reduce(&mut px, &selection(), W, H, diag(), amount, 0.0);
        ghost_error(&px, &clean)
    };
    assert!(run(1.0) < run(0.4), "amount 1 removes more of the ghost than amount 0.4");
}

#[test]
fn far_outside_the_selection_nothing_changes() {
    let before = encoded(&scene(true));
    let mut px = before.clone();
    reduce(&mut px, &selection(), W, H, diag(), 1.0, 0.0);
    let feather = FEATHER * diag() * 3.0;
    for (i, (p, q)) in px.iter().zip(&before).enumerate() {
        if dist(i % W, i / W) > SEL + feather {
            assert_eq!(p, q, "pixel {i} is outside the selection and its feather");
        }
    }
}

#[test]
fn transparent_pixels_beside_the_selection_do_not_darken_it() {
    let clean = scene(false);
    let mut before = encoded(&scene(true));
    // The left half is transparent black, up to the selection's edge.
    for (i, p) in before.iter_mut().enumerate() {
        if (i % W) < 60 && dist(i % W, i / W) > SEL {
            *p = [0.0; 4];
        }
    }
    let mut px = before.clone();
    reduce(&mut px, &selection(), W, H, diag(), 1.0, 0.0);
    let mut opaque = encoded(&scene(true));
    reduce(&mut opaque, &selection(), W, H, diag(), 1.0, 0.0);
    let (alone, beside) = (ghost_error(&opaque, &clean), ghost_error(&px, &clean));
    assert!(beside < alone * 2.0, "the ghost fades towards the sky, not towards the transparent black ({alone} → {beside})");
}

#[test]
fn a_selection_with_nothing_outside_it_changes_nothing() {
    let before = encoded(&scene(true));
    let mut px = before.clone();
    assert!(!reduce(&mut px, &vec![1.0; W * H], W, H, diag(), 1.0, 0.0), "nothing outside the selection is reported");
    assert_eq!(px, before);
}

#[test]
fn a_faint_layer_without_a_flare_is_not_darkened() {
    let mut px = vec![[0.5, 0.5, 0.5, 0.4]; W * H];
    let before = px.clone();
    reduce(&mut px, &selection(), W, H, diag(), 1.0, 0.0);
    let far = px.iter().zip(&before).map(|(p, q)| (p[0] - q[0]).abs()).fold(0.0, f32::max);
    assert!(far < 2e-3, "an even layer at 40 % opacity stays as it was ({far})");
}

#[test]
fn a_ghost_on_a_faint_layer_fades_as_on_a_solid_one() {
    let clean = scene(false);
    let run = |opacity: f32| {
        let mut px = encoded(&scene(true));
        px.iter_mut().for_each(|p| p[3] = opacity);
        assert!(reduce(&mut px, &selection(), W, H, diag(), 1.0, 0.0));
        ghost_error(&px, &clean)
    };
    let (solid, faint) = (run(1.0), run(0.4));
    assert!((solid - faint).abs() < 1e-3, "the same ghost is left at 40 % opacity ({solid}, {faint})");
}

#[test]
fn colour_hidden_under_transparent_pixels_does_not_change_the_result() {
    // A transparent strip beside and inside the selection; only the colour stored under it differs.
    let hides = |i: usize| (56..66).contains(&(i % W));
    let run = |hidden: f32| {
        let mut px = encoded(&scene(true));
        for (i, p) in px.iter_mut().enumerate() {
            if hides(i) {
                *p = [hidden, hidden, hidden, 0.0];
            }
        }
        assert!(reduce(&mut px, &selection(), W, H, diag(), 1.0, 0.0));
        px.into_iter().enumerate().filter(|(i, _)| !hides(*i)).map(|(_, p)| p).collect::<Vec<_>>()
    };
    assert_eq!(run(0.0), run(1.0));
}

#[test]
fn a_small_image_keeps_the_texture_under_a_ghost() {
    // As part of an image 100 pixels across, where the glow's share of the diagonal is no blur.
    let before = encoded(&scene(true));
    let mut px = before.clone();
    assert!(reduce(&mut px, &selection(), W, H, 100.0, 1.0, 0.0));
    let (detail, kept) = (texture(&before), texture(&px));
    assert!(kept > detail * 0.7, "the texture under the ghost stays ({detail} → {kept})");
}

#[test]
fn a_negative_value_in_linear_light_stays() {
    // A 32-bit colour outside the gamut: red is below zero, in and beside the ghost.
    let mut px: Vec<[f32; 4]> = scene(true).iter().map(|p| [-0.05, p[1], p[2], 1.0]).collect();
    let before = px.clone();
    assert!(reduce(&mut px, &selection(), W, H, diag(), 1.0, 1.0));
    assert!(px.iter().all(|p| p[0] == -0.05), "red had no flare to remove");
    assert!(px.iter().zip(&before).any(|(p, q)| p[1] < q[1] - 0.05), "the ghost in green still fades");
}

#[test]
fn the_same_light_gives_the_same_result_in_every_transfer_curve() {
    let lin = scene(true);
    let run = |gamma: f32, encode: fn(f32) -> f32, decode: fn(f32) -> f32| {
        let mut px: Vec<[f32; 4]> = lin.iter().map(|p| [encode(p[0]), encode(p[1]), encode(p[2]), 1.0]).collect();
        assert!(reduce(&mut px, &selection(), W, H, diag(), 1.0, gamma), "gamma {gamma}");
        px.into_iter().flat_map(|p| [decode(p[0]), decode(p[1]), decode(p[2])]).collect::<Vec<_>>()
    };
    let srgb = run(0.0, linear_to_srgb, srgb_to_linear);
    for other in [run(1.0, |v| v, |v| v), run(1.8, |v| v.powf(1.0 / 1.8), |v| v.powf(1.8))] {
        let far = srgb.iter().zip(&other).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(far < 2e-3, "{far}");
    }
}
