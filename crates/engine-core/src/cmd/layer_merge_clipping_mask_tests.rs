//! #18481: `Ctrl+E` (`layer.mergeLayers`) with the base of a clip group alone selected is Merge Clipping Mask: the base
//! and the layers clipped to it become one layer with the base's identity, name, place, blend mode and opacity; the
//! composite does not change, and clipped pixels outside the base are gone. Other layers, and the cases the issue did
//! not measure, keep Merge Down.

use photocraft_doc::{BlendMode, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

/// `Top` (blue, wider than `Red`) clipped onto `Red`, `Masked` below, on a white Background; `Red` active.
fn clip_group() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "#ffffff"})).unwrap();
    let fill = |s: &mut Session, name: &str, rect: Rect, color: [f32; 4]| {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        s.edit("Paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(rect, &color);
            Ok(())
        })
        .unwrap();
        s.active().unwrap().active_layer.unwrap()
    };
    fill(&mut s, "Masked", Rect::new(0, 20, 60, 40), [0.0, 0.6, 0.0, 1.0]);
    let red = fill(&mut s, "Red", Rect::new(10, 10, 30, 30), [1.0, 0.0, 0.0, 1.0]);
    fill(&mut s, "Top", Rect::new(20, 0, 50, 25), [0.0, 0.0, 1.0, 0.7]);
    s.execute("layer.createClippingMask", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": red.0})).unwrap();
    (s, red)
}

fn names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l.name.clone()).collect()
}

fn flat(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

fn max_diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).flat_map(|(p, q)| (0..4).map(move |c| (p[c] - q[c]).abs())).fold(0.0, f32::max)
}

fn undo_label(s: &Session) -> String {
    s.active().unwrap().history.undo_label().unwrap_or_default().to_string()
}

/// The merged layer's pixel at canvas `(x, y)`.
fn pixel(s: &Session, id: LayerId, x: i32, y: i32) -> Vec<f32> {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().pixel(x, y)
}

#[test]
fn ctrl_e_on_a_clip_base_merges_the_clipped_layers_into_it() {
    let (mut s, red) = clip_group();
    let before = flat(&s);
    let steps = s.active().unwrap().history.past_len();

    s.execute("layer.mergeLayers", json!({})).unwrap();

    assert!(!names(&s).contains(&"Top".to_string()), "Top is merged: {:?}", names(&s));
    assert!(names(&s).contains(&"Masked".to_string()), "Masked is untouched: {:?}", names(&s));
    let d = s.active().unwrap();
    let merged = d.doc.layer(red).expect("the result keeps the base's id");
    assert_eq!(merged.name, "Red");
    assert!(!merged.clipped);
    assert_eq!(d.active_layer, Some(red));
    assert_eq!(d.history.past_len(), steps + 1, "one History state");
    assert_eq!(undo_label(&s), "Merge Clipping Mask");
    assert!(max_diff(&before, &flat(&s)) < 1e-3, "the composite does not change");

    // Inside the base the blue is blended over the red; outside the base the clipped blue is gone.
    let inside = pixel(&s, red, 25, 15);
    assert!(inside[2] > inside[0] && inside[3] > 0.99, "{inside:?}");
    assert!(pixel(&s, red, 40, 5)[3] < 1e-3, "clipped pixels outside the base are dropped");
}

#[test]
fn the_result_keeps_the_bases_blend_mode_and_opacity() {
    let (mut s, red) = clip_group();
    s.execute("layer.setProps", json!({"blend": "Multiply", "opacity": 0.6})).unwrap();
    let before = flat(&s);

    s.execute("layer.mergeLayers", json!({})).unwrap();

    let merged = s.active().unwrap().doc.layer(red).unwrap().clone();
    assert_eq!(merged.blend, BlendMode::Multiply);
    assert!((merged.opacity - 0.6).abs() < 1e-3, "{}", merged.opacity);
    assert!(max_diff(&before, &flat(&s)) < 1e-3, "the composite does not change");
}

#[test]
fn a_layer_that_is_not_a_clip_base_still_merges_down() {
    // The clipped layer itself, and a layer with nothing clipped to it.
    for name in ["Top", "Masked"] {
        let (mut s, _) = clip_group();
        let id = s.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2.id;
        s.execute("layer.select", json!({"layer": id.0})).unwrap();
        s.execute("layer.mergeLayers", json!({})).unwrap();
        assert_eq!(undo_label(&s), "Merge Down", "{name}");
    }
}

/// #18936: a base with effects, a lower Fill or a layer mask, or inside a group, merges its clipped layers too. The effects
/// and the Fill stay live on the result, the mask is applied, and the composite does not change.
#[test]
fn a_styled_masked_or_grouped_base_merges_its_clipped_layers() {
    let named = |s: &Session, name: &str| s.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2.id;
    for case in ["effects and Fill", "layer mask", "in a group"] {
        let (mut s, red) = clip_group();
        match case {
            "effects and Fill" => {
                s.execute("layer.layerStyle.dropShadow", json!({"angle": 180, "distance": 8, "size": 0, "opacity": 1.0})).unwrap();
                s.execute("layer.setProps", json!({"fill": 0.5, "blend": "Multiply"})).unwrap();
            }
            "layer mask" => {
                s.execute("select.rect", json!({"x": 0, "y": 0, "width": 25, "height": 40})).unwrap();
                s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
            }
            _ => {
                let layers = ["Masked", "Red", "Top"].map(|name| named(&s, name).0);
                s.execute("layer.select", json!({"layers": layers})).unwrap();
                s.execute("layer.groupLayers", json!({})).unwrap();
                s.execute("layer.select", json!({"layer": red.0})).unwrap();
            }
        }
        let before = flat(&s);
        let base = s.active().unwrap().doc.layer(red).unwrap().clone();
        let depth = s.active().unwrap().doc.path_of(red).unwrap().len();

        s.execute("layer.mergeLayers", json!({})).unwrap();

        assert_eq!(undo_label(&s), "Merge Clipping Mask", "{case}");
        assert!(!names(&s).contains(&"Top".to_string()), "{case}: Top is merged: {:?}", names(&s));
        let doc = &s.active().unwrap().doc;
        let merged = doc.layer(red).unwrap();
        assert_eq!(merged.effects, base.effects, "{case}: the effects stay live");
        assert_eq!(merged.fill_opacity, base.fill_opacity, "{case}");
        assert!(merged.mask.is_none(), "{case}: the mask is applied");
        assert_eq!(doc.path_of(red).unwrap().len(), depth, "{case}: the result stays where the base was");
        let diff = max_diff(&before, &flat(&s));
        assert!(diff < 5e-3, "{case}: the composite changed by {diff}");
    }
}

/// A base whose Blend If, Advanced Blending or excluded channels the merged layer could not carry keeps Merge
/// Down, so the composite is never changed by Merge Clipping Mask.
#[test]
fn a_base_with_settings_the_result_cannot_carry_keeps_merge_down() {
    type Set = fn(&mut photocraft_doc::Layer);
    let cases: [(&str, Set); 3] = [
        ("Blend If", |l| l.blend_if.ranges = vec![[photocraft_doc::BlendRange { black: [0, 0], white: [128, 128] }, photocraft_doc::BlendRange::FULL]]),
        ("Blend Clipped Layers as Group off", |l| l.advanced.blend_clipped = false),
        ("an excluded channel", |l| l.excluded_channels = 1),
    ];
    for (case, set) in cases {
        let (mut s, red) = clip_group();
        s.edit("Set", |doc, _| {
            set(doc.layer_mut(red).unwrap());
            Ok(())
        })
        .unwrap();
        s.execute("layer.mergeLayers", json!({})).unwrap();
        assert_eq!(undo_label(&s), "Merge Down", "{case}");
    }
}
