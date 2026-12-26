//! Reduce Glare: a veil spread from a bright source is taken back off, the source stays bright, and
//! alpha is never touched.

use super::*;

const W: usize = 160;
const H: usize = 120;
/// The light source: a clipped disc in the top-left corner.
const SUN: (f32, f32, f32) = (24.0, 20.0, 8.0);

fn in_sun(x: usize, y: usize) -> bool {
    let (cx, cy, r) = SUN;
    (x as f32 - cx).powi(2) + (y as f32 - cy).powi(2) <= r * r
}

/// Dark, coloured blocks (linear light) with the sun on top; `veil` adds light that falls off
/// with distance from the sun, as glare does.
fn scene(veil: f32) -> Vec<[f32; 3]> {
    let mut px = Vec::with_capacity(W * H);
    for y in 0..H {
        for x in 0..W {
            if in_sun(x, y) {
                px.push([1.0; 3]);
                continue;
            }
            let block = match (x / 20 + y / 20) % 3 {
                0 => [0.02, 0.10, 0.04],
                1 => [0.15, 0.03, 0.02],
                _ => [0.03, 0.04, 0.18],
            };
            let d = ((x as f32 - SUN.0).powi(2) + (y as f32 - SUN.1).powi(2)).sqrt();
            let glare = veil * 40.0 / (40.0 + d);
            px.push(block.map(|c| (c + glare).min(1.0)));
        }
    }
    px
}

fn encoded(lin: &[[f32; 3]], alpha: f32) -> Vec<[f32; 4]> {
    lin.iter().map(|p| [linear_to_srgb(p[0]), linear_to_srgb(p[1]), linear_to_srgb(p[2]), alpha]).collect()
}

/// Mean distance from the clean scene, in linear light, away from the sun.
fn error(px: &[[f32; 4]], clean: &[[f32; 3]]) -> f32 {
    let mut sum = 0.0;
    let mut n = 0;
    for (i, (p, c)) in px.iter().zip(clean).enumerate() {
        if in_sun(i % W, i / W) {
            continue;
        }
        sum += (0..3).map(|k| (srgb_to_linear(p[k]) - c[k]).abs()).sum::<f32>();
        n += 3;
    }
    sum / n as f32
}

#[test]
fn a_veil_from_the_sun_is_taken_back_off() {
    let clean = scene(0.0);
    let mut px = encoded(&scene(0.15), 1.0);
    let before = error(&px, &clean);
    assert!(reduce(&mut px, W, H, 1.0, 0.0), "the sun is found");
    let after = error(&px, &clean);
    // The veil is fitted under the darkest content, so some of it stays: a quarter must go.
    assert!(after < before * 0.75, "the result is clearly closer to the clean scene ({before} → {after})");
}

#[test]
fn the_sun_and_its_rim_are_kept() {
    let before = encoded(&scene(0.15), 1.0);
    let mut px = before.clone();
    reduce(&mut px, W, H, 1.0, 0.0);
    let at = |x: f32| (SUN.1 as usize) * W + x as usize;
    let centre = px[at(SUN.0)];
    assert!(centre[..3].iter().all(|&v| v > 0.99), "the light source keeps its brightness: {centre:?}");
    // Where the veil is strongest, right next to the sun, the source is put back, so the rim
    // loses less of its light than the scene further out.
    let kept = |i: usize| (0..3).map(|c| srgb_to_linear(px[i][c])).sum::<f32>() / (0..3).map(|c| srgb_to_linear(before[i][c])).sum::<f32>();
    let (rim, out) = (kept(at(SUN.0 + SUN.2 + 2.0)), kept(at(SUN.0 + SUN.2 + 30.0)));
    assert!(rim > out, "the rim keeps more of its light ({rim}) than the scene further out ({out})");
}

#[test]
fn alpha_is_untouched_and_transparent_light_is_not_a_source() {
    // A fully transparent layer holds the sun's colour but shows nothing: no source.
    let mut px = encoded(&scene(0.15), 0.0);
    assert!(!reduce(&mut px, W, H, 1.0, 0.0));
    // Half-transparent: the sun counts, and alpha stays as it was.
    let mut px = encoded(&scene(0.15), 0.5);
    assert!(reduce(&mut px, W, H, 1.0, 0.0));
    assert!(px.iter().all(|p| p[3] == 0.5));
}

#[test]
fn a_small_light_source_keeps_its_brightness() {
    // A lamp in the sun's glow, bright but not clipped, and small next to the fade around it.
    let lamp = |i: usize| (50..55).contains(&(i % W)) && (30..35).contains(&(i / W));
    let mut lin = scene(0.4);
    for (_, p) in lin.iter_mut().enumerate().filter(|(i, _)| lamp(*i)) {
        *p = [0.95; 3];
    }
    let before = encoded(&lin, 1.0);
    let mut px = before.clone();
    assert!(reduce(&mut px, W, H, 1.0, 0.0));
    for i in (0..W * H).filter(|&i| lamp(i)) {
        assert!((px[i][0] - before[i][0]).abs() < 1e-4, "pixel {i}: {} → {}", before[i][0], px[i][0]);
    }
}

#[test]
fn colour_hidden_under_transparent_pixels_does_not_change_the_result() {
    // The right half is transparent; only the colour stored under it differs.
    let run = |hidden: f32| {
        let mut px = encoded(&scene(0.15), 1.0);
        for (i, p) in px.iter_mut().enumerate() {
            if i % W >= W / 2 {
                *p = [hidden, hidden, hidden, 0.0];
            }
        }
        assert!(reduce(&mut px, W, H, 1.0, 0.0));
        px.into_iter().enumerate().filter(|(i, _)| i % W < W / 2).map(|(_, p)| p).collect::<Vec<_>>()
    };
    assert_eq!(run(0.0), run(1.0));
}

#[test]
fn the_same_light_gives_the_same_result_in_every_transfer_curve() {
    let lin = scene(0.15);
    let run = |gamma: f32, encode: fn(f32) -> f32, decode: fn(f32) -> f32| {
        let mut px: Vec<[f32; 4]> = lin.iter().map(|p| [encode(p[0]), encode(p[1]), encode(p[2]), 1.0]).collect();
        assert!(reduce(&mut px, W, H, 1.0, gamma), "gamma {gamma}");
        px.into_iter().flat_map(|p| [decode(p[0]), decode(p[1]), decode(p[2])]).collect::<Vec<_>>()
    };
    let srgb = run(0.0, linear_to_srgb, srgb_to_linear);
    for other in [run(1.0, |v| v, |v| v), run(1.8, |v| v.powf(1.0 / 1.8), |v| v.powf(1.8))] {
        let far = srgb.iter().zip(&other).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(far < 2e-3, "{far}");
    }
}
