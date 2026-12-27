//! Filter › Clear Haze: the same pixels as RAW Develop's Dehaze, and a smart filter re-renders what
//! the pixel-layer run writes.

use photocraft_doc::{LayerContent, SmartSource};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use super::{CLEAR_HAZE, apply_to_surface};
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

/// A smart object whose source is missing filters its cached pixels: inside the selection it gets what
/// the whole layer would, and nothing outside it changes.
#[test]
fn a_smart_object_without_its_source_is_filtered_inside_the_selection() {
    let whole = cleared_at(70);
    let mut s = hazy();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.edit("lose the source", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        sm.source = SmartSource::Linked { path: "missing.psd".into() };
        Ok(())
    })
    .unwrap();
    let before = pixels(&active_surface(&s));
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 16})).unwrap();
    s.execute(CLEAR_HAZE, json!({})).unwrap();
    for (i, p) in pixels(&active_surface(&s)).iter().enumerate() {
        let inside = (i as i32) % W < 16 && (i as i32) / W < 16;
        let expected = if inside { whole[i] } else { before[i] };
        assert!(max_difference(&[*p], &[expected]) <= 1.5 / 255.0, "pixel {i}: {p:?}, not {expected:?}");
    }
    assert!(max_difference(&whole, &before) > 0.1, "the filter changes the scene");
}

#[test]
fn a_smart_filter_covers_the_pixels_outside_the_canvas() {
    let surface = active_surface(&hazy());
    let out = apply_to_surface(CLEAR_HAZE, &json!({"amount": 70}), &surface, Rect::new(0, 0, 16, 16)).unwrap().unwrap();
    assert_eq!(pixels(&out), cleared_at(70));
}

#[test]
fn a_smart_filter_on_too_large_a_canvas_is_an_error_unless_it_changes_nothing() {
    let surface = active_surface(&hazy());
    let render = |amount| apply_to_surface(CLEAR_HAZE, &json!({"amount": amount}), &surface, Rect::new(0, 0, 20_001, 20_000));
    let error = render(70).unwrap_err();
    assert!(error.to_string().contains("too large"), "{error}");
    assert_eq!(pixels(&render(0).unwrap().unwrap()), pixels(&surface));
}

#[test]
fn a_smart_filter_keeps_the_colour_under_transparent_pixels_outside_the_selection() {
    let mut s = hazy();
    let hidden = Rect::new(W - 8, H - 8, W, H);
    s.edit("clear", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.write_region(hidden, &[1.0, 0.0, 0.0, 0.0].repeat(64));
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": W / 2, "height": H})).unwrap();
    let selection = s.active().unwrap().doc.selection.clone().unwrap();
    let (surface, canvas) = (active_surface(&s), Rect::new(0, 0, W, H));
    let out = crate::filters::apply_filter_to_surface(CLEAR_HAZE, &json!({"amount": 100}), &surface, canvas, Some(&selection), canvas).unwrap().unwrap();
    assert_eq!(out.read_region(hidden), surface.read_region(hidden));
}

/// The menu offers to rasterize a type layer when the refusal names it, so in a CMYK document the
/// refusal is about the mode.
#[test]
fn a_type_layer_in_a_cmyk_document_is_refused_for_the_mode() {
    let mut s = hazy();
    s.execute("type.create", json!({"text": "A", "x": 10, "y": 30})).unwrap();
    let why = |s: &Session| s.disabled_reason_with(CLEAR_HAZE, &json!({})).unwrap();
    assert!(why(&s).contains("Type layer"), "{}", why(&s));
    s.edit("mode", |doc, _| {
        doc.mode = photocraft_doc::ColorMode::Cmyk;
        Ok(())
    })
    .unwrap();
    assert!(why(&s).contains("needs an RGB or Grayscale document"), "{}", why(&s));
}
