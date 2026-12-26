//! Filter › Reduce Glare: the strength follows `amount`, a picture without a light source is
//! reported and left alone, and a smart filter re-renders what the pixel-layer run writes.

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use super::{REDUCE_GLARE, apply_to_surface};
use crate::Session;

const W: i32 = 96;
const H: i32 = 64;

/// Dark, saturated blocks with a clipped sun in the top-left corner and its glare: extra light
/// that falls off with distance from the sun (`sun: false` leaves both out).
fn scene(sun: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Scene"})).unwrap();
    s.edit("paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let mut data = Vec::with_capacity((W * H * 4) as usize);
        for y in 0..H {
            for x in 0..W {
                let d = (((x - 14) * (x - 14) + (y - 12) * (y - 12)) as f32).sqrt();
                let block = match (x / 16 + y / 16) % 3 {
                    0 => [0.05, 0.25, 0.10],
                    1 => [0.40, 0.08, 0.05],
                    _ => [0.10, 0.12, 0.45],
                };
                let px = match (sun, d <= 6.0) {
                    (true, true) => [1.0; 3],
                    (true, false) => block.map(|c: f32| (c + 0.35 * 24.0 / (24.0 + d)).min(1.0)),
                    (false, _) => block,
                };
                data.extend(px);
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

/// Mean of each pixel's darkest channel away from the sun: glare lifts it, so removing glare
/// lowers it.
fn dark_channel_mean(px: &[[f32; 4]]) -> f32 {
    let away: Vec<f32> = px.iter().enumerate().filter(|(i, _)| (*i as i32 % W) > 28 || (*i as i32 / W) > 26).map(|(_, p)| p[0].min(p[1]).min(p[2])).collect();
    away.iter().sum::<f32>() / away.len() as f32
}

fn max_difference(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).flat_map(|(p, q)| (0..3).map(move |c| (p[c] - q[c]).abs())).fold(0.0, f32::max)
}

fn reduced_at(amount: u32) -> Vec<[f32; 4]> {
    let mut s = scene(true);
    let result = s.execute(REDUCE_GLARE, json!({"amount": amount})).unwrap();
    assert_eq!(result["lightSource"], true);
    pixels(&active_surface(&s))
}

#[test]
fn a_higher_amount_removes_more_glare() {
    let before = dark_channel_mean(&pixels(&active_surface(&scene(true))));
    let (some, full) = (dark_channel_mean(&reduced_at(30)), dark_channel_mean(&reduced_at(100)));
    assert!(some < before, "amount 30 lowers the dark channel ({before} → {some})");
    assert!(full < some, "amount 100 lowers it further ({some} → {full})");
}

#[test]
fn without_a_light_source_the_result_says_so_and_nothing_changes() {
    let mut s = scene(false);
    let before = pixels(&active_surface(&s));
    let result = s.execute(REDUCE_GLARE, json!({"amount": 100})).unwrap();
    assert_eq!(result["lightSource"], false);
    assert_eq!(result["changed"], false);
    assert_eq!(pixels(&active_surface(&s)), before);
}

#[test]
fn a_smart_object_re_renders_what_the_pixel_layer_gets_at_the_same_amount() {
    let on_pixels = reduced_at(40);
    let mut s = scene(true);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(REDUCE_GLARE, json!({"amount": 40})).unwrap();
    let on_smart = pixels(&active_surface(&s));
    // One 8-bit level of rounding between the two paths.
    assert!(max_difference(&on_smart, &on_pixels) <= 1.5 / 255.0, "the smart filter renders amount 40");
    assert!(max_difference(&on_pixels, &reduced_at(100)) > 1.5 / 255.0, "amount 40 differs from amount 100");
}

/// A smart object whose source is missing filters its cached pixels, and passes the selection here
/// instead of keeping it as a filter mask.
#[test]
fn a_smart_filter_on_cached_pixels_stays_inside_the_selection() {
    let mut s = scene(true);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": W / 2, "height": H})).unwrap();
    let selection = s.active().unwrap().doc.selection.clone().unwrap();
    let surface = active_surface(&s);
    let canvas = Rect::new(0, 0, W, H);
    let params = json!({"amount": 100});
    let render = |sel| pixels(&crate::filters::apply_filter_to_surface(REDUCE_GLARE, &params, &surface, canvas, sel, canvas).unwrap().unwrap());
    let (before, whole, limited) = (pixels(&surface), render(None), render(Some(&selection)));
    for (i, p) in limited.iter().enumerate() {
        let inside = (i as i32) % W < W / 2;
        assert_eq!(*p, if inside { whole[i] } else { before[i] }, "pixel {i}");
    }
    assert!(max_difference(&whole, &before) > 1.5 / 255.0, "the filter changes the scene");
}

#[test]
fn a_smart_filter_on_too_large_a_canvas_is_an_error_not_an_unfiltered_picture() {
    let surface = active_surface(&scene(true));
    let error = apply_to_surface(REDUCE_GLARE, &json!({"amount": 70}), &surface, Rect::new(0, 0, 20_001, 20_000)).unwrap_err();
    assert!(error.to_string().contains("too large"), "{error}");
}

#[test]
fn an_all_white_layer_has_a_light_source_but_no_change() {
    let mut s = scene(false);
    s.edit("paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.write_region(Rect::new(0, 0, W, H), &[1.0; 4].repeat((W * H) as usize));
        Ok(())
    })
    .unwrap();
    let result = s.execute(REDUCE_GLARE, json!({"amount": 100})).unwrap();
    assert_eq!(result["lightSource"], true);
    assert_eq!(result["changed"], false);
}

#[test]
fn a_smart_filter_keeps_the_documents_transfer_curve() {
    let mut s = scene(true);
    s.execute("edit.assignProfile", json!({"profile": "linear-srgb"})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(REDUCE_GLARE, json!({})).unwrap();
    let d = s.active().unwrap();
    let LayerContent::Smart(sm) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    assert_eq!(sm.smart_filters[0].params["encodingGamma"], json!(1.0));
}

#[test]
fn a_smart_filter_keeps_the_colour_under_transparent_pixels_outside_the_selection() {
    let mut s = scene(true);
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
    let out = crate::filters::apply_filter_to_surface(REDUCE_GLARE, &json!({"amount": 100}), &surface, canvas, Some(&selection), canvas).unwrap().unwrap();
    assert_eq!(out.read_region(hidden), surface.read_region(hidden));
}

#[test]
fn a_selection_with_no_glare_in_it_is_reported_as_unchanged() {
    let mut s = scene(true);
    let black = Rect::new(W - 16, H - 16, W, H);
    s.edit("paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.write_region(black, &[0.0, 0.0, 0.0, 1.0].repeat(256));
        Ok(())
    })
    .unwrap();
    let before = pixels(&active_surface(&s));
    s.execute("select.rect", json!({"x": black.x0, "y": black.y0, "width": 16, "height": 16})).unwrap();
    let result = s.execute(REDUCE_GLARE, json!({"amount": 100})).unwrap();
    assert_eq!(result["lightSource"], true);
    assert_eq!(result["changed"], false);
    assert_eq!(pixels(&active_surface(&s)), before);
    // With the glare selected too, the same run is a change.
    s.execute("select.all", json!({})).unwrap();
    assert_eq!(s.execute(REDUCE_GLARE, json!({"amount": 100})).unwrap()["changed"], true);
}

/// The menu offers to rasterize a type layer when the refusal names it, so in a CMYK document the
/// refusal is about the mode.
#[test]
fn a_type_layer_in_a_cmyk_document_is_refused_for_the_mode() {
    let mut s = scene(true);
    s.execute("type.create", json!({"text": "A", "x": 10, "y": 30})).unwrap();
    let why = |s: &Session| s.disabled_reason_with(REDUCE_GLARE, &json!({})).unwrap();
    assert!(why(&s).contains("Type layer"), "{}", why(&s));
    s.edit("mode", |doc, _| {
        doc.mode = photocraft_doc::ColorMode::Cmyk;
        Ok(())
    })
    .unwrap();
    assert!(why(&s).contains("needs an RGB or Grayscale document"), "{}", why(&s));
}
