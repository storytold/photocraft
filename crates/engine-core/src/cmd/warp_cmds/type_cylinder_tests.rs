//! #28577: a Cylinder on a type layer. The command takes its values in document pixels, the layer
//! stores them over its text box and stays live type.

use super::*;
use photocraft_doc::TextLayer;
use photocraft_geom::Affine;

/// A document with the type layer "WARP TEXT" under `matrix`.
fn type_session(matrix: [f64; 6]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 500})).unwrap();
    s.execute("type.create", json!({"x": 0, "y": 0, "text": "WARP TEXT", "size": 72})).unwrap();
    s.edit("place", |doc, id| {
        let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
        let Some(LayerContent::Text(t)) = doc.layer_mut(id.unwrap()).map(|l| &mut l.content) else { panic!("type") };
        t.transform = Affine { m: matrix };
        crate::type_cmds::refresh_at(dpi, format, t);
        Ok(())
    })
    .unwrap();
    s
}

fn text(s: &Session) -> &TextLayer {
    let st = s.active().unwrap();
    let LayerContent::Text(t) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("still type") };
    t
}

fn text_box(s: &Session) -> [f64; 4] {
    let layout = photocraft_text::shared().lock().unwrap().layout(text(s), 72.0);
    photocraft_text::render::warp_box(&layout, text(s)).unwrap().map(f64::from)
}

fn doc_box(s: &Session) -> [f64; 4] {
    rect_f(type_warp_box(&s.active().unwrap().doc, text(s)).unwrap().doc)
}

/// The cylinder over the box `b` with the front dipping by `depth` of the half axis.
fn over(b: [f64; 4], depth: f64) -> [f64; 7] {
    [b[0], b[3], b[2], b[1], depth, depth, 0.9]
}

fn near(a: &[f64], b: &[f64], tol: f64) {
    assert!(a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol), "{a:?} vs {b:?}");
}

#[test]
fn a_cylinder_over_the_text_box_is_stored_as_the_text_box() {
    let mut s = type_session([1.0, 0.0, 0.0, 1.0, 100.0, 250.0]);
    let (flat, steps) = (text(&s).cache.clone().unwrap().content_bounds(), s.active().unwrap().history.past_len());
    let values = over(doc_box(&s), 0.5);
    let r = s.execute("edit.transform.warp", json!({"style": "cylinder", "values": values})).unwrap();
    assert_eq!(r["changed"], true);
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    let [l, t, r, b] = text_box(&s);
    let w = text(&s).warp.clone().unwrap();
    assert_eq!((w.style.as_str(), w.horizontal), ("warpCylinder", true));
    near(&w.values[..4], &[l, b, r, t], 1e-6);
    // The glyphs run round the front: they dip down, between the same silhouettes.
    let bent = text(&s).cache.clone().unwrap().content_bounds();
    assert!(bent.y1 > flat.y1 + 50, "{bent:?} vs {flat:?}");
    assert!(bent.x0 >= 99 && f64::from(bent.x1) <= doc_box(&s)[2] + 1.0, "{bent:?}");
    // Untouched it is no step; editing the text keeps the values.
    let shown = type_cylinder_doc_space(&s.active().unwrap().doc, text(&s)).unwrap();
    near(&shown.values, &values, 1e-6);
    let r = s.execute("edit.transform.warp", json!({"warp": shown})).unwrap();
    assert_eq!((r["changed"].clone(), s.active().unwrap().history.past_len()), (json!(false), steps + 1));
}

/// Scaled and mirrored type: what Warp mode shows again is what was committed, and the glyphs stay
/// on the cylinder's side of the text box whichever way the layer is mirrored.
#[test]
fn a_cylinder_follows_the_layers_scale_and_mirror() {
    for m in [[1.0, 0.0, 0.0, 2.0, 100.0, 250.0], [-1.0, 0.0, 0.0, 1.0, 600.0, 250.0], [1.0, 0.0, 0.0, -1.0, 100.0, 150.0]] {
        let mut s = type_session(m);
        let b = doc_box(&s);
        // Off centre and with two depths, so a swapped side or edge shows.
        let values = [b[0], b[3], b[2] - 60.0, b[1], 0.6, 0.4, 0.9];
        s.execute("edit.transform.warp", json!({"style": "cylinder", "values": values})).unwrap();
        let shown = type_cylinder_doc_space(&s.active().unwrap().doc, text(&s)).unwrap();
        near(&shown.values, &values, 1e-6);
        let ink = text(&s).cache.clone().unwrap().content_bounds();
        assert!(f64::from(ink.x1) <= b[2] - 58.0, "{m:?}: inside the right silhouette: {ink:?} in {b:?}");
        assert!(f64::from(ink.y1) > b[3], "{m:?}: the front dips down: {ink:?} in {b:?}");
    }
}

#[test]
fn a_cylinder_that_cannot_bend_the_type_is_refused() {
    let mut s = type_session([1.0, 0.0, 0.0, 1.0, 100.0, 250.0]);
    let steps = s.active().unwrap().history.past_len();
    let flat = text(&s).cache.clone().unwrap().content_bounds();
    // Too far out, or too large to paint: refused, not stored flat or blank.
    for size in [1e12, 1e5] {
        let far = [0.0, size, size, 0.0, 0.5, 0.5, 0.9];
        assert!(s.execute("edit.transform.warp", json!({"style": "cylinder", "values": far})).is_err());
        assert!(text(&s).warp.is_none());
        assert_eq!(text(&s).cache.clone().unwrap().content_bounds(), flat);
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
}

/// A PSD can carry a bend beside a Cylinder's values. Nothing draws it, so it makes no difference.
#[test]
fn a_cylinder_with_an_unused_bend_is_unchanged_when_applied_again() {
    let mut s = type_session([1.0, 0.0, 0.0, 1.0, 100.0, 250.0]);
    let values = over(doc_box(&s), 0.5);
    s.execute("edit.transform.warp", json!({"style": "cylinder", "values": values})).unwrap();
    s.edit("bend", |doc, id| {
        let Some(LayerContent::Text(t)) = doc.layer_mut(id.unwrap()).map(|l| &mut l.content) else { panic!("type") };
        t.warp.as_mut().unwrap().value = 50.0;
        Ok(())
    })
    .unwrap();
    let (before, steps) = (text(&s).warp.clone(), s.active().unwrap().history.past_len());
    let r = s.execute("edit.transform.warp", json!({"style": "cylinder", "values": values})).unwrap();
    assert_eq!((r["changed"].clone(), s.active().unwrap().history.past_len()), (json!(false), steps));
    assert_eq!(text(&s).warp, before);
}

/// The lock is what stops the warp, so it is what the error names, also for a cylinder that can't be stored
/// or is too large to draw.
#[test]
fn a_locked_type_layer_reports_the_lock_before_the_cylinders_size() {
    let mut s = type_session([1.0, 0.0, 0.0, 1.0, 100.0, 250.0]);
    s.edit("lock", |doc, id| {
        doc.layer_mut(id.unwrap()).unwrap().locks.position = true;
        Ok(())
    })
    .unwrap();
    let steps = s.active().unwrap().history.past_len();
    for values in [over(doc_box(&s), 0.5), [0.0, 1e5, 1e5, 0.0, 0.5, 0.5, 0.9], [0.0, 1e12, 1e12, 0.0, 0.5, 0.5, 0.9]] {
        let err = s.execute("edit.transform.warp", json!({"style": "cylinder", "values": values})).unwrap_err().to_string();
        assert!(err.contains("is locked"), "{err}");
        assert!(text(&s).warp.is_none());
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
}

/// Warp Text can keep a layer's cylinder but not make one.
#[test]
fn warp_text_keeps_a_cylinder_and_makes_none() {
    let mut s = type_session([1.0, 0.0, 0.0, 1.0, 100.0, 250.0]);
    assert!(s.execute("type.warpText", json!({"style": "cylinder"})).is_err());
    assert!(text(&s).warp.is_none());
    let values = over(doc_box(&s), 0.5);
    s.execute("edit.transform.warp", json!({"style": "cylinder", "values": values})).unwrap();
    let before = text(&s).warp.clone();
    let (id, steps) = (s.active().unwrap().active_layer.unwrap().0, s.active().unwrap().history.past_len());
    s.execute("type.warpText", json!({"style": "cylinder", "bend": 10})).unwrap();
    assert_eq!(text(&s).warp, before);
    assert_eq!(s.active().unwrap().history.past_len(), steps, "nothing changed");
    // With another layer selected too, each keeps what it has.
    let other = s.execute("type.create", json!({"x": 10, "y": 80, "text": "ARC", "size": 40})).unwrap()["layer"].clone();
    s.execute("type.warpText", json!({"style": "arc", "bend": 20})).unwrap();
    s.execute("type.warpText", json!({"layers": [id, other], "style": "cylinder"})).unwrap();
    assert!(text(&s).warp.as_ref().is_some_and(|w| w.style == "warpArc"));
    s.execute("layer.select", json!({"layer": id})).unwrap();
    assert_eq!(text(&s).warp, before);
    s.execute("type.warpText", json!({"style": "arc", "bend": 10})).unwrap();
    assert!(text(&s).warp.as_ref().is_some_and(|w| w.style == "warpArc" && w.values.is_empty()));
}

/// The arrow keys' `move` comes with the cylinder in one step: the values are read before the move, so both the
/// type and its cylinder land `move` further on. A move alone keeps the stored cylinder and moves it too.
#[test]
fn a_cylinder_moves_with_its_type_in_one_step() {
    let mut s = type_session([1.0, 0.0, 0.0, 1.0, 100.0, 250.0]);
    let values = over(doc_box(&s), 0.5);
    let shown = |s: &Session| type_cylinder_doc_space(&s.active().unwrap().doc, text(s)).unwrap().values;
    let by = |v: &[f64], x: f64, y: f64| [v[0] + x, v[1] + y, v[2] + x, v[3] + y, v[4], v[5], v[6]];
    for (n, at) in [(1, [30.0, -20.0]), (2, [60.0, -40.0])] {
        let (steps, now) = (s.active().unwrap().history.past_len(), by(&values, at[0] - 30.0, at[1] + 20.0));
        let ink = text(&s).cache.clone().unwrap().content_bounds();
        s.execute("edit.transform.warp", json!({"style": "cylinder", "values": now, "move": [30, -20]})).unwrap();
        near(&shown(&s), &by(&values, at[0], at[1]), 1e-6);
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "move {n} is one step");
        if n == 2 {
            let moved = text(&s).cache.clone().unwrap().content_bounds();
            assert_eq!((moved.x0 - ink.x0, moved.y0 - ink.y0), (30, -20), "the drawn type moved whole");
        }
    }
}

/// Well-formed values that reach past the renderer's limit are refused for that, not for their number or order.
#[test]
fn a_cylinder_beyond_the_renderers_limit_is_refused_for_its_reach() {
    let mut s = type_session([1.0, 0.0, 0.0, 1.0, 100.0, 250.0]);
    let steps = s.active().unwrap().history.past_len();
    let err = s.execute("edit.transform.warp", json!({"style": "cylinder", "values": [0.0, 1e12, 1e12, 0.0, 0.5, 0.5, 0.9]})).unwrap_err().to_string();
    assert!(err.contains("reaches too far past the type"), "{err}");
    assert!(!err.contains("seven numbers"), "{err}");
    assert!(text(&s).warp.is_none());
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

/// Type is warped over its text box, so a `rect` that is empty or too large, or a layer with no pixels to bound, does
/// not stop the command.
#[test]
fn a_type_warp_does_not_depend_on_rect_or_the_layers_pixel_bounds() {
    let mut s = type_session([1.0, 0.0, 0.0, 1.0, 100.0, 250.0]);
    let values = over(doc_box(&s), 0.5);
    for rect in [json!([0, 0, 0, 0]), json!([0, 0, 200_000, 10])] {
        let r = s.execute("edit.transform.warp", json!({"style": "cylinder", "values": values, "rect": rect})).unwrap();
        assert!(r["changed"].is_boolean(), "{r}");
        assert!(text(&s).warp.as_ref().is_some_and(photocraft_text::warp::is_cylinder));
    }
    s.edit("clear", |doc, id| {
        let Some(LayerContent::Text(t)) = doc.layer_mut(id.unwrap()).map(|l| &mut l.content) else { panic!("type") };
        t.cache = None;
        Ok(())
    })
    .unwrap();
    s.execute("edit.transform.warp", json!({"style": "none"})).unwrap();
    assert!(text(&s).warp.is_none());
}
