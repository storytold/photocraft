//! Filter › Clear Haze: the strength follows `amount`, and a smart filter re-renders what the
//! pixel-layer run writes.

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use super::CLEAR_HAZE;
use crate::Session;

const W: i32 = 96;
const H: i32 = 64;

/// A scene of dark, saturated blocks behind a uniform light veil: I = J·t + A·(1 − t), the
/// haze model the filter inverts, with transmission t = 0.5 and a pale grey airlight A.
fn hazy() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Scene"})).unwrap();
    s.edit("paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let (t, air) = (0.5, 0.9);
        let mut data = Vec::with_capacity((W * H * 4) as usize);
        for y in 0..H {
            for x in 0..W {
                let scene = match (x / 16 + y / 16) % 3 {
                    0 => [0.05, 0.25, 0.10],
                    1 => [0.40, 0.08, 0.05],
                    _ => [0.10, 0.12, 0.45],
                };
                data.extend(scene.map(|c| c * t + air * (1.0 - t)));
                data.push(1.0);
            }
        }
        surface.write_region(Rect::new(0, 0, W, H), &data);
        Ok(())
    })
    .unwrap();
    s
}

fn active_surface(s: &Session) -> Surface {
    let d = s.active().unwrap();
    let layer = d.doc.layer(d.active_layer.unwrap()).unwrap();
    match &layer.content {
        LayerContent::Smart(sm) => sm.cache.clone().unwrap(),
        _ => layer.surface().unwrap().clone(),
    }
}

fn pixels(surface: &Surface) -> Vec<[f32; 4]> {
    let mut v = vec![[0.0; 4]; (W * H) as usize];
    surface.read_rgba_into(Rect::new(0, 0, W, H), &mut v);
    v
}

/// Mean of each pixel's darkest channel: haze lifts it, so clearing haze lowers it.
fn dark_channel_mean(px: &[[f32; 4]]) -> f32 {
    px.iter().map(|p| p[0].min(p[1]).min(p[2])).sum::<f32>() / px.len() as f32
}

/// Standard deviation of luma: haze flattens it, so clearing haze raises it.
fn contrast(px: &[[f32; 4]]) -> f32 {
    let luma: Vec<f32> = px.iter().map(|p| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]).collect();
    let mean = luma.iter().sum::<f32>() / luma.len() as f32;
    (luma.iter().map(|l| (l - mean).powi(2)).sum::<f32>() / luma.len() as f32).sqrt()
}

fn max_difference(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).flat_map(|(p, q)| (0..3).map(move |c| (p[c] - q[c]).abs())).fold(0.0, f32::max)
}

fn removed_at(amount: u32) -> Vec<[f32; 4]> {
    let mut s = hazy();
    let result = s.execute(CLEAR_HAZE, json!({"amount": amount})).unwrap();
    assert_eq!(result["method"], "builtin");
    pixels(&active_surface(&s))
}

#[test]
fn amount_zero_leaves_the_layer_unchanged() {
    let before = pixels(&active_surface(&hazy()));
    assert_eq!(removed_at(0), before);
}

#[test]
fn a_higher_amount_clears_more_haze() {
    let before = pixels(&active_surface(&hazy()));
    let (some, full) = (removed_at(30), removed_at(100));
    assert!(dark_channel_mean(&some) < dark_channel_mean(&before), "amount 30 lowers the dark channel");
    assert!(dark_channel_mean(&full) < dark_channel_mean(&some), "amount 100 lowers it further");
    assert!(contrast(&some) > contrast(&before), "amount 30 raises contrast");
    assert!(contrast(&full) > contrast(&some), "amount 100 raises it further");
}

#[test]
fn a_smart_object_re_renders_what_the_pixel_layer_gets_at_the_same_amount() {
    let on_pixels = removed_at(40);
    let mut s = hazy();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(CLEAR_HAZE, json!({"amount": 40})).unwrap();
    let on_smart = pixels(&active_surface(&s));
    // One 8-bit level of rounding between the two paths.
    assert!(max_difference(&on_smart, &on_pixels) <= 1.5 / 255.0, "the smart filter renders amount 40");
    assert!(max_difference(&on_pixels, &removed_at(70)) > 1.5 / 255.0, "amount 40 differs from the default");
}
