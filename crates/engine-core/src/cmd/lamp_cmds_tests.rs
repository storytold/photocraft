//! Filter › Render › Place Lamps: a lamp lights the side of the layer it stands on, also in a layer
//! larger than the copy its shape is measured on, and what its depth map shows in front of it casts a
//! shadow, whichever of the maps is chosen. What is transparent stays so, and a missing map, a lamp
//! outside its ranges and a smart object are refused in words, changing nothing.

use std::sync::{Arc, Mutex};

use photocraft_doc::{DocId, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use super::{Lighting, PLACE_LAMPS, Reduced, Source, height_in, scene_of};
use crate::Session;

/// A new document of one grey layer, transparent in its top `clear` rows.
fn grey(w: i32, h: i32, clear: i32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Photo"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        let area = Rect::new(0, clear, w, h);
        doc.layer_mut(id).unwrap().surface_mut().unwrap().write_region(area, &[0.4, 0.4, 0.4, 1.0].repeat((area.width() * area.height()) as usize));
        Ok(())
    })
    .unwrap();
    s
}

/// Where the post of [`with_post`] stands, a third of the way across.
fn post(w: i32, h: i32) -> Rect {
    Rect::new(w / 3, 0, w / 3 + w / 16, h)
}

/// [`grey`] with an alpha channel "Depth" of a wall with a post in front of it, `near` and `wall` bright.
fn with_post(w: i32, h: i32, near: f32, wall: f32) -> Session {
    let mut s = grey(w, h, 0);
    s.execute("channel.new", json!({"name": "Depth", "fill": "black"})).unwrap();
    s.edit("depth", |doc, _| {
        let map = &mut doc.channels[0].surface;
        map.write_region(Rect::new(0, 0, w, h), &vec![wall; (w * h) as usize]);
        let post = post(w, h);
        map.write_region(post, &vec![near; (post.width() * post.height()) as usize]);
        Ok(())
    })
    .unwrap();
    s
}

fn active_surface(s: &Session) -> Surface {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().clone()
}

fn pixels(s: &Session, r: Rect) -> Vec<[f32; 4]> {
    let mut v = vec![[0.0; 4]; (r.width() * r.height()) as usize];
    active_surface(s).read_rgba_into(r, &mut v);
    v
}

fn mean(s: &Session, r: Rect) -> f32 {
    let px = pixels(s, r);
    px.iter().map(|p| p[1]).sum::<f32>() / px.len() as f32
}

/// Runs the command on the layer's pixels with the channel "Depth" and `params`.
fn place(s: &mut Session, params: Value) {
    let mut all = json!({"depthMap": "channel", "depthChannel": "Depth", "target": "pixels"});
    all.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    s.execute(PLACE_LAMPS, all).unwrap();
}

#[test]
fn a_lamp_lights_the_side_it_stands_on() {
    let (left, right) = (Rect::new(60, 100, 240, 200), Rect::new(960, 100, 1140, 200));
    for (x, near, far) in [(0.1, left, right), (0.9, right, left)] {
        // Wider than the copy the scene is measured on.
        let mut s = with_post(1200, 300, 0.4, 0.4);
        place(&mut s, json!({"x": x, "y": 0.5}));
        assert!(mean(&s, near) > mean(&s, far) + 0.1, "at {x}: {} vs {}", mean(&s, near), mean(&s, far));
    }
}

/// The wall just beyond the post of a 320 × 200 photo, for a lamp to the left of it.
const BEYOND: Rect = Rect::new(136, 80, 150, 120);

#[test]
fn what_is_near_in_the_depth_map_casts_a_shadow() {
    let lamp = json!({"x": 0.1, "y": 0.5, "ambient": 0});
    let beyond = |mut s: Session, more: Value| {
        let mut params = lamp.clone();
        params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        place(&mut s, params);
        mean(&s, BEYOND)
    };
    let bare = beyond(with_post(320, 200, 0.4, 0.4), json!({}));
    let shaded = beyond(with_post(320, 200, 0.8, 0.4), json!({}));
    assert!(shaded < bare - 0.1, "{shaded} behind the post, {bare} without it");
    let inverted = beyond(with_post(320, 200, 0.2, 0.6), json!({"invert": true}));
    assert!((inverted - shaded).abs() < 0.01, "black for near, inverted: {inverted} vs {shaded}");
}

#[test]
fn the_layer_mask_and_the_transparency_can_be_the_depth_map() {
    let lamp = |map: &str| json!({"x": 0.1, "y": 0.5, "ambient": 0, "depthMap": map});
    let mut channel = with_post(320, 200, 0.8, 0.4);
    let mut masked = with_post(320, 200, 0.8, 0.4);
    let id = masked.active().unwrap().active_layer.unwrap();
    masked.execute("layer.layerMask.revealAll", json!({})).unwrap();
    masked
        .edit("depth", |doc, _| {
            let map = doc.channels[0].surface.clone();
            doc.layer_mut(id).unwrap().mask.as_mut().unwrap().surface = map;
            Ok(())
        })
        .unwrap();
    place(&mut channel, lamp("channel"));
    place(&mut masked, lamp("layerMask"));
    let all = Rect::new(0, 0, 320, 200);
    assert_eq!(pixels(&masked, all), pixels(&channel, all), "the same map lights the same");

    // Opaque is near: a solid post before a half clear wall.
    let mut clear = grey(320, 200, 0);
    let id = clear.active().unwrap().active_layer.unwrap();
    clear
        .edit("clear", |doc, _| {
            let surface = doc.layer_mut(id).unwrap().surface_mut().unwrap();
            surface.write_region(all, &[0.4, 0.4, 0.4, 0.4].repeat(320 * 200));
            let post = post(320, 200);
            surface.write_region(post, &[0.4, 0.4, 0.4, 0.8].repeat((post.width() * post.height()) as usize));
            Ok(())
        })
        .unwrap();
    place(&mut clear, lamp("transparency"));
    assert!((mean(&clear, BEYOND) - mean(&channel, BEYOND)).abs() < 0.02, "{} vs {}", mean(&clear, BEYOND), mean(&channel, BEYOND));
}

#[test]
fn a_coloured_lamp_throws_coloured_light() {
    let mut s = with_post(96, 64, 0.8, 0.4);
    place(&mut s, json!({"color": "#ff8000"}));
    let px = pixels(&s, Rect::new(0, 0, 96, 64));
    assert!(px.iter().map(|p| p[0] - p[2]).sum::<f32>() > 0.0, "an orange lamp throws orange light");
}

#[test]
fn what_is_transparent_stays_transparent_and_one_undo_takes_it_back() {
    let mut s = grey(96, 64, 20);
    let all = Rect::new(0, 0, 96, 64);
    let before = pixels(&s, all);
    s.execute(PLACE_LAMPS, json!({"depthMap": "transparency"})).unwrap();
    assert!(pixels(&s, Rect::new(0, 0, 96, 20)).iter().all(|p| p[3] == 0.0));
    assert!(pixels(&s, Rect::new(0, 20, 96, 64)).iter().all(|p| p[3] == 1.0));
    assert_ne!(pixels(&s, all), before);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(pixels(&s, all), before);
}

#[test]
fn an_empty_layer_and_a_photo_too_thin_to_have_a_shape_stay_as_they_are() {
    for (w, h, clear) in [(96, 64, 64), (96, 1, 0)] {
        let mut s = grey(w, h, clear);
        let all = Rect::new(0, 0, w, h);
        let before = pixels(&s, all);
        s.execute(PLACE_LAMPS, json!({"depthMap": "transparency"})).unwrap();
        assert_eq!(pixels(&s, all), before, "{w} × {h}");
    }
}

#[test]
fn a_missing_depth_map_is_refused_in_words_and_changes_nothing() {
    let mut s = grey(96, 64, 0);
    let all = Rect::new(0, 0, 96, 64);
    let before = pixels(&s, all);
    for (params, why) in [
        (json!({}), "needs a depth map"),
        (json!({"depthMap": "layerMask"}), "no layer mask"),
        (json!({"depthMap": "channel"}), "`depthChannel`"),
        (json!({"depthMap": "channel", "depthChannel": 3}), "no alpha channel 3"),
    ] {
        let e = s.execute(PLACE_LAMPS, params).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
    }
    assert_eq!(pixels(&s, all), before);
}

#[test]
fn a_lamp_outside_its_ranges_is_refused() {
    for bad in [
        json!({"x": 2}),
        json!({"y": -1}),
        json!({"height": -0.5}),
        json!({"intensity": 101}),
        json!({"diffusion": "soft"}),
        json!({"ambient": -1}),
        json!({"color": "warm"}),
        json!({"color": [1, 2, 3]}),
    ] {
        assert!(Lighting::read(&bad).is_err(), "{bad}");
    }
}

#[test]
fn a_smart_object_and_a_targeted_channel_are_refused() {
    let mut s = with_post(96, 64, 0.8, 0.4);
    // The new channel is still the one the Channels panel targets.
    let e = s.execute(PLACE_LAMPS, json!({"depthMap": "channel", "depthChannel": 0})).unwrap_err();
    assert!(e.to_string().contains("while a mask or channel is targeted"), "{e}");
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let e = s.execute(PLACE_LAMPS, json!({"depthMap": "channel", "depthChannel": 0, "target": "pixels"})).unwrap_err();
    assert!(e.to_string().contains("rasterize"), "{e}");
}

/// A flat 40 × 30 photo of brightness `v`.
fn photo(v: f32) -> Reduced {
    Reduced { px: vec![[v, v, v, 1.0]; 40 * 30], size: (40, 30), linear: false }
}

/// The depth of a 40 × 30 photo whose things are nearer and nearer to the right.
fn nearer_to_the_right() -> Vec<f32> {
    (0..40 * 30).map(|i| (i % 40) as f32 / 40.0).collect()
}

/// The layer 2 of document 1 by the depth map `p` names.
fn source(p: &Value) -> Source {
    Source::of((DocId(1), LayerId(2)), p)
}

#[test]
fn the_shape_is_measured_again_only_for_another_photo_or_depth() {
    let last = Mutex::new(None);
    let scene = |photo: &Reduced, depth: &[f32]| scene_of(&last, source(&json!({})), photo, depth).unwrap();
    let first = scene(&photo(0.5), &nearer_to_the_right());
    assert!(Arc::ptr_eq(&scene(&photo(0.5), &nearer_to_the_right()), &first), "moving a lamp keeps the scene");
    assert!(!Arc::ptr_eq(&scene(&photo(0.6), &nearer_to_the_right()), &first), "another photo");
    let first = scene(&photo(0.5), &nearer_to_the_right());
    assert!(!Arc::ptr_eq(&scene(&Reduced { linear: true, ..photo(0.5) }, &nearer_to_the_right()), &first), "the same numbers as linear light");
    let first = scene(&photo(0.5), &nearer_to_the_right());
    assert!(!Arc::ptr_eq(&scene(&photo(0.5), &[0.5; 40 * 30]), &first), "another depth");
}

#[test]
fn a_clicked_spot_gives_the_height_of_a_lamp_there_only_in_the_layer_and_depth_measured() {
    let last = Mutex::new(None);
    let channel = json!({"depthMap": "channel", "depthChannel": 0});
    scene_of(&last, source(&channel), &photo(0.5), &nearer_to_the_right()).unwrap();
    let last = last.into_inner().unwrap().unwrap();
    let at = |x: f32| height_in(&last, &source(&channel), x, 0.5).unwrap();
    assert!(at(0.1) < at(0.5) && at(0.5) < at(0.9), "farther back on farther things");
    assert!([-0.5, 0.0, 1.0, 1.5].iter().all(|x| (-0.3..=2.0).contains(&at(*x))), "as the command takes it");
    let other_layer = Source::of((DocId(1), LayerId(3)), &channel);
    let other_map = source(&json!({"depthMap": "channel", "depthChannel": 1}));
    let inverted = source(&json!({"depthMap": "channel", "depthChannel": 0, "invert": true}));
    for other in [other_layer, other_map, inverted] {
        assert_eq!(height_in(&last, &other, 0.5, 0.5), None);
    }
}

#[test]
fn a_layer_of_one_colour_that_holds_no_pixels_is_lit_too() {
    let mut s = with_post(96, 64, 0.8, 0.4);
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("fill", |doc, _| {
        let surface = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        *surface = Surface::with_default(surface.format(), &[0.4, 0.4, 0.4, 1.0]);
        Ok(())
    })
    .unwrap();
    let mut painted = with_post(96, 64, 0.8, 0.4);
    place(&mut s, json!({}));
    place(&mut painted, json!({}));
    let all = Rect::new(0, 0, 96, 64);
    assert_eq!(pixels(&s, all), pixels(&painted, all));
}
