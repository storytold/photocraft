//! A lamp brightens what faces it, and what stands in front of a wall casts a shadow on it away from
//! the lamp. Without a lamp the photo stays as it is. The scene is measured on a reduced photo, as it
//! is for a large one.

use super::*;

const W: usize = 320;
const H: usize = 200;
const PHOTO: (u32, u32) = (W as u32, H as u32);
const AREA: Rect = Rect::new(0, 0, W as i32, H as i32);

fn lamp(x: f32, y: f32) -> Lamp {
    Lamp { x, y, height: 0.6, color: [1.0; 3], power: 1.0, size: 0.05 }
}

fn grey() -> Vec<[f32; 4]> {
    vec![[0.5, 0.5, 0.5, 1.0]; W * H]
}

/// An evenly grey photo of things as near as `depth` says, lit by `lamps` alone.
fn lit(depth: impl Fn(f32, f32) -> f32, lamps: &[Lamp]) -> Vec<[f32; 4]> {
    let (w, h) = (W / 2, H / 2);
    let depth: Vec<f32> = (0..w * h).map(|i| depth((i % w) as f32 * 2.0 + 1.0, (i / w) as f32 * 2.0 + 1.0)).collect();
    let scene = Scene::from_depth(&vec![[0.5, 0.5, 0.5, 1.0]; w * h], &depth, w, h, false).unwrap();
    let mut px = grey();
    scene.light(lamps, 0.0).apply(&mut px, AREA, PHOTO, false);
    px
}

/// The mean brightness of the square of `2 × 6` pixels a side around (`x`, `y`).
fn around(px: &[[f32; 4]], x: usize, y: usize) -> f32 {
    let spots = (y - 6..y + 6).flat_map(|y| (x - 6..x + 6).map(move |x| y * W + x));
    spots.map(|i| px[i][1]).sum::<f32>() / 144.0
}

/// A wall with a ball in front of it.
fn ball(x: f32, y: f32) -> f32 {
    let r2 = ((x - 160.0).powi(2) + (y - 100.0).powi(2)) / 60.0f32.powi(2);
    0.2 + 0.4 * (1.0 - r2).max(0.0).sqrt()
}

/// A wall with a post in front of it.
fn post(x: f32, _: f32) -> f32 {
    if (150.0..170.0).contains(&x) { 0.7 } else { 0.4 }
}

#[test]
fn the_side_of_a_ball_that_faces_the_lamp_is_brighter() {
    let (left, right) = (lit(ball, &[lamp(0.0, 0.5)]), lit(ball, &[lamp(1.0, 0.5)]));
    assert!(around(&left, 125, 100) > around(&left, 195, 100) + 0.1);
    assert!(around(&right, 195, 100) > around(&right, 125, 100) + 0.1);
    let above = lit(ball, &[lamp(0.5, -0.2)]);
    assert!(around(&above, 160, 65) > around(&above, 160, 135) + 0.1);
}

#[test]
fn a_post_casts_a_shadow_on_the_wall_away_from_the_lamp() {
    let lamps = [lamp(0.1, 0.5)];
    let (bare, with_post) = (lit(|_, _| 0.4, &lamps), lit(post, &lamps));
    let change = |x: usize| around(&with_post, x, 100) - around(&bare, x, 100);
    assert!(change(190) < change(130) - 0.1, "beyond the post {} vs before it {}", change(190), change(130));
}

#[test]
fn a_lamp_put_on_a_thing_stands_in_front_of_it_and_no_nearer_than_it_needs_to() {
    let (w, h) = (W / 2, H / 2);
    let depth: Vec<f32> = (0..w * h).map(|i| post((i % w) as f32 * 2.0 + 1.0, 0.0)).collect();
    let scene = Scene::from_depth(&vec![[0.5, 0.5, 0.5, 1.0]; w * h], &depth, w, h, false).unwrap();
    let away = |x: f32| scene.stand(&Lamp { height: scene.height_at(x, 0.5), ..lamp(x, 0.5) })[2];
    let surface = |x: usize| scene.place[h / 2 * w + x][2];
    assert!(away(0.5) < surface(w / 2), "before the post");
    assert!(away(0.2) < surface(w / 5) && away(0.2) > surface(w / 2), "before the wall, behind the post");
    for (x, y) in [(-0.5, 1.5), (f32::NAN, f32::INFINITY)] {
        assert!(scene.height_at(x, y).is_finite());
    }
}

#[test]
fn a_lamp_moved_through_a_post_never_goes_out() {
    // From in front of the post, through it, to halfway to the wall: the wall beside it stays lit.
    let beside = |height: f32| around(&lit(post, &[Lamp { height, ..lamp(0.5, 0.5) }]), 215, 100);
    let front = beside(0.4);
    for step in 0..=15 {
        let height = 0.4 - 0.02 * step as f32;
        assert!(beside(height) > 0.5 * front, "at {height}: {} vs {front}", beside(height));
    }
}

#[test]
fn a_coloured_lamp_stays_coloured_on_dark_things() {
    let dark = [[0.05, 0.05, 0.05, 1.0]; 64 * 40];
    let light = [[0.6, 0.6, 0.6, 1.0]; 64 * 40];
    let photo: Vec<[f32; 4]> = [dark, light].concat();
    let scene = Scene::from_depth(&photo, &vec![0.4; photo.len()], 64, 80, false).unwrap();
    let mut px = photo.clone();
    let red = Lamp { color: [1.0, 0.4, 0.4], power: 2.0, ..lamp(0.5, 0.2) };
    scene.light(&[red], 0.0).apply(&mut px, Rect::new(0, 0, 64, 80), (64, 80), false);
    let p = px[10 * 64 + 32];
    assert!(p[0] > 1.3 * p[1], "{p:?}");
}

#[test]
fn each_lamp_lights_in_its_own_colour() {
    let red = Lamp { color: [1.0, 0.0, 0.0], ..lamp(0.0, 0.5) };
    let blue = Lamp { color: [0.0, 0.0, 1.0], ..lamp(1.0, 0.5) };
    let px = lit(|_, _| 0.4, &[red, blue]);
    let (left, right) = (px[100 * W + 20], px[100 * W + W - 20]);
    assert!(left[0] > left[2] && right[2] > right[0], "{left:?} {right:?}");
}

#[test]
fn the_light_ends_at_the_edges_of_things_in_a_larger_photo() {
    // A dark near post before a light wall: at half size the photo's edge is at a pixel border, and
    // the light on the full photo must not bleed over it.
    let tone = |x: usize| if (150..170).contains(&x) { 0.2 } else { 0.7 };
    let small: Vec<[f32; 4]> = (0..W * H / 4).map(|i| [tone(i % (W / 2) * 2); 3]).map(|[r, g, b]| [r, g, b, 1.0]).collect();
    let depth: Vec<f32> = (0..W * H / 4).map(|i| post((i % (W / 2)) as f32 * 2.0 + 1.0, 0.0)).collect();
    let scene = Scene::from_depth(&small, &depth, W / 2, H / 2, false).unwrap();
    let mut px: Vec<[f32; 4]> = (0..W * H).map(|i| [tone(i % W); 3]).map(|[r, g, b]| [r, g, b, 1.0]).collect();
    scene.light(&[lamp(0.1, 0.5)], 0.2).apply(&mut px, AREA, PHOTO, false);
    let row = &px[100 * W..101 * W];
    let step = |x: usize| (row[x + 1][1] - row[x][1]).abs();
    assert!(step(149) > 4.0 * step(148).max(step(150)), "{} {} {}", step(148), step(149), step(150));
}

#[test]
fn without_a_lamp_the_photo_stays_as_it_is_and_alpha_always_does() {
    let mut px: Vec<[f32; 4]> = (0..W * H).map(|i| [(i % W) as f32 / W as f32, 0.3, (i / W) as f32 / H as f32, (i % 7) as f32 / 6.0]).collect();
    px[5] = [f32::NAN, 0.2, 0.2, 1.0];
    let scene = Scene::from_depth(&px, &vec![0.5; W * H], W, H, false).unwrap();
    let mut out = px.clone();
    scene.light(&[], 1.0).apply(&mut out, AREA, PHOTO, false);
    assert!(out[5][0].is_nan());
    let off = out.iter().zip(&px).enumerate().filter(|(i, _)| *i != 5).flat_map(|(_, (a, b))| (0..4).map(move |c| (a[c] - b[c]).abs())).fold(0.0, f32::max);
    assert!(off < 1e-3, "{off}");
    let mut out = px.clone();
    scene.light(&[lamp(0.5, 0.5)], 0.3).apply(&mut out, AREA, PHOTO, false);
    assert!(out.iter().zip(&px).all(|(a, b)| a[3] == b[3]));
}

#[test]
fn hostile_lamps_and_depths_stay_finite() {
    let depth: Vec<f32> = (0..16).map(|i| [f32::NAN, f32::INFINITY, -9.0, 9.0][i % 4]).collect();
    let scene = Scene::from_depth(&[[0.0; 4]; 16], &depth, 4, 4, false).unwrap();
    for (x, y, height, size, power) in [(1e9, -1e9, 1e9, 1e9, 1e9), (0.5, 0.5, -5.0, 0.0, 1.0), (f32::NAN, 0.5, f32::NAN, f32::NAN, f32::NAN)] {
        let mut px = [[0.5f32; 4]; 16];
        scene.light(&[Lamp { x, y, height, color: [1.0; 3], power, size }], 0.3).apply(&mut px, Rect::new(0, 0, 4, 4), (4, 4), false);
        assert!(px.iter().flatten().all(|v| v.is_finite()), "{px:?}");
    }
    assert!(Scene::from_depth(&[[0.0; 4]; 16], &depth, 4, 5, false).is_none());
    assert!(Scene::from_depth(&[[0.0; 4]; 1], &[0.0], 1, 1, false).is_none());
}
