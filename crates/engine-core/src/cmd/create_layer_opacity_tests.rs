//! #30527: Create Layer keeps the picture when the layer's Opacity or Fill is below 100 %.
use super::*;

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

/// The reference test layer: 400 x 300 white Background, an orange (255,128,0) rectangle
/// x 150..249, y 75..174 with the given Opacity and Fill (percent), Multiply, a 3 px black outside
/// Stroke at 100 % and an Inner Bevel (Smooth, 5 px, highlight and shadow at 50 %).
fn test_layer(opacity: u32, fill: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(photocraft_geom::Rect::new(150, 75, 250, 175), &[1.0, 128.0 / 255.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerStyle.blendingOptions", json!({"opacity": opacity, "fillOpacity": fill, "blend": "multiply"})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#000000", "opacity": 100})).unwrap();
    s.execute("layer.layerStyle.bevelEmboss", json!({"style": "inner", "technique": "smooth", "size": 5, "highlightOpacity": 50, "shadowOpacity": 50}))
        .unwrap();
    s
}

/// The reference's five measuring points.
const POINTS: [(i32, i32); 5] = [(200, 125), (148, 125), (152, 125), (248, 170), (146, 73)];

fn picture(s: &Session) -> Vec<[f32; 3]> {
    let flat = photocraft_compose::flatten(doc(s));
    POINTS
        .iter()
        .map(|&(x, y)| {
            let p = flat.px[(y as usize) * 400 + x as usize];
            [p[0] * 255.0, p[1] * 255.0, p[2] * 255.0]
        })
        .collect()
}

fn worst(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    a.iter().zip(b).flat_map(|(p, q)| (0..3).map(move |c| (p[c] - q[c]).abs())).fold(0.0, f32::max)
}

/// The picture before and after Create Layer, and the largest difference (0..255) at each point.
fn differences(opacity: u32, fill: u32) -> (Session, Vec<f32>) {
    let mut s = test_layer(opacity, fill);
    let before = picture(&s);
    s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
    let after = picture(&s);
    let each = before.iter().zip(&after).map(|(a, b)| worst(std::slice::from_ref(a), std::slice::from_ref(b))).collect();
    (s, each)
}

fn layer_named<'a>(s: &'a Session, end: &str) -> &'a Layer {
    doc(s).layers.iter().find(|l| l.name.ends_with(end)).unwrap()
}

/// The stroke at (148,125) is the part the reference's measurement names: it went from 77 to 0
/// before the fix. Points 0, 1 and 4 are the source's middle, the stroke and the white beyond it.
#[test]
fn the_stroke_keeps_its_look_at_opacity_70_and_fill_50() {
    let (s, diff) = differences(70, 50);
    for i in [0, 1, 4] {
        assert!(diff[i] <= 2.0, "point {:?} changed by {} levels: {diff:?}", POINTS[i], diff[i]);
    }
    let stroke = layer_named(&s, "Stroke");
    assert_eq!((stroke.opacity, stroke.fill_opacity, stroke.blend, stroke.clipped), (1.0, 0.7, photocraft_color::BlendMode::Normal, false));
}

/// Opacity 50 / Fill 100: grouped clipped layers take the source's Opacity, the stroke layer
/// carries it as Fill: the picture agrees at the five points.
#[test]
fn opacity_alone_keeps_the_picture() {
    let (s, diff) = differences(50, 100);
    assert!(diff.iter().all(|d| *d <= 2.0), "{diff:?}");
    assert_eq!(layer_named(&s, "Stroke").fill_opacity, 0.5);
    assert!(layer_named(&s, "Layer 1").advanced.blend_clipped, "grouped, as it was");
}

/// Fill alone: the Fill of the source does not dim the bevel layer clipped to it.
#[test]
fn fill_alone_keeps_the_picture() {
    let (s, diff) = differences(100, 30);
    assert!(diff.iter().all(|d| *d <= 2.0), "{diff:?}");
    assert!(!layer_named(&s, "Layer 1").advanced.blend_clipped);
}

/// With both below 100 % the source keeps Blend Clipped Layers as Group (ungrouped, its clipped
/// layers would take its Opacity twice), so the bevel layer is dimmed by the source's Fill as before
/// this change: the bevel point (248,170) differs by up to 35, 56 and 16 levels. Every other point,
/// the stroke included (76 levels off before the fix), agrees within 2 levels.
#[test]
fn opacity_and_fill_together_keep_all_but_the_bevel() {
    for (opacity, fill, limit) in [(70, 50, 35.0), (70, 20, 56.0), (40, 60, 16.0)] {
        let (s, diff) = differences(opacity, fill);
        for (point, d) in POINTS.iter().zip(&diff) {
            let allowed = if *point == (248, 170) { limit } else { 2.0 };
            assert!(*d <= allowed, "opacity {opacity} fill {fill}: {point:?} changed by {d} levels: {diff:?}");
        }
        assert!(layer_named(&s, "Layer 1").advanced.blend_clipped);
    }
}

/// The source keeps its Opacity, Fill and blend mode, and loses its effects.
#[test]
fn the_source_keeps_its_blending() {
    let (s, _) = differences(70, 50);
    let src = layer_named(&s, "Layer 1");
    assert_eq!((src.opacity, src.fill_opacity, src.blend), (0.7, 0.5, photocraft_color::BlendMode::Multiply));
    assert!(src.effects.items.is_empty());
}

/// At Opacity 100 and Fill 100 nothing changes from before: the picture, the layers' blending and the
/// source's advanced options.
#[test]
fn at_full_opacity_and_fill_the_layers_are_as_before() {
    let (s, diff) = differences(100, 100);
    assert!(diff.iter().all(|d| *d <= 2.0), "{diff:?}");
    let stroke = layer_named(&s, "Stroke");
    assert_eq!((stroke.opacity, stroke.fill_opacity), (1.0, 1.0));
    let bevel = layer_named(&s, "Emboss");
    assert_eq!((bevel.opacity, bevel.fill_opacity, bevel.clipped), (1.0, 1.0, true));
    assert!(layer_named(&s, "Layer 1").advanced.is_default());
}

/// An effect's own opacity stays the layer's Opacity: a 60 % drop shadow on a layer at Opacity 50.
#[test]
fn an_effects_own_opacity_stays_its_opacity() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("setup", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(10, 8, 30, 22), &[0.2, 0.5, 0.9, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerStyle.blendingOptions", json!({"opacity": 50})).unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({"blend": "normal", "distance": 4, "size": 2, "opacity": 60})).unwrap();
    let before = photocraft_compose::flatten(doc(&s));
    s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
    let shadow = layer_named(&s, "Drop Shadow");
    assert_eq!((shadow.opacity, shadow.fill_opacity), (0.6, 0.5));
    let after = photocraft_compose::flatten(doc(&s));
    let worst = before.px.iter().zip(&after.px).map(|(a, b)| (0..4).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max)).fold(0.0, f32::max);
    assert!(worst < 3.0 / 255.0, "composite changed by {}", worst * 255.0);
}

/// The largest channel difference (0..255) over the whole composite before and after Create Layer.
fn whole_picture_change(s: &mut Session) -> f32 {
    let before = photocraft_compose::flatten(doc(s));
    s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
    let after = photocraft_compose::flatten(doc(s));
    before.px.iter().zip(&after.px).map(|(a, b)| (0..4).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max)).fold(0.0, f32::max) * 255.0
}

/// A 60 x 40 document on a backdrop of the given gray, with a blue-ish rectangle layer
/// x 20..39, y 12..27 at the given Opacity, left active.
fn small_layer(backdrop: f32, opacity: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    s.edit("backdrop", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        surf.fill_rect(photocraft_geom::Rect::new(0, 0, 60, 40), &[backdrop, backdrop, backdrop, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("setup", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(20, 12, 40, 28), &[0.2, 0.5, 0.9, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerStyle.blendingOptions", json!({"opacity": opacity})).unwrap();
    s
}

/// Difference is one of the modes where Fill changes the blend, not coverage: the source's
/// Opacity goes into the shadow layer's Opacity there, so a #808080 shadow over #404040 stays gray.
#[test]
fn a_difference_shadow_keeps_its_look_at_opacity_50() {
    let mut s = small_layer(64.0 / 255.0, 50);
    s.execute(
        "layer.layerStyle.dropShadow",
        json!({"blend": "difference", "useGlobalLight": false, "angle": 180, "distance": 8, "size": 0, "opacity": 100, "color": "#808080"}),
    )
    .unwrap();
    let change = whole_picture_change(&mut s);
    assert!(change <= 2.0, "composite changed by {change} levels");
    let shadow = layer_named(&s, "Drop Shadow");
    assert_eq!((shadow.opacity, shadow.fill_opacity), (0.5, 1.0));
}

/// The same for a Color Dodge outer glow.
#[test]
fn a_color_dodge_glow_keeps_its_look_at_opacity_50() {
    let mut s = small_layer(64.0 / 255.0, 50);
    s.execute("layer.layerStyle.outerGlow", json!({"blend": "colorDodge", "size": 4, "opacity": 100, "color": "#808080"})).unwrap();
    let change = whole_picture_change(&mut s);
    assert!(change <= 2.0, "composite changed by {change} levels");
    assert_eq!(layer_named(&s, "Outer Glow").fill_opacity, 1.0);
}

/// A layer the user already clipped to the source keeps its grouped look: Blend Clipped Layers as
/// Group stays on, and the clipped colour layer's pixels in the source's middle don't change.
#[test]
fn a_layer_already_clipped_to_the_source_keeps_its_look() {
    let mut s = test_layer(70, 50);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("clipped colour", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        l.clipped = true;
        l.name = "Colour".into();
        l.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(160, 85, 240, 165), &[0.0, 0.3, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let source = doc(&s).layers.iter().find(|l| l.name == "Layer 1").unwrap().id;
    s.execute("layer.select", json!({"layer": source.0})).unwrap();
    let before = picture(&s);
    s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
    let after = picture(&s);
    let d = worst(&before[..1], &after[..1]);
    assert!(d <= 2.0, "the clipped colour layer changed by {d} levels: {before:?} -> {after:?}");
    assert!(layer_named(&s, "Layer 1").advanced.blend_clipped, "grouping kept for the user's clipped layer");
}

/// With a Blend If range on the source, the grouping stays on, so the inner glow stays under the
/// source's Blend If: an Underlying Layer range that hides the source over white hides the glow too.
#[test]
fn a_blend_if_range_keeps_the_grouping() {
    let mut s = small_layer(1.0, 100);
    s.execute("layer.layerStyle.blendingOptions", json!({"fillOpacity": 50, "blendIf": {"channel": "gray", "underlying": [0, 128]}})).unwrap();
    s.execute("layer.layerStyle.innerGlow", json!({"blend": "normal", "size": 4, "opacity": 100, "color": "#000000"})).unwrap();
    let change = whole_picture_change(&mut s);
    assert!(change <= 2.0, "composite changed by {change} levels");
    let src = doc(&s).layers.iter().find(|l| l.name == "Layer 1").unwrap();
    assert!(src.advanced.blend_clipped);
}

/// Below 100 % Opacity the grouping stays on: ungrouped, the clipped layers would take the source's
/// Opacity a second time. Opacity 50 / Fill 99 with a red Color Overlay changed by 50 levels.
#[test]
fn an_opacity_below_100_keeps_the_grouping() {
    let mut s = small_layer(1.0, 50);
    s.execute("layer.layerStyle.blendingOptions", json!({"fillOpacity": 99})).unwrap();
    s.execute("layer.layerStyle.colorOverlay", json!({"blend": "normal", "opacity": 100, "color": "#ff0000"})).unwrap();
    let change = whole_picture_change(&mut s);
    assert!(change <= 2.0, "composite changed by {change} levels");
    let src = doc(&s).layers.iter().find(|l| l.name == "Layer 1").unwrap();
    assert!(src.advanced.blend_clipped);
}

/// Excluded channels keep the grouping too: ungrouped, the overlay would paint the blue channel
/// the source leaves alone. (Grouped, the source's Fill still dims the overlay in red and green.)
#[test]
fn excluded_channels_keep_the_grouping() {
    let mut s = small_layer(1.0, 100);
    s.execute("layer.layerStyle.blendingOptions", json!({"fillOpacity": 50, "channels": [true, true, false]})).unwrap();
    s.execute("layer.layerStyle.colorOverlay", json!({"blend": "normal", "opacity": 100, "color": "#ff0000"})).unwrap();
    let before = photocraft_compose::flatten(doc(&s));
    s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
    let after = photocraft_compose::flatten(doc(&s));
    let blue = before.px.iter().zip(&after.px).map(|(a, b)| (a[2] - b[2]).abs()).fold(0.0, f32::max) * 255.0;
    assert!(blue <= 2.0, "the excluded blue channel changed by {blue} levels");
    let src = doc(&s).layers.iter().find(|l| l.name == "Layer 1").unwrap();
    assert!(src.advanced.blend_clipped);
}

/// Dissolve picks its pixels by the layer's Opacity times Fill, so the source's Opacity is not put
/// on a Dissolve layer: every pixel the black shadow covered before still has shadow after.
#[test]
fn a_dissolve_shadow_keeps_its_pixels() {
    let mut s = small_layer(1.0, 50);
    s.execute(
        "layer.layerStyle.dropShadow",
        json!({"blend": "dissolve", "useGlobalLight": false, "angle": 180, "distance": 8, "size": 0, "opacity": 100, "color": "#000000"}),
    )
    .unwrap();
    let before = photocraft_compose::flatten(doc(&s));
    s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
    let after = photocraft_compose::flatten(doc(&s));
    let covered = before.px.iter().filter(|p| p[0] < 0.9).count();
    assert!(covered > 0, "the shadow shows before Create Layer");
    let lost = before.px.iter().zip(&after.px).filter(|(a, b)| a[0] < 0.9 && b[0] >= 0.9).count();
    assert_eq!(lost, 0, "{lost} of {covered} shadow pixels lost");
    let shadow = layer_named(&s, "Drop Shadow");
    assert_eq!((shadow.opacity, shadow.fill_opacity), (1.0, 1.0));
}

/// A layer made below a clipped source is clipped too, so the source keeps its base: base B,
/// the stroke layer (clipped), S (clipped), and the picture does not change.
#[test]
fn a_layer_below_a_clipped_source_is_clipped_too() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("base", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        l.name = "Base".into();
        l.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(10, 5, 50, 35), &[0.1, 0.6, 0.2, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("clipped source", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        l.name = "Source".into();
        l.clipped = true;
        l.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(20, 12, 40, 28), &[0.2, 0.5, 0.9, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#000000", "opacity": 100})).unwrap();
    let change = whole_picture_change(&mut s);
    assert!(change <= 2.0, "composite changed by {change} levels");
    let names: Vec<(&str, bool)> = doc(&s).layers.iter().skip(1).map(|l| (l.name.as_str(), l.clipped)).collect();
    assert_eq!(names, [("Base", false), ("Source's Stroke", true), ("Source", true)]);
}
