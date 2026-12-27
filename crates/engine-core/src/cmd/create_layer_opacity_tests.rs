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

/// With both below 100 % the bevel is close but not exact (up to 15 levels at the two bevel points): its highlight
/// and shadow are one layer rendered without the source's pixels beneath them. Before the fix the
/// bevel point was off by 34 levels (70 / 50) and the stroke by 76.
#[test]
fn opacity_and_fill_together_stay_close() {
    for (opacity, fill, limit) in [(70, 50, 11.0), (70, 20, 5.0), (40, 60, 15.0)] {
        let (_, diff) = differences(opacity, fill);
        for (point, d) in POINTS.iter().zip(&diff) {
            let allowed = if *point == (248, 170) || *point == (152, 125) { limit } else { 2.0 };
            assert!(*d <= allowed, "opacity {opacity} fill {fill}: {point:?} changed by {d} levels: {diff:?}");
        }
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
