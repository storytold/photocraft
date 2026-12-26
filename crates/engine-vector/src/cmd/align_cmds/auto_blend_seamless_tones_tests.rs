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
    assert!(l1 > r1, "the images stay in their original order: {l1} vs {r1}");
    assert!(gap1 > 0.1 * gap0, "the gap shrinks but stays well above zero: {gap0} -> {gap1}");
}

/// The standard deviation of the first channel over `x0..x1` of a layer's middle rows.
fn spread(s: &Session, id: LayerId, x0: i32, x1: i32) -> f32 {
    let surf = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap();
    let px: Vec<f32> = (100..140).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| surf.pixel(x, y)[0]).collect();
    let m = px.iter().sum::<f32>() / px.len() as f32;
    (px.iter().map(|v| (v - m).powi(2)).sum::<f32>() / px.len() as f32).sqrt()
}

/// Review of #21151: the correction moves a patch's mean and leaves its noise (standard deviation)
/// alone. A per-channel gain scaled the spread with the mean; the shift does not.
#[test]
fn a_panorama_moves_each_patch_s_mean_and_keeps_its_standard_deviation() {
    let (mut s, left, right) = panorama_pair();
    let (l0, r0) = patches(&s, left, right);
    let (ls0, rs0) = (spread(&s, left, 20, 60), spread(&s, right, 340, 380));
    s.execute("edit.autoBlendLayers", json!({"method": "panorama"})).unwrap();
    let (l1, r1) = patches(&s, left, right);
    assert!((l1 - l0).abs() > 0.02 && (r1 - r0).abs() > 0.02, "both patches moved, so the spread is tested under a real correction");
    for (name, before, after) in [("left", ls0, spread(&s, left, 20, 60)), ("right", rs0, spread(&s, right, 340, 380))] {
        assert!((after - before).abs() <= 0.03 * before, "the {name} patch's standard deviation went from {before} to {after}");
    }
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

/// Review of #21151: the correction is not the place to clip a 32-bit highlight. A sample above 1 on a source layer,
/// away from the overlap, stays above 1, and one below 0 stays below 0.
#[test]
fn seamless_tones_does_not_clip_32_bit_samples_outside_0_to_1() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "background": "transparent", "depth": 32})).unwrap();
    let left = scene_layer(&mut s, "Left", 0, 240, 1.0);
    let right = scene_layer(&mut s, "Right", 160, W, 0.7);
    s.edit("out of range", |doc, _| {
        let surf = doc.layer_mut(left).unwrap().surface_mut().unwrap();
        surf.fill_rect(Rect::new(30, 120, 31, 121), &[4.0, 4.0, 4.0, 1.0]);
        surf.fill_rect(Rect::new(40, 120, 41, 121), &[-0.5, -0.5, -0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    select(&mut s, &[left, right]);
    s.execute("edit.autoBlendLayers", json!({"method": "panorama"})).unwrap();
    let sample = |x| s.active().unwrap().doc.layer(left).unwrap().surface().unwrap().pixel(x, 120)[0];
    let (peak, low) = (sample(30), sample(40));
    assert!(peak > 1.0, "the highlight stays above 1: {peak}");
    assert!(low < 0.0, "the sample below 0 stays below 0: {low}");
}

/// Review of #21151: a pixel-locked layer keeps its pixels (and the reply says so) while the other layer is still
/// corrected.
#[test]
fn a_pixel_locked_layer_keeps_its_pixels() {
    let (mut s, left, right) = panorama_pair();
    s.edit("lock", |doc, _| {
        doc.layer_mut(left).unwrap().locks.set("pixels", true);
        Ok(())
    })
    .unwrap();
    let (l0, r0) = patches(&s, left, right);
    let r = s.execute("edit.autoBlendLayers", json!({"method": "panorama"})).unwrap();
    let (l1, r1) = patches(&s, left, right);
    assert_eq!(l1, l0, "the locked layer's pixels are as they were: {r}");
    assert!(r1 != r0, "the unlocked layer is still corrected: {r}");
    assert!(r["warnings"].as_array().is_some_and(|w| w.len() == 1 && w[0].as_str().is_some_and(|m| m.contains("\"Left\""))), "{r}");
}

/// Review of #21151: Fill Transparent Areas on a canvas too large to load its transparency is refused before the
/// blend changes anything.
#[test]
fn a_fill_that_cannot_load_the_canvas_is_refused_before_the_blend() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 50_000, "height": 50_000, "background": "transparent"})).unwrap();
    let mut ids = Vec::new();
    for (name, x) in [("A", 0), ("B", 20)] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        s.edit(name, |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(x, 0, x + 40, 40), &[0.5, 0.5, 0.5, 1.0]);
            Ok(())
        })
        .unwrap();
        ids.push(s.active().unwrap().active_layer.unwrap());
    }
    select(&mut s, &ids);
    let past = s.active().unwrap().history.past_len();
    let e = s.execute("edit.autoBlendLayers", json!({"method": "panorama", "contentAwareFill": true})).unwrap_err().to_string();
    assert!(e.contains("working memory"), "{e}");
    assert_eq!(s.active().unwrap().history.past_len(), past, "nothing was changed");
}

/// Review of #21151: layers in a pixel-locked group leave the stamp locked, so the fill refuses it. The command then
/// fails as a whole: the blend, the stamp and the selection it had recorded are taken back.
#[test]
fn a_failed_fill_takes_the_blend_back() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "background": "transparent"})).unwrap();
    s.execute("layer.new.group", json!({"name": "Locked"})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    let mut ids = Vec::new();
    s.edit("children", |doc, _| {
        for (name, x0, x1, gain) in [("Left", 0, 240, 1.0f32), ("Right", 160, W, 0.7)] {
            let mut child = Layer::raster(name, doc.pixel_format());
            ids.push(child.id);
            let surf = child.surface_mut().unwrap();
            for y in 0..H {
                for x in x0..x1 {
                    let v = scene(x, y) * gain;
                    surf.fill_rect(Rect::new(x, y, x + 1, y + 1), &[v, v, v, 1.0]);
                }
            }
            if let LayerContent::Group(g) = &mut doc.layer_mut(group).unwrap().content {
                g.children.push(child);
            }
        }
        doc.layer_mut(group).unwrap().locks.set("pixels", true);
        Ok(())
    })
    .unwrap();
    select(&mut s, &ids);
    let before = (s.active().unwrap().history.past_len(), s.active().unwrap().doc.layers.len());
    let left_before = mean(&s, ids[0], 20, 60);
    let e = s.execute("edit.autoBlendLayers", json!({"method": "panorama", "contentAwareFill": true}));
    assert!(e.is_err(), "the fill is refused on a pixel-locked stamp");
    let st = s.active().unwrap();
    assert_eq!((st.history.past_len(), st.doc.layers.len()), before, "the blend is taken back");
    assert!(ids.iter().all(|id| st.doc.layer(*id).unwrap().mask.is_none()), "no mask is left behind");
    assert_eq!(mean(&s, ids[0], 20, 60), left_before);
}

/// Two overlapping flat layers of `mode` and `depth`, each filled with its colour channels.
fn flat_pair(mode: &str, depth: u32, colors: [&[f32]; 2]) -> (Session, [LayerId; 2]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 40, "background": "transparent", "mode": mode, "depth": depth})).unwrap();
    let ids = colors.map(|color| {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("fill", |doc, active| {
            let mut px = color.to_vec();
            px.push(1.0);
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 80, 40), &px);
            Ok(())
        })
        .unwrap();
        s.active().unwrap().active_layer.unwrap()
    });
    (s, ids)
}

fn pixel(s: &Session, id: LayerId, x: i32) -> Vec<f32> {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().pixel(x, 20).to_vec()
}

/// #28499 review: the shift works in the document's own channels, so black that is only K stays only K and a Lab colour
/// outside sRGB keeps its a and b.
#[test]
fn seamless_tones_keeps_cmyk_inks_and_lab_colours() {
    for (mode, a, b, kept) in
        [("cmyk", &[0.0, 0.0, 0.0, 0.9][..], &[0.0, 0.0, 0.0, 0.5][..], &[0, 1, 2][..]), ("lab", &[0.8, 0.05, 0.95][..], &[0.5, 0.05, 0.95][..], &[1, 2][..])]
    {
        let (mut s, ids) = flat_pair(mode, 16, [a, b]);
        let before = ids.map(|id| pixel(&s, id, 10));
        select(&mut s, &ids);
        s.execute("edit.autoBlendLayers", json!({"method": "stack"})).unwrap();
        let after = ids.map(|id| pixel(&s, id, 10));
        assert_ne!(after, before, "{mode}: a layer is toned, or the test shows nothing");
        for (after, before) in after.iter().zip(&before) {
            for &c in kept {
                assert!((after[c] - before[c]).abs() < 1e-3, "{mode} channel {c}: {before:?} -> {after:?}");
            }
        }
    }
}

/// #28499 review: Stack Images holds its merged picture to 0..=1, which is no exposure difference: equal layers with a
/// highlight above 1 stay as they were.
#[test]
fn a_32_bit_focus_stack_is_not_darkened_by_its_highlights() {
    let (mut s, ids) = flat_pair("rgb", 32, [&[0.2; 3], &[0.2; 3]]);
    s.edit("highlight", |doc, _| {
        for id in ids {
            doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 0, 80, 40), &[3.0, 3.0, 3.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    select(&mut s, &ids);
    s.execute("edit.autoBlendLayers", json!({"method": "stack"})).unwrap();
    for id in ids {
        assert!((pixel(&s, id, 10)[0] - 0.2).abs() < 0.02, "{:?}", pixel(&s, id, 10));
    }
}
