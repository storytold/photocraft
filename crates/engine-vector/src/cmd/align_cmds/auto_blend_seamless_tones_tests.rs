//! #14210: Seamless Tones and Colors adjusts the blended layers' own pixels and adds no layer.

use super::*;

const W: i32 = 400;
const H: i32 = 300;

/// A textured scene, so the layers' overlap has something to register on.
fn scene(x: i32, y: i32) -> f32 {
    0.55 + 0.25 * (x as f32 / 9.0).sin() * (y as f32 / 11.0).cos()
}

/// A layer showing `scene` times `gain` over the columns `x0..x1`.
fn scene_layer(s: &mut Session, name: &str, x0: i32, x1: i32, gain: f32) -> LayerId {
    s.execute("layer.new.layer", json!({"name": name})).unwrap();
    s.edit(name, |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in 0..H {
            for x in x0..x1 {
                let v = scene(x, y) * gain;
                surf.fill_rect(Rect::new(x, y, x + 1, y + 1), &[v, v, v, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    s.active().unwrap().active_layer.unwrap()
}

fn select(s: &mut Session, ids: &[LayerId]) {
    s.execute("layer.select", json!({"layer": ids[0].0})).unwrap();
    for id in &ids[1..] {
        s.execute("layer.select", json!({"layer": id.0, "mode": "add"})).unwrap();
    }
}

/// The panorama pair: a left part and a darker right part overlapping by 80 px, no Background.
fn panorama_pair() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "background": "transparent"})).unwrap();
    let left = scene_layer(&mut s, "Left", 0, 240, 1.0);
    let right = scene_layer(&mut s, "Right", 160, W, 0.7);
    select(&mut s, &[left, right]);
    (s, left, right)
}

/// The mean of the first channel over `x0..x1` of a layer's middle rows.
fn mean(s: &Session, id: LayerId, x0: i32, x1: i32) -> f32 {
    let surf = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap();
    let px: Vec<f32> = (100..140).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| surf.pixel(x, y)[0]).collect();
    px.iter().sum::<f32>() / px.len() as f32
}

/// The two patches the issue reads: one on each image, away from the overlap.
fn patches(s: &Session, left: LayerId, right: LayerId) -> (f32, f32) {
    (mean(s, left, 20, 60), mean(s, right, 340, 380))
}

#[test]
fn a_panorama_pulls_the_exposures_toward_each_other() {
    let (mut s, left, right) = panorama_pair();
    let (l0, r0) = patches(&s, left, right);
    s.execute("edit.autoBlendLayers", json!({"method": "panorama"})).unwrap();
    let (l1, r1) = patches(&s, left, right);
    assert!(l0 > r0, "the left image starts brighter");
    assert!(l1 < l0, "the brighter image gets darker");
    assert!(r1 > r0, "the darker image gets brighter");
    let (gap0, gap1) = (l0 - r0, l1 - r1);
    assert!(gap1 < gap0, "the gap shrinks: {gap0} -> {gap1}");
}

#[test]
fn seamless_tones_adds_no_layer_and_keeps_the_masks_in_one_history_state() {
    let (mut s, left, right) = panorama_pair();
    let (layers, past) = (s.active().unwrap().doc.layer_count(), s.active().unwrap().history.past_len());
    let r = s.execute("edit.autoBlendLayers", json!({"method": "panorama"})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer_count(), layers, "the layer count stays the same");
    assert!(r["blended"].is_null());
    assert!(st.doc.layer(left).unwrap().mask.is_some() && st.doc.layer(right).unwrap().mask.is_some());
    assert_eq!(st.history.past_len(), past + 1);
    assert_eq!(st.history.undo_label(), Some("Auto-Blend Layers"));
    let toned = mean(&s, right, 340, 380);
    s.undo();
    assert!(mean(&s, right, 340, 380) < toned, "undo brings the layer's pixels back with its mask");
}

#[test]
fn seamless_tones_off_leaves_the_pixels_as_they_were() {
    let (mut s, left, right) = panorama_pair();
    let before = patches(&s, left, right);
    s.execute("edit.autoBlendLayers", json!({"method": "panorama", "seamlessTones": false})).unwrap();
    assert_eq!(patches(&s, left, right), before);
}

#[test]
fn a_focus_stack_moves_the_means_by_a_few_levels_at_most() {
    let sharp = |x: i32, y: i32| if (x / 2 + y / 2) % 2 == 0 { 0.2 } else { 0.8 };
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "background": "transparent"})).unwrap();
    let mut ids = Vec::new();
    for (name, left_sharp) in [("FocusL", true), ("FocusR", false)] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        s.edit(name, |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..H {
                for x in 0..W {
                    let v = if (x < W / 2) == left_sharp { sharp(x, y) } else { 0.5 };
                    surf.fill_rect(Rect::new(x, y, x + 1, y + 1), &[v, v, v, 1.0]);
                }
            }
            Ok(())
        })
        .unwrap();
        ids.push(s.active().unwrap().active_layer.unwrap());
    }
    select(&mut s, &ids);
    let before: Vec<f32> = ids.iter().map(|id| mean(&s, *id, 20, 380)).collect();
    let layers = s.active().unwrap().doc.layer_count();
    s.execute("edit.autoBlendLayers", json!({"method": "stack"})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer_count(), layers, "no layer is added");
    for (id, was) in ids.iter().zip(before) {
        let moved = (mean(&s, *id, 20, 380) - was).abs();
        assert!(moved <= 4.0 / 255.0, "the mean of {id:?} moved {} levels", moved * 255.0);
    }
}
