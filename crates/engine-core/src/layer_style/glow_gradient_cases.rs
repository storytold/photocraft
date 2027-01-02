//! The cases `outer_glow_gradient_tests` and `inner_glow_gradient_tests` run, one glow kind each: a
//! gradient glow's Method (#14946, #14921), "Color to Transparent" stored as the colour, and the
//! PSD and `.pcraft` round trips.

use super::*;
use photocraft_doc::effects::GradientInterpolation;
use serde_json::json;

const METHODS: [&str; 4] = ["perceptual", "linear", "classic", "smooth"];

fn session_at(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 90, "depth": depth, "background": "#808080"})).unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [40, 25, 40, 40], "fill": "#3f6fd8"})).unwrap();
    s
}

fn session() -> Session {
    session_at(8)
}

fn glow_in(doc: &photocraft_doc::Document, kind: &str) -> Glow {
    fn find(layers: &[photocraft_doc::Layer], kind: &str) -> Option<Glow> {
        layers.iter().find_map(|l| {
            l.effects
                .items
                .iter()
                .find_map(|e| match (e, kind) {
                    (Effect::OuterGlow(g), "outerGlow") | (Effect::InnerGlow(g), "innerGlow") => Some(g.clone()),
                    _ => None,
                })
                .or_else(|| l.children().and_then(|children| find(children, kind)))
        })
    }
    find(&doc.layers, kind).unwrap_or_else(|| panic!("no {kind}"))
}

fn glow_of(s: &Session, kind: &str) -> Glow {
    glow_in(&s.active().unwrap().doc, kind)
}

fn cmd(kind: &str) -> String {
    format!("layer.layerStyle.{kind}")
}

fn rgb(stops: &[(f32, Color)]) -> Vec<(f32, [u8; 4])> {
    stops.iter().map(|s| (s.0, s.1.to_rgba8())).collect()
}

fn record(g: &Glow) -> &GradientInterpolation {
    g.interpolation.as_ref().expect("a recorded method")
}

/// `method` is kept with the editable stops, and the render stops are those baked with it.
pub(super) fn takes_method_and_keeps_it(kind: &str) {
    let ends = [(0.0, [0, 0, 0, 255]), (1.0, [255, 255, 255, 255])];
    let mut baked = Vec::new();
    for method in METHODS {
        let mut s = session();
        s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "method": method})).unwrap();
        let g = glow_of(&s, kind);
        let FxPaint::Gradient(gr) = &g.paint else { panic!("{kind} {method}: a gradient glow") };
        assert_eq!(record(&g).method, method, "{kind}: the method is kept");
        assert_eq!(rgb(&record(&g).stops), ends, "{kind} {method}: the editable stops are the ones given");
        assert_eq!(gr.stops, photocraft_io::gradient_bake::bake_interpolation(record(&g)), "{kind} {method}: the render stops are the record baked");
        baked.push(rgb(&gr.stops));
    }
    assert_ne!(baked[0], baked[1], "{kind}: Perceptual and Linear give different curves");
    assert!(baked[0].len() > 2, "{kind}: a Perceptual black to white is not the two straight stops");

    // A later edit keeps the recorded method: new stops alone are baked with it.
    let mut s = session();
    s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "method": "perceptual", "smoothness": 40})).unwrap();
    replace(&mut s, kind, json!({"stops": [[0, "#ff0000"], [0.5, "#00ff00"], [1, "#0000ff"]]})).unwrap();
    let g = glow_of(&s, kind);
    assert_eq!((record(&g).method.as_str(), record(&g).smoothness, record(&g).stops.len()), ("perceptual", 40.0, 3), "{kind}");
    // `custom` drops the record and shows the editable stops as they are.
    replace(&mut s, kind, json!({"method": "custom"})).unwrap();
    let g = glow_of(&s, kind);
    assert!(g.interpolation.is_none(), "{kind}: custom has no record");
    let FxPaint::Gradient(gr) = &g.paint else { panic!("{kind}: still a gradient glow") };
    assert_eq!(gr.stops.len(), 3, "{kind}: the straight stops");
    // Without a method the stops are stored as given, as before.
    s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]]})).unwrap();
    assert!(glow_of(&s, kind).interpolation.is_none(), "{kind}: no method, no record");
    // A colour puts the colour glow back and drops the record.
    s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "method": "smooth"})).unwrap();
    replace(&mut s, kind, json!({"color": "#123456"})).unwrap();
    let g = glow_of(&s, kind);
    assert!(matches!(g.paint, FxPaint::Color(_)) && g.interpolation.is_none(), "{kind}: a colour glow has no record");
}

/// The Layer Style dialog's OK: `layer.layerStyle.replace` with the glow's own snapshot and the params it changed.
fn replace(s: &mut Session, kind: &str, params: Value) -> Result<Value> {
    let d = s.active().unwrap();
    let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
    let fx = l.effects.items.iter().find(|e| kind_of(e) == kind).cloned().unwrap();
    s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": kind, "params": params, "fx": serde_json::to_value(fx).unwrap()}]}))
}

/// One colour fading from opaque to transparent is stored as that colour, with or without a method.
pub(super) fn color_to_transparent_is_stored_as_the_colour(kind: &str) {
    for (hex, want) in [("#ffffff", [255, 255, 255]), ("#000000", [0, 0, 0]), ("#3366cc", [0x33, 0x66, 0xcc])] {
        for method in [None, Some("smooth"), Some("classic")] {
            let mut s = session();
            let mut p = json!({"stops": [[0, hex], [1, hex]], "opacityStops": [[0, 100], [1, 0]]});
            if let Some(m) = method {
                p["method"] = json!(m);
            }
            s.execute(&cmd(kind), p).unwrap();
            let g = glow_of(&s, kind);
            let FxPaint::Color(c) = g.paint else { panic!("{kind} {hex} {method:?}: stored as the colour, got {:?}", g.paint) };
            let [r, gr, b, _] = c.to_rgba8();
            assert_eq!([r, gr, b], want, "{kind} {method:?}");
            assert!(g.interpolation.is_none(), "{kind} {hex} {method:?}: a colour glow has no record");
        }
    }
    // The dialog's OK on an existing gradient glow, too.
    let mut s = session();
    s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "method": "smooth"})).unwrap();
    replace(&mut s, kind, json!({"stops": [[0, "#ff0000"], [1, "#ff0000"]], "opacityStops": [[0, 100], [1, 0]]})).unwrap();
    assert!(matches!(glow_of(&s, kind).paint, FxPaint::Color(_)), "{kind}: replaced by the colour");
}

/// Two colours, or a fade that is not exactly 100 → 0, stay a gradient.
pub(super) fn black_to_white_stays_a_gradient(kind: &str) {
    for p in [
        json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "opacityStops": [[0, 100], [1, 0]], "method": "smooth"}),
        json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "opacityStops": [[0, 100], [1, 0]]}),
        json!({"stops": [[0, "#000000"], [1, "#000000"]]}),
        json!({"stops": [[0, "#000000"], [1, "#000000"]], "opacityStops": [[0, 0], [1, 100]]}),
        json!({"stops": [[0, "#000000"], [1, "#000000"]], "opacityStops": [[0, 100], [0.5, 50], [1, 0]]}),
        json!({"stops": [[0, "#000000"], [1, "#000000"]], "opacityStops": [[0, 100], [1, 20]]}),
    ] {
        let mut s = session();
        s.execute(&cmd(kind), p.clone()).unwrap();
        assert!(matches!(glow_of(&s, kind).paint, FxPaint::Gradient(_)), "{kind}: {p} stays a gradient");
    }
}

/// `method` (or Smoothness, or halfway midpoints) without `stops` makes no gradient out of a colour glow.
pub(super) fn a_method_without_stops_on_a_colour_glow_is_ignored(kind: &str) {
    let mut s = session();
    s.execute(&cmd(kind), json!({"color": "#ff0000", "method": "perceptual", "smoothness": 50})).unwrap();
    let g = glow_of(&s, kind);
    assert!(matches!(g.paint, FxPaint::Color(_)) && g.interpolation.is_none(), "{kind}: still the colour");
    replace(&mut s, kind, json!({"method": "linear"})).unwrap();
    let g = glow_of(&s, kind);
    assert!(matches!(g.paint, FxPaint::Color(_)) && g.interpolation.is_none(), "{kind}: still the colour after the dialog's OK");
}

/// A `color` next to `method`, `smoothness` or `midpoints` is no gradient edit: the colour puts the colour glow back, as
/// before these keys existed.
pub(super) fn a_colour_next_to_interpolation_keys_puts_the_colour_back(kind: &str) {
    let mut s = session();
    s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "method": "smooth"})).unwrap();
    replace(&mut s, kind, json!({"color": "#123456", "method": "smooth", "smoothness": 30})).unwrap();
    let g = glow_of(&s, kind);
    assert!(g.interpolation.is_none(), "{kind}: a colour glow has no record");
    let FxPaint::Color(c) = g.paint else { panic!("{kind}: the colour glow is back, got {:?}", g.paint) };
    assert_eq!(&c.to_rgba8()[..3], &[0x12, 0x34, 0x56], "{kind}");
}

/// Custom brings the transparency stops the record held back with its colour stops, unless the command gives new ones.
pub(super) fn custom_brings_the_recorded_transparency_back(kind: &str) {
    let linear = || {
        let mut s = session();
        s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "opacityStops": [[0, 100], [1, 40]], "method": "linear"})).unwrap();
        s
    };
    let mut s = linear();
    let recorded = record(&glow_of(&s, kind)).opacity_stops.clone();
    assert_eq!(recorded.len(), 2, "{kind}: the record holds the editable transparency");
    replace(&mut s, kind, json!({"method": "custom"})).unwrap();
    let g = glow_of(&s, kind);
    let FxPaint::Gradient(gr) = &g.paint else { panic!("{kind}: still a gradient glow") };
    assert!(g.interpolation.is_none(), "{kind}: custom has no record");
    assert_eq!(gr.opacity_stops, recorded, "{kind}: the editable transparency is back");
    // New transparency stops given with Custom win.
    let mut s = linear();
    replace(&mut s, kind, json!({"method": "custom", "opacityStops": [[0, 100], [1, 70]]})).unwrap();
    let FxPaint::Gradient(gr) = glow_of(&s, kind).paint else { panic!("{kind}: still a gradient glow") };
    assert!((gr.opacity_stops[1].1 - 0.7).abs() < 1e-4, "{kind}: {:?}", gr.opacity_stops);
}

/// `replace` over the glow as it is, with `edit` applied to the `fx` snapshot the dialog would send.
fn replace_with_fx(s: &mut Session, kind: &str, params: Value, edit: impl FnOnce(&mut Glow)) -> Result<Value> {
    let d = s.active().unwrap();
    let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
    let mut glow = glow_in(&d.doc, kind);
    edit(&mut glow);
    let fx = l.effects.items.iter().find(|e| kind_of(e) == kind).cloned().map(|mut e| {
        if let Effect::OuterGlow(g) | Effect::InnerGlow(g) = &mut e {
            *g = glow;
        }
        e
    });
    s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": kind, "params": params, "fx": serde_json::to_value(fx.unwrap()).unwrap()}]}))
}

/// A `midpoints` that is no list of numbers is refused next to a colour too; a well-formed one is ignored there, as
/// `method` and `smoothness` are.
pub(super) fn a_malformed_midpoints_next_to_a_colour_is_refused(kind: &str) {
    let mut s = session();
    s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "method": "smooth"})).unwrap();
    let before = glow_of(&s, kind);
    for midpoints in [json!("half"), json!([2.0]), json!(["x"])] {
        let p = json!({"color": "#123456", "midpoints": midpoints});
        assert!(s.execute(&cmd(kind), p.clone()).is_err(), "{kind}: {p} is refused");
        assert_eq!(glow_of(&s, kind), before, "{kind}: {p} changed nothing");
    }
    s.execute(&cmd(kind), json!({"color": "#123456", "midpoints": [0.5, 0.5, 0.5]})).unwrap();
    assert!(matches!(glow_of(&s, kind).paint, FxPaint::Color(_)), "{kind}: the colour puts the colour glow back");
}

/// Custom keeps the baked transparency when the record's transparency midpoints are off the middle: the editable stops
/// hold no midpoint, so restoring them would change the curve.
pub(super) fn custom_keeps_a_transparency_curve_with_a_moved_midpoint(kind: &str) {
    let mut s = session();
    s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "opacityStops": [[0, 100], [1, 40]], "method": "linear"})).unwrap();
    let baked = match &glow_of(&s, kind).paint {
        FxPaint::Gradient(g) => g.opacity_stops.clone(),
        FxPaint::Color(_) | FxPaint::Pattern { .. } => panic!("{kind}: a gradient glow"),
    };
    replace_with_fx(&mut s, kind, json!({"method": "custom"}), |g| {
        if let Some(source) = &mut g.interpolation {
            source.opacity_midpoints = vec![0.25];
        }
    })
    .unwrap();
    let g = glow_of(&s, kind);
    let FxPaint::Gradient(gr) = &g.paint else { panic!("{kind}: still a gradient glow") };
    assert!(g.interpolation.is_none(), "{kind}: custom has no record");
    assert_eq!(gr.opacity_stops, baked, "{kind}: the baked transparency stays");
}

/// Transparency stops that differ from the recorded ones are a new curve and drop the record's transparency midpoints;
/// the same stops leave them alone.
pub(super) fn new_transparency_stops_drop_the_recorded_transparency_midpoints(kind: &str) {
    let mut s = session();
    s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "opacityStops": [[0, 100], [1, 40]], "method": "linear"})).unwrap();
    let with_midpoint = |g: &mut Glow| {
        if let Some(source) = &mut g.interpolation {
            source.opacity_midpoints = vec![0.25];
        }
    };
    replace_with_fx(&mut s, kind, json!({"opacityStops": [[0, 100], [1, 40]]}), with_midpoint).unwrap();
    assert_eq!(record(&glow_of(&s, kind)).opacity_midpoints, vec![0.25], "{kind}: the same stops keep the midpoint");
    replace_with_fx(&mut s, kind, json!({"opacityStops": [[0, 100], [1, 20]]}), with_midpoint).unwrap();
    assert!(record(&glow_of(&s, kind)).opacity_midpoints.is_empty(), "{kind}: new stops start halfway");
}

/// A `color` that does not parse, next to a method, changes nothing: it is no gradient edit either.
pub(super) fn an_unparsable_colour_next_to_a_method_changes_nothing(kind: &str) {
    let mut s = session();
    s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "method": "linear"})).unwrap();
    let before = glow_of(&s, kind);
    replace(&mut s, kind, json!({"color": "#abc", "method": "smooth"})).unwrap();
    assert_eq!(glow_of(&s, kind), before, "{kind}: the method next to a bad colour is not applied");
}

/// A recorded midpoint off the middle keeps a one-colour fade a gradient when the method is chosen again.
pub(super) fn a_recorded_midpoint_keeps_a_fade_a_gradient(kind: &str) {
    let mut s = session();
    let fade = json!({"stops": [[0, "#ff0000"], [1, "#ff0000"]], "opacityStops": [[0, 100], [1, 0]], "method": "smooth", "midpoints": [0.3]});
    s.execute(&cmd(kind), fade).unwrap();
    assert!(
        matches!(glow_of(&s, kind).paint, FxPaint::Gradient(_)) && !record(&glow_of(&s, kind)).midpoints.is_empty(),
        "{kind}: a moved midpoint keeps the gradient"
    );
    replace(&mut s, kind, json!({"method": "smooth"})).unwrap();
    let g = glow_of(&s, kind);
    assert!(matches!(g.paint, FxPaint::Gradient(_)), "{kind}: still a gradient");
    assert!(!record(&g).midpoints.is_empty(), "{kind}: with its midpoint");
}

/// Rule 9: malformed gradient params are an error and leave the glow as it was.
pub(super) fn bad_method_or_midpoints_are_refused_and_change_nothing(kind: &str) {
    let mut s = session();
    s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "method": "smooth"})).unwrap();
    let before = glow_of(&s, kind);
    for p in [
        json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "method": "smooth", "midpoints": [0.5, 0.5]}),
        json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "method": "smooth", "midpoints": "half"}),
        json!({"stops": [[0, "#000000"]], "method": "smooth"}),
    ] {
        assert!(replace(&mut s, kind, p.clone()).is_err(), "{kind}: {p} is refused by the dialog's OK");
        assert_eq!(glow_of(&s, kind), before, "{kind}: {p} changed nothing");
        assert!(s.execute(&cmd(kind), p.clone()).is_err(), "{kind}: {p} is refused");
        assert_eq!(glow_of(&s, kind), before, "{kind}: {p} changed nothing");
    }
    // A midpoint off the middle needs a method to bake it: refused on a glow without one.
    assert!(s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "midpoints": [0.3]})).is_err(), "{kind}: midpoints without a method");
    assert_eq!(glow_of(&s, kind), before, "{kind}: the refused midpoints changed nothing");
    // Also when the gradient is one colour fading out, which would otherwise be stored as the colour.
    let fade = json!({"stops": [[0, "#ff0000"], [1, "#ff0000"]], "opacityStops": [[0, 100], [1, 0]], "midpoints": [0.3]});
    assert!(s.execute(&cmd(kind), fade).is_err(), "{kind}: midpoints without a method on a fade");
    assert_eq!(glow_of(&s, kind), before, "{kind}: the refused fade changed nothing");
    // A list that is not one per segment is refused on a one-colour fade too, not dropped when the fade becomes the colour.
    for midpoints in [json!([0.5, 0.5]), json!([0.3, 0.3])] {
        let fade = json!({"stops": [[0, "#ff0000"], [1, "#ff0000"]], "opacityStops": [[0, 100], [1, 0]], "method": "smooth", "midpoints": midpoints});
        assert!(s.execute(&cmd(kind), fade.clone()).is_err(), "{kind}: {fade} is refused");
        assert!(replace(&mut s, kind, fade.clone()).is_err(), "{kind}: {fade} is refused by the dialog's OK");
        assert_eq!(glow_of(&s, kind), before, "{kind}: {fade} changed nothing");
    }
    // A method that is not a string or not a known name is no method, as for a Gradient Overlay: no panic, no record
    // change on an edit.
    for method in [json!(3), json!(null), json!(["smooth"]), json!("zigzag"), json!("")] {
        replace(&mut s, kind, json!({"method": method})).unwrap();
        assert_eq!(glow_of(&s, kind), before, "{kind}: method {method} changed nothing");
    }
}

/// Stops, transparency stops and Method come back from a PSD; a colour glow stays a colour.
pub(super) fn gradient_and_method_survive_psd(kind: &str) {
    for depth in [8, 16, 32] {
        for method in METHODS {
            let mut s = session_at(depth);
            s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [0.25, "#ff8000"], [1, "#ffffff"]], "opacityStops": [[0, 100], [1, 40]], "method": method}))
                .unwrap();
            let saved = glow_of(&s, kind);
            let bytes = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
            let back = glow_in(&photocraft_io::import("glow.psd", &bytes).unwrap().document, kind);
            let (FxPaint::Gradient(a), FxPaint::Gradient(b)) = (&saved.paint, &back.paint) else { panic!("{kind} {method} {depth}: gradient glows") };
            let near =
                |x: &[(f32, f32)], y: &[(f32, f32)]| x.len() == y.len() && x.iter().zip(y).all(|(x, y)| (x.0 - y.0).abs() < 1e-3 && (x.1 - y.1).abs() < 1e-3);
            assert_eq!(record(&back).method, method, "{kind} {depth}-bit: the method");
            assert_eq!(rgb(&record(&back).stops), rgb(&record(&saved).stops), "{kind} {method} {depth}-bit: the editable colour stops");
            assert_eq!(record(&back).smoothness, record(&saved).smoothness, "{kind} {method} {depth}-bit: Smoothness");
            assert!(
                near(&record(&back).opacity_stops, &[(0.0, 1.0), (1.0, 0.4)]),
                "{kind} {method} {depth}-bit: the editable transparency {:?}",
                record(&back).opacity_stops
            );
            assert_eq!(rgb(&b.stops), rgb(&a.stops), "{kind} {method} {depth}-bit: the render stops");
            assert!(near(&b.opacity_stops, &a.opacity_stops), "{kind} {method} {depth}-bit: the transparency {:?} vs {:?}", b.opacity_stops, a.opacity_stops);
        }
    }
    let mut s = session();
    s.execute(&cmd(kind), json!({"color": "#ff8000"})).unwrap();
    let bytes = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
    let back = glow_in(&photocraft_io::import("glow.psd", &bytes).unwrap().document, kind);
    assert!(matches!(back.paint, FxPaint::Color(_)) && back.interpolation.is_none(), "{kind}: a colour glow stays a colour");
}

/// The whole glow, record included, comes back from a `.pcraft`.
pub(super) fn gradient_and_method_survive_pcraft(kind: &str) {
    for depth in [8, 16, 32] {
        for method in METHODS {
            let mut s = session_at(depth);
            s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [0.25, "#ff8000"], [1, "#ffffff"]], "opacityStops": [[0, 100], [1, 40]], "method": method}))
                .unwrap();
            let saved = glow_of(&s, kind);
            assert_eq!(record(&saved).method, method);
            let bytes = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
            assert_eq!(glow_in(&photocraft_format::load_from_bytes(&bytes).unwrap(), kind), saved, "{kind} {method} {depth}-bit");
        }
    }
}

/// A glow saved before the field existed loads with no record, and one without a record is written without the key.
pub(super) fn an_old_pcraft_glow_without_the_field_loads(kind: &str) {
    let mut s = session();
    s.execute(&cmd(kind), json!({"stops": [[0, "#000000"], [1, "#ffffff"]]})).unwrap();
    let fx = {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().effects.items.iter().find(|e| kind_of(e) == kind).cloned().unwrap()
    };
    let old = serde_json::to_value(&fx).unwrap();
    assert!(!old.to_string().contains("interpolation"), "{kind}: no key without a record: {old}");
    assert_eq!(serde_json::from_value::<Effect>(old).unwrap(), fx, "{kind}: the old shape loads");
}

/// A gradient glow with a method is drawn with its gradient at every bit depth.
pub(super) fn a_method_glow_is_drawn_at_every_depth(kind: &str) {
    for depth in [8, 16, 32] {
        let mut s = session_at(depth);
        let render = |s: &Session| {
            let d = &s.active().unwrap().doc;
            photocraft_compose::render(d, d.bounds()).into_px()
        };
        let plain = render(&s);
        s.execute(&cmd(kind), json!({"size": 14, "opacity": 100, "blend": "normal", "stops": [[0, "#ff0000"], [1, "#ff0000"]], "method": "perceptual"}))
            .unwrap();
        assert!(glow_of(&s, kind).interpolation.is_some());
        let red = render(&s);
        // Just outside the rectangle's top edge (row 25) for the outer glow, just inside it for the inner one.
        let at = if kind == "outerGlow" { 23 * 120 + 60 } else { 27 * 120 + 60 };
        assert!(red[at][0] > plain[at][0] + 0.1 && red[at][0] > red[at][2], "{kind} {depth}-bit: the glow is red here: {:?} (was {:?})", red[at], plain[at]);
    }
}
