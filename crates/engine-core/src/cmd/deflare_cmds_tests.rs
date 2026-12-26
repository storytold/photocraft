//! Filter › Reduce Lens Flare: a selected ghost fades and the rest of the layer stays, and the
//! filter refuses to run without a selection or on a smart object.

use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use super::REDUCE_LENS_FLARE;
use crate::Session;

const W: i32 = 96;
const H: i32 = 64;
/// The ghost: a soft disc of added light in the middle of the sky.
const GHOST: (i32, i32, i32) = (48, 32, 10);

fn dist(x: i32, y: i32) -> f32 {
    (((x - GHOST.0) * (x - GHOST.0) + (y - GHOST.1) * (y - GHOST.1)) as f32).sqrt()
}

/// A blue sky with a fine checker texture and a greenish ghost (`ghost: false` leaves it out).
fn scene(ghost: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Scene"})).unwrap();
    s.edit("paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let mut data = Vec::with_capacity((W * H * 4) as usize);
        for y in 0..H {
            for x in 0..W {
                let t = if (x / 2 + y / 2) % 2 == 0 { 0.03 } else { -0.03 };
                let g = if ghost { (1.0 - (dist(x, y) / GHOST.2 as f32).powi(2)).max(0.0) * 0.3 } else { 0.0 };
                data.extend([0.35 + t + 0.6 * g, 0.48 + t + g, 0.70 + t + 0.5 * g, 1.0].map(|c: f32| c.min(1.0)));
            }
        }
        surface.write_region(Rect::new(0, 0, W, H), &data);
        Ok(())
    })
    .unwrap();
    s
}

/// The box drawn a little outside the ghost: a rectangle, so the background the filter compares
/// against is all outside it.
const SEL: (i32, i32, i32) = (GHOST.0 - GHOST.2 - 3, GHOST.1 - GHOST.2 - 3, 2 * (GHOST.2 + 3));

fn select_ghost(s: &mut Session) {
    s.execute("select.rect", json!({"x": SEL.0, "y": SEL.1, "width": SEL.2, "height": SEL.2})).unwrap();
}

fn selected(i: usize) -> bool {
    let (x, y) = (i as i32 % W, i as i32 / W);
    (SEL.0..SEL.0 + SEL.2).contains(&x) && (SEL.1..SEL.1 + SEL.2).contains(&y)
}

fn active_surface(s: &Session) -> Surface {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().clone()
}

fn pixels(s: &Session) -> Vec<[f32; 4]> {
    let mut v = vec![[0.0; 4]; (W * H) as usize];
    active_surface(s).read_rgba_into(Rect::new(0, 0, W, H), &mut v);
    v
}

/// Mean distance from the clean sky inside the ghost.
fn ghost_error(px: &[[f32; 4]], clean: &[[f32; 4]]) -> f32 {
    let inside: Vec<usize> = (0..(W * H) as usize).filter(|&i| dist(i as i32 % W, i as i32 / W) <= GHOST.2 as f32).collect();
    inside.iter().map(|&i| (0..3).map(|c| (px[i][c] - clean[i][c]).abs()).sum::<f32>()).sum::<f32>() / inside.len() as f32
}

#[test]
fn a_selected_ghost_fades_and_the_rest_of_the_layer_stays() {
    let clean = pixels(&scene(false));
    let mut s = scene(true);
    let before = pixels(&s);
    select_ghost(&mut s);
    let result = s.execute(REDUCE_LENS_FLARE, json!({"amount": 100})).unwrap();
    assert_eq!(result["changed"], true);
    let after = pixels(&s);
    let (was, now) = (ghost_error(&before, &clean), ghost_error(&after, &clean));
    assert!(now < was * 0.5, "most of the ghost is gone ({was} → {now})");
    for (i, (p, q)) in after.iter().zip(&before).enumerate() {
        if !selected(i) {
            assert_eq!(p, q, "pixel {i} is outside the selection");
        }
    }
}

#[test]
fn without_a_selection_it_is_refused_and_nothing_changes() {
    let mut s = scene(true);
    let before = pixels(&s);
    assert!(s.execute(REDUCE_LENS_FLARE, json!({})).is_err(), "the flare must be selected first");
    assert_eq!(pixels(&s), before);
}

#[test]
fn a_smart_object_is_refused_active_or_named() {
    let mut s = scene(true);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart = s.active().unwrap().active_layer.unwrap().0;
    select_ghost(&mut s);
    assert!(s.execute(REDUCE_LENS_FLARE, json!({})).is_err(), "a smart filter can't keep the selection");
    s.execute("layer.new.layer", json!({"name": "Above"})).unwrap();
    assert!(s.execute(REDUCE_LENS_FLARE, json!({"layer": smart})).is_err(), "nor when the smart object is named");
}

#[test]
fn a_black_layer_is_reported_as_unchanged() {
    let mut s = scene(false);
    s.edit("paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.write_region(Rect::new(0, 0, W, H), &[0.0, 0.0, 0.0, 1.0].repeat((W * H) as usize));
        Ok(())
    })
    .unwrap();
    select_ghost(&mut s);
    assert_eq!(s.execute(REDUCE_LENS_FLARE, json!({"amount": 100})).unwrap()["changed"], false);
}

#[test]
fn the_colour_under_transparent_pixels_outside_the_selection_stays() {
    let mut s = scene(true);
    let corner = Rect::new(0, 0, 8, 8);
    s.edit("clear", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.write_region(corner, &[1.0, 0.0, 0.0, 0.0].repeat(64));
        Ok(())
    })
    .unwrap();
    let before = active_surface(&s).read_region(corner);
    select_ghost(&mut s);
    s.execute(REDUCE_LENS_FLARE, json!({"amount": 100})).unwrap();
    assert_eq!(active_surface(&s).read_region(corner), before);
}

#[test]
fn a_selection_whose_surroundings_do_not_fit_is_refused_with_the_reason() {
    let canvas = Rect::new(0, 0, 21_000, 21_000);
    let selected = Rect::new(500, 500, 20_500, 20_500);
    assert!(crate::lens_cmds::raw_pixels(selected).is_some(), "the selection alone fits");
    assert!(crate::lens_cmds::raw_pixels(super::read_area(selected, canvas)).is_none(), "what the filter reads doesn't");
}

/// The menu rasterizes a type layer for a filter that names it in its refusal, so without a
/// selection the refusal is about the selection.
#[test]
fn a_type_layer_is_refused_for_the_selection_first() {
    let mut s = scene(true);
    s.execute("type.create", json!({"text": "A", "x": 10, "y": 30})).unwrap();
    let why = |s: &Session| s.disabled_reason_with(REDUCE_LENS_FLARE, &json!({})).unwrap();
    assert!(why(&s).contains("select the flare first"), "{}", why(&s));
    select_ghost(&mut s);
    assert!(why(&s).starts_with("Reduce Lens Flare needs a pixel layer (active layer is a Type layer"), "{}", why(&s));
}

/// The menu would rasterize the type layer first, and the filter would then refuse the document.
#[test]
fn a_type_layer_in_a_cmyk_document_is_refused_for_the_mode() {
    let mut s = scene(true);
    s.execute("type.create", json!({"text": "A", "x": 10, "y": 30})).unwrap();
    s.edit("mode", |doc, _| {
        doc.mode = photocraft_doc::ColorMode::Cmyk;
        Ok(())
    })
    .unwrap();
    select_ghost(&mut s);
    let why = s.disabled_reason_with(REDUCE_LENS_FLARE, &json!({})).unwrap();
    assert!(why.contains("needs an RGB or Grayscale document"), "{why}");
}

#[test]
fn a_filter_that_needs_more_memory_than_there_is_is_refused_before_it_runs() {
    let mut s = scene(true);
    let before = pixels(&s);
    let run = |s: &mut Session, working| {
        let p = json!({});
        crate::lens_cmds::run_filter(s, REDUCE_LENS_FLARE, "Test", &p, p.clone(), false, false, working, |surf, _| surf.clone(), |_, _| json!({}))
    };
    assert!(run(&mut s, super::working_bytes(Rect::new(0, 0, W, H))).is_ok());
    let refused = run(&mut s, u64::MAX / 2).unwrap_err().to_string();
    assert!(refused.contains("not enough working memory"), "{refused}");
    assert_eq!(pixels(&s), before);
}

/// The same values stand for other light in another profile, so the glow taken out differs too.
#[test]
fn the_flare_is_measured_in_the_documents_transfer_curve() {
    let faded = |profile: &str| {
        let mut s = scene(true);
        s.execute("edit.assignProfile", json!({"profile": profile})).unwrap();
        select_ghost(&mut s);
        s.execute(REDUCE_LENS_FLARE, json!({"amount": 100})).unwrap();
        active_surface(&s).read_region(Rect::new(0, 0, W, H))
    };
    let (srgb, prophoto) = (faded("srgb"), faded("prophoto-compat"));
    let far = srgb.iter().zip(&prophoto).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(far > 1.5 / 255.0, "the profile's curve is used ({far})");
}
