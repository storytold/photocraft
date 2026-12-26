//! Outer Glow and Inner Glow take a gradient as well as a colour (#14946, #14921), the way Stroke
//! does: `stops` (and `opacityStops`) make a gradient glow, a colour alone puts the colour back.

use super::*;
use serde_json::json;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 90, "background": "#808080"})).unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [40, 25, 40, 40], "fill": "#3f6fd8"})).unwrap();
    s
}

fn paint_of(s: &Session, kind: &str) -> FxPaint {
    let d = s.active().unwrap();
    let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
    l.effects
        .items
        .iter()
        .find_map(|e| match (e, kind) {
            (Effect::OuterGlow(g), "outerGlow") | (Effect::InnerGlow(g), "innerGlow") => Some(g.paint.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {kind}"))
}

fn render(s: &Session) -> Vec<[f32; 4]> {
    let d = &s.active().unwrap().doc;
    photocraft_compose::render(d, d.bounds()).into_px()
}

#[test]
fn stops_make_a_gradient_glow_and_a_colour_makes_it_a_colour_again() {
    for kind in ["outerGlow", "innerGlow"] {
        let mut s = session();
        let cmd = format!("layer.layerStyle.{kind}");
        s.execute(&cmd, json!({"size": 12, "opacity": 100, "stops": [[0, "#ff0000"], [0.5, "#00ff00"], [1, "#0000ff"]], "opacityStops": [[0, 100], [1, 0]]}))
            .unwrap();
        let FxPaint::Gradient(g) = paint_of(&s, kind) else { panic!("{kind}: a gradient glow") };
        assert_eq!(g.stops.len(), 3, "{kind}: the stops are kept");
        assert_eq!(g.opacity_stops.len(), 2, "{kind}: the transparency stops are kept");
        s.execute(&cmd, json!({"color": "#123456"})).unwrap();
        assert!(matches!(paint_of(&s, kind), FxPaint::Color(_)), "{kind}: a colour alone is a colour glow");
    }
}

#[test]
fn a_gradient_glow_is_drawn_with_the_gradient_not_the_colour() {
    let mut s = session();
    s.execute("layer.layerStyle.outerGlow", json!({"size": 14, "opacity": 100, "blend": "normal", "color": "#ff0000"})).unwrap();
    let plain = render(&s);
    s.execute("layer.layerStyle.outerGlow", json!({"size": 14, "opacity": 100, "blend": "normal", "stops": [[0, "#0000ff"], [1, "#0000ff"]]})).unwrap();
    let blue = render(&s);
    // Just above the rectangle's top edge (row 25): red as a colour, blue as the gradient.
    let at = |px: &[[f32; 4]]| px[22 * 120 + 60];
    assert!(at(&plain)[0] > at(&plain)[2], "the colour glow is red here: {:?}", at(&plain));
    assert!(at(&blue)[2] > at(&blue)[0], "the gradient glow is blue here: {:?}", at(&blue));
}

#[test]
fn malformed_stops_are_refused_and_change_nothing() {
    let mut s = session();
    s.execute("layer.layerStyle.outerGlow", json!({"color": "#ff0000"})).unwrap();
    for stops in [json!("red"), json!([[0, "#ff0000"]]), json!([[0, "nope"], [1, "#ffffff"]]), json!([["a", "#ff0000"], [1, "#ffffff"]])] {
        assert!(s.execute("layer.layerStyle.outerGlow", json!({"stops": stops.clone()})).is_err(), "{stops} is refused");
    }
    assert!(matches!(paint_of(&s, "outerGlow"), FxPaint::Color(_)));
}

/// The Layer Style dialog's OK: `layer.layerStyle.replace` with the glow's own snapshot and the params it changed.
fn replace_glow(s: &mut Session, kind: &str, params: serde_json::Value) {
    let d = s.active().unwrap();
    let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
    let fx = l.effects.items.iter().find(|e| matches!((e, kind), (Effect::OuterGlow(_), "outerGlow") | (Effect::InnerGlow(_), "innerGlow"))).cloned().unwrap();
    let snapshot = serde_json::to_value(fx).unwrap();
    s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": kind, "params": params, "fx": snapshot}]})).unwrap();
}

/// A stored gradient glow takes new `opacityStops` alone, and new `stops` alone keep its transparency.
#[test]
fn a_gradient_glow_takes_stops_or_transparency_alone() {
    for kind in ["outerGlow", "innerGlow"] {
        let mut s = session();
        let cmd = format!("layer.layerStyle.{kind}");
        s.execute(&cmd, json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]], "opacityStops": [[0, 100], [1, 0]]})).unwrap();
        replace_glow(&mut s, kind, json!({"opacityStops": [[0, 100], [0.5, 50], [1, 0]]}));
        let FxPaint::Gradient(g) = paint_of(&s, kind) else { panic!("{kind}: still a gradient glow") };
        assert_eq!(g.opacity_stops.len(), 3, "{kind}: the new transparency is applied");
        assert_eq!(g.stops.len(), 2, "{kind}: the colours are kept");
        replace_glow(&mut s, kind, json!({"stops": [[0, "#000000"], [0.5, "#808080"], [1, "#ffffff"]]}));
        let FxPaint::Gradient(g) = paint_of(&s, kind) else { panic!("{kind}: still a gradient glow") };
        assert_eq!(g.stops.len(), 3, "{kind}: the new colours are applied");
        assert_eq!(g.opacity_stops.len(), 3, "{kind}: the transparency is kept");
    }
}

/// `opacityStops` without `stops` on a colour glow is refused, not reported as done and dropped.
#[test]
fn transparency_stops_without_stops_are_refused_on_a_colour_glow() {
    for kind in ["outerGlow", "innerGlow"] {
        let mut s = session();
        let cmd = format!("layer.layerStyle.{kind}");
        assert!(s.execute(&cmd, json!({"opacityStops": [[0, 100], [1, 0]]})).is_err(), "{kind}: refused");
        assert!(s.execute(&cmd, json!({"color": "#ff0000", "opacityStops": [[0, 100], [1, 0]]})).is_err(), "{kind}: refused with a colour");
        s.execute(&cmd, json!({"color": "#ff0000", "opacityStops": []})).unwrap();
        let d = s.active().unwrap();
        let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
        let fx = l.effects.items.iter().find(|e| kind_of(e) == kind).cloned().unwrap();
        let replaced = s.execute(
            "layer.layerStyle.replace",
            json!({"effects": [{"kind": kind, "params": {"opacityStops": [[0, 100], [1, 0]]}, "fx": serde_json::to_value(fx).unwrap()}]}),
        );
        assert!(replaced.is_err(), "{kind}: refused on a stored colour glow");
        assert!(s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": kind, "params": {"opacityStops": [[0, 100], [1, 0]]}}]})).is_err());
    }
}

/// A style preset made from an effect list refuses malformed glow stops, as the glow commands do.
#[test]
fn a_style_preset_refuses_malformed_glow_stops() {
    let mut s = session();
    for stops in [json!([[0, "#ff0000"]]), json!("red")] {
        let made = s.execute("style.presets.new", json!({"name": "Glow", "effects": [["outerGlow", {"stops": stops.clone()}]]}));
        assert!(made.is_err(), "{stops} is refused");
    }
}

/// A style preset made from a stored gradient glow takes new transparency alone; a colour glow's still needs colours.
#[test]
fn a_style_preset_takes_transparency_alone_on_a_stored_gradient_glow() {
    for kind in ["outerGlow", "innerGlow"] {
        for (own, taken) in [(json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]]}), true), (json!({"color": "#ff0000"}), false)] {
            let mut s = session();
            s.execute(&format!("layer.layerStyle.{kind}"), own).unwrap();
            let d = s.active().unwrap();
            let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
            let fx = serde_json::to_value(l.effects.items.iter().find(|e| kind_of(e) == kind).unwrap()).unwrap();
            let made = s.execute("style.presets.new", json!({"name": "Glow", "effects": [[kind, {"opacityStops": [[0, 100], [0.5, 50], [1, 0]]}, fx]]}));
            assert_eq!(made.is_ok(), taken, "{kind}: {made:?}");
        }
    }
}
