//! Filter › Clear Haze: the same pixels as RAW Develop's Dehaze, and a smart filter re-renders what
//! the pixel-layer run writes.

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use super::CLEAR_HAZE;
use crate::Session;
use crate::lens_cmds::RAW;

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

fn max_difference(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).flat_map(|(p, q)| (0..3).map(move |c| (p[c] - q[c]).abs())).fold(0.0, f32::max)
}

fn cleared_at(amount: u32) -> Vec<[f32; 4]> {
    let mut s = hazy();
    s.execute(CLEAR_HAZE, json!({"amount": amount})).unwrap();
    pixels(&active_surface(&s))
}

#[test]
fn it_gives_what_raw_develops_dehaze_gives_at_the_same_amount() {
    let before = pixels(&active_surface(&hazy()));
    for amount in [30, 100] {
        let mut s = hazy();
        s.execute(RAW, json!({"dehaze": amount})).unwrap();
        let raw = pixels(&active_surface(&s));
        assert!(max_difference(&raw, &before) > 0.1, "Dehaze {amount} changes the scene");
        assert_eq!(cleared_at(amount), raw, "amount {amount}");
    }
}

#[test]
fn a_smart_object_re_renders_what_the_pixel_layer_gets_at_the_same_amount() {
    let on_pixels = cleared_at(40);
    let mut s = hazy();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(CLEAR_HAZE, json!({"amount": 40})).unwrap();
    let on_smart = pixels(&active_surface(&s));
    // One 8-bit level of rounding between the two paths.
    assert!(max_difference(&on_smart, &on_pixels) <= 1.5 / 255.0, "the smart filter renders amount 40");
    assert!(max_difference(&on_pixels, &cleared_at(70)) > 1.5 / 255.0, "amount 40 differs from the default");
}

/// A smart object whose source is missing filters its cached pixels, and passes the selection here
/// instead of keeping it as a filter mask.
#[test]
fn a_smart_filter_on_cached_pixels_stays_inside_the_selection() {
    let mut s = hazy();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": W / 2, "height": H})).unwrap();
    let selection = s.active().unwrap().doc.selection.clone().unwrap();
    let surface = active_surface(&s);
    let canvas = Rect::new(0, 0, W, H);
    let params = json!({"amount": 70});
    let render = |sel| pixels(&crate::filters::apply_filter_to_surface(CLEAR_HAZE, &params, &surface, canvas, sel, canvas).unwrap().unwrap());
    let (before, whole, limited) = (pixels(&surface), render(None), render(Some(&selection)));
    for (i, p) in limited.iter().enumerate() {
        let inside = (i as i32) % W < W / 2;
        assert_eq!(*p, if inside { whole[i] } else { before[i] }, "pixel {i}");
    }
    assert!(max_difference(&whole, &before) > 0.1, "the filter changes the scene");
}
