use super::*;
use photocraft_algo::warp::warp_mesh_surface_with;

#[test]
fn a_warp_box_holding_the_whole_layer_gives_what_compositing_over_the_cleared_layer_did() {
    for depth in [8, 16, 32] {
        let s = session(depth);
        let st = s.active().unwrap();
        let l = st.doc.layer(st.active_layer.unwrap()).unwrap().clone();
        let surf = l.surface().unwrap().clone();
        let rect = surf.content_bounds();
        let w = Warp::preset(WarpStyle::Flag, 35.0, rect_f(rect));
        // What the warp built before the shortcut: the warp composited over the cleared layer.
        let map = |x: f64, y: f64| w.map(x, y);
        // With the kernel the layer's format gives the warp (#17577).
        let interp = photocraft_algo::warp::warp_interp(Interp::Bicubic, surf.format());
        let warped = warp_mesh_surface_with(&surf, rect, &map, Fold::IN_PLACE, interp, &Interrupt::NONE).unwrap();
        let mut want = surf.clone();
        crate::pixels::try_clear_surface(&mut want, rect, None).unwrap();
        crate::transform_cmds::composite_over(&mut want, &warped);
        want.prune();
        let mut got = l.clone();
        warp_layer(None, Locks::default(), &mut got, &w, rect, (Interp::Bicubic, Outline::Antialiased), None, &Interrupt::NONE).unwrap();
        let got = got.surface().unwrap();
        let b = want.content_bounds();
        assert_eq!(got.content_bounds(), b, "depth {depth}");
        let (g, wv) = (got.read_region(b), want.read_region(b));
        // Exact at 8 and 16 bits. At 32 the composite's `t·a / a` rounds a few values by an
        // ulp; the shortcut keeps the warp's own.
        let tol = if depth == 32 { 1e-6 } else { 0.0 };
        let worst = g.iter().zip(&wv).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(worst <= tol, "depth {depth}: off by {worst}");
    }
}

fn session(depth: u64) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        let surf = l.surface_mut().unwrap();
        for y in 10..40 {
            for x in 10..60 {
                let v = ((x * 3 + y * 5) % 11) as f32 / 10.0;
                surf.write_pixel(x, y, &[v, 1.0 - v, 0.5, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn active_surface(s: &Session) -> Surface {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone()
}

/// Warp on type sets its Warp Text (#3004): the layer stays type, one step; a custom mesh is
/// refused rather than rasterizing.
#[test]
fn warp_style_on_type_is_warp_text() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("type.create", json!({"x": 10, "y": 60, "text": "Hi"})).unwrap();
    let n = s.active().unwrap().history.past_len();
    s.execute("edit.transform.warp", json!({"style": "arc", "bend": 30})).unwrap();
    let st = s.active().unwrap();
    let LayerContent::Text(t) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("type") };
    assert_eq!(t.warp.as_ref().map(|w| (w.style.as_str(), w.value)), Some(("warpArc", 30.0)));
    assert_eq!(st.history.past_len(), n + 1);
    let mesh = BezierMesh::identity([0.0, 0.0, 10.0, 10.0], 1, 1).map_points(|p| [p[0] * 2.0, p[1]]);
    assert!(s.execute("edit.transform.warp", json!({"warp": Warp::custom(mesh, [0.0, 0.0, 10.0, 10.0])})).is_err());
}

/// A linked mask follows the type layer into Warp Text. This changes a replaceable
/// text style, so editing or removing the style must not bake it into the mask.
/// A selection isolates the same mask and uses the ordinary scalar Warp instead.
#[test]
fn linked_type_mask_follows_warp_text_unless_isolated() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("type.create", json!({"x": 10, "y": 60, "text": "Hi"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("pattern", |doc, _| {
        let mask = doc.layer_mut(id).unwrap().mask.as_mut().unwrap();
        assert!(mask.linked);
        mask.surface.fill_rect(Rect::new(12, 30, 30, 50), &[0.0]);
        Ok(())
    })
    .unwrap();
    let layer = |s: &Session| s.active().unwrap().doc.layer(id).unwrap().clone();
    let before = layer(&s);
    let params = json!({"target":"mask","style":"arc","bend":45,"rect":[5,20,60,70]});
    s.execute("edit.transform.warp", params.clone()).unwrap();
    assert!(matches!(layer(&s).content, LayerContent::Text(t) if t.warp.is_some()));
    assert_eq!(layer(&s).mask, before.mask);
    s.execute("edit.transform.warp", json!({"target":"mask","style":"none","rect":[5,20,60,70]})).unwrap();
    assert!(matches!(layer(&s).content, LayerContent::Text(t) if t.warp.is_none()));
    assert_eq!(layer(&s).mask, before.mask);

    s.execute("select.rect", json!({"x":5,"y":20,"width":55,"height":50})).unwrap();
    let before = layer(&s);
    s.execute("edit.transform.warp", params).unwrap();
    assert_eq!(layer(&s).content, before.content);
    assert_ne!(layer(&s).mask, before.mask);
    assert!(s.undo());
    assert_eq!(layer(&s), before);
}

/// A style at Bend, H and V 0 takes a stored Warp Text off (#12499): over type the bar offers no
/// None, so this is how the warp is removed. On unwarped type it changes nothing.
#[test]
fn an_unbent_style_on_type_removes_its_warp_text() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("type.create", json!({"x": 10, "y": 60, "text": "Hi"})).unwrap();
    let warp = |s: &crate::Session| {
        let st = s.active().unwrap();
        let LayerContent::Text(t) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("type") };
        t.warp.clone()
    };
    let r = s.execute("edit.transform.warp", json!({"style": "arc", "bend": 0})).unwrap();
    assert_eq!(r["changed"], false, "unwarped type stays as it is");
    s.execute("edit.transform.warp", json!({"style": "flag", "bend": 30})).unwrap();
    assert!(warp(&s).is_some());
    let n = s.active().unwrap().history.past_len();
    s.execute("edit.transform.warp", json!({"style": "flag", "bend": 0})).unwrap();
    assert!(warp(&s).is_none(), "the Warp Text is off");
    assert_eq!(s.active().unwrap().history.past_len(), n + 1, "in one step");
}

/// A `move` with the Warp Text is one step whatever the history holds (#27831): with only one past state kept, Undo
/// still takes both back. Other layers and fractions are refused.
#[test]
fn a_type_warp_with_a_move_is_one_step_in_a_full_history() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("type.create", json!({"x": 10, "y": 60, "text": "Hi"})).unwrap();
    s.active_mut().unwrap().history.max_states = 2;
    let look = |s: &crate::Session| {
        let st = s.active().unwrap();
        let LayerContent::Text(t) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("type") };
        (t.transform.m, t.warp.clone())
    };
    let before = look(&s);
    s.execute("edit.transform.warp", json!({"style": "flag", "bend": 30, "move": [3, -2]})).unwrap();
    let after = look(&s);
    assert_eq!((after.0[4] - before.0[4], after.0[5] - before.0[5]), (3.0, -2.0));
    assert_eq!(after.1.as_ref().map(|w| (w.style.as_str(), w.value)), Some(("warpFlag", 30.0)), "the style and bend come with the move");
    assert!(s.undo());
    assert_eq!(look(&s), before);
    assert!(s.execute("edit.transform.warp", json!({"style": "flag", "bend": 30, "move": [0.5, 0]})).is_err());
    assert!(s.execute("edit.transform.warp", json!({"style": "flag", "bend": 30, "move": [3e10, 0]})).is_err());
    assert_eq!(look(&s), before, "refused moves change nothing");
    // Whole numbers sent as JSON floats move like integers, as `layer.translate`'s offsets do.
    s.execute("edit.transform.warp", json!({"style": "flag", "bend": 30, "move": [3.0, -2.0]})).unwrap();
    let floated = look(&s);
    assert_eq!((floated.0[4] - before.0[4], floated.0[5] - before.0[5]), (3.0, -2.0));
    assert_eq!(floated.1, after.1, "the float move stores the same Warp Text");
    let mut pixels = session(8);
    assert!(pixels.execute("edit.transform.warp", json!({"style": "arc", "bend": 30, "move": [3, 0]})).is_err());
    let before = pixels.active().unwrap().doc.clone();
    let isolated = json!({"target":{"color":0}, "style":"arc", "bend":30, "move":[3,0]});
    assert!(pixels.execute("edit.transform.warp", isolated).is_err());
    assert_eq!(pixels.active().unwrap().doc, before);
}

/// The move of a type warp is `layer.translate`'s: a hidden layer is refused it, and nothing changes. Its Warp Text alone
/// is still set.
#[test]
fn a_type_warp_with_a_move_is_refused_on_a_hidden_layer() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("type.create", json!({"x": 10, "y": 60, "text": "Hi"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.hideLayers", json!({"layer": id.0})).unwrap();
    let n = s.active().unwrap().history.past_len();
    assert!(s.execute("layer.translate", json!({"layer": id.0, "dx": 3, "dy": 0})).is_err(), "a direct move is refused");
    assert!(s.execute("edit.transform.warp", json!({"layer": id.0, "style": "flag", "bend": 30, "move": [3, 0]})).is_err());
    assert_eq!(s.active().unwrap().history.past_len(), n, "no step");
    s.execute("edit.transform.warp", json!({"layer": id.0, "style": "flag", "bend": 30})).unwrap();
}

/// The seven values of a cylinder over the session's painted box (x 10..60, y 10..40).
const CYL: [f64; 7] = [10.0, 40.0, 60.0, 10.0, 0.3, 0.3, 0.5];

/// `style: "cylinder"` takes its seven values (#4112); anything that isn't a horizontal
/// cylinder is refused, never a silent no-op, and the layer is left alone.
#[test]
fn cylinder_style_needs_its_values() {
    let mut s = session(8);
    let before = active_surface(&s);
    for p in [
        json!({"style": "cylinder"}),
        json!({"style": "cylinder", "values": [10, 40, 60, 10, 0.3, 0.3]}),
        json!({"style": "cylinder", "values": [60, 40, 10, 10, 0.3, 0.3, 0.5]}),
        json!({"style": "cylinder", "values": [10, 40, 60, 10, 0.3, 0.3, "x"]}),
        json!({"style": "cylinder", "values": "seven"}),
        json!({"style": "cylinder", "values": CYL, "vertical": true}),
        json!({"style": "cylinder", "values": CYL, "hDistort": 10}),
        json!({"warp": {"style": "cylinder", "bounds": [10.0, 10.0, 60.0, 40.0]}}),
        json!({"warp": {"style": "cylinder", "values": CYL, "bounds": [10.0, 10.0, 60.0, 40.0], "vertical": true}}),
        json!({"warp": {"style": "cylinder", "values": CYL, "bounds": [10.0, 10.0, 60.0, 40.0], "hDistort": 10.0}}),
        json!({"warp": {"style": "cylinder", "values": CYL, "bounds": [10.0, 10.0, 60.0, 40.0], "vDistort": -5.0}}),
    ] {
        let e = s.execute("edit.transform.warp", p.clone()).unwrap_err().to_string();
        assert!(e.contains("cylinder"), "{p}: {e}");
    }
    assert_eq!(active_surface(&s), before);
    // On type a cylinder needs its values as well.
    s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hi"})).unwrap();
    assert!(s.execute("edit.transform.warp", json!({"style": "cylinder"})).is_err());
}

#[path = "type_cylinder_tests.rs"]
mod type_cylinder_tests;

#[test]
fn cylinder_warps_pixels_at_every_depth() {
    for depth in [8u64, 16, 32] {
        let mut s = session(depth);
        let r = s.execute("edit.transform.warp", json!({"style": "cylinder", "values": CYL})).unwrap();
        assert_eq!(r["changed"], true, "{depth}");
        let after = active_surface(&s);
        let b = after.content_bounds();
        // Between the silhouettes, the edges bowed down by the ellipses.
        assert!(b.x0 >= 9 && b.x1 <= 61 && b.y0 >= 9 && b.y1 > 40, "{depth}: {b:?}");
        // The same cylinder as a full warp object (its mesh rebuilt from the values) agrees.
        let mut t = session(depth);
        let w = Warp::cylinder(&CYL, [10.0, 10.0, 60.0, 40.0]).unwrap();
        let mut garbled = w.clone();
        garbled.mesh = None;
        t.execute("edit.transform.warp", json!({"warp": garbled})).unwrap();
        assert_eq!(active_surface(&t), after, "{depth}");
    }
}

/// On a smart object the cylinder is stored in source space: still a cylinder (so it goes to
/// PSD as one) when the placement only scales and moves, its mesh when it rotates.
#[test]
fn smart_object_cylinder_is_stored_in_source_space() {
    let stored = |s: &Session| {
        let st = s.active().unwrap();
        let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("smart") };
        sm.warp.clone().unwrap()
    };
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("layer.smartObjects.warp", json!({"style": "cylinder", "values": CYL, "rect": [10, 10, 60, 40]})).unwrap();
    let w = stored(&s);
    assert_eq!(w.style, WarpStyle::Cylinder);
    let LayerContent::Smart(sm) = &s.active().unwrap().doc.layers[1].content else { panic!("smart") };
    let inv = crate::smart_cmds::placement(sm).inverse().unwrap();
    let src = |x: f64, y: f64| inv.apply(x, y);
    let ((l, t), (r, bt)) = (src(10.0, 10.0), src(60.0, 40.0));
    for (a, b) in w.values.iter().zip([l, bt, r, t, 0.3, 0.3, 0.5]) {
        assert!((a - b).abs() < 1e-9, "{:?}", w.values);
    }
    // Twice as wide: the silhouettes double, the ellipses' depth (in half axes) halves.
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("edit.transform", json!({"scaleX": 200, "scaleY": 100})).unwrap();
    let wide = [-15.0, 40.0, 85.0, 10.0, 0.3, 0.3, 0.5];
    s.execute("layer.smartObjects.warp", json!({"style": "cylinder", "values": wide, "rect": [-15, 10, 85, 40]})).unwrap();
    let w = stored(&s);
    assert_eq!(w.style, WarpStyle::Cylinder);
    assert!((w.values[4] - 0.6).abs() < 1e-9 && (w.values[5] - 0.6).abs() < 1e-9, "{:?}", w.values);
    // The silhouettes land on the source's own edges (its contents span the scaled box).
    let LayerContent::Smart(sm) = &s.active().unwrap().doc.layers[1].content else { panic!("smart") };
    let inv = crate::smart_cmds::placement(sm).inverse().unwrap();
    assert!((w.values[0] - inv.apply(-15.0, 10.0).0).abs() < 1e-9 && (w.values[2] - inv.apply(85.0, 10.0).0).abs() < 1e-9, "{:?}", w.values);
    // Rotated: a custom mesh, fitted over the source box (#10325).
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("edit.transform", json!({"rotate": 30})).unwrap();
    s.execute("layer.smartObjects.warp", json!({"style": "cylinder", "values": CYL, "rect": [10, 10, 60, 40]})).unwrap();
    let w = stored(&s);
    assert_eq!(w.style, WarpStyle::Custom);
    // At least the 4x4 patches of the fit: a rotated layer that the fit doesn't follow closely
    // takes more.
    let n = w.mesh.as_ref().map(|m| (m.nx(), m.ny()));
    assert!(matches!(n, Some((x, y)) if x == y && x >= 13), "{n:?}");
}

/// A patch of the warp narrower than the spacing of the fit's even grid (two splits close together)
/// is still followed under a rotated placement.
#[test]
fn placed_warp_follows_a_narrow_patch_of_the_warp() {
    let (sin, cos) = 30.0f64.to_radians().sin_cos();
    let place = Homography([cos, -sin, 500.0 - 500.0 * (cos - sin), sin, cos, 500.0 - 500.0 * (sin + cos), 0.0, 0.0, 1.0]);
    let inv = place.inverse().unwrap();
    let b = [0.0, 0.0, 1000.0, 1000.0];
    let sc = [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]].map(|p| hom_apply(&inv, p));
    let sb = sc.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]);
    let knots = vec![0.0, 0.45, 0.47, 1.0];
    let mut mesh = BezierMesh::fit(&|u, v| [1000.0 * u, 1000.0 * v], knots.clone(), knots);
    // A control point inside the narrow middle patch.
    let inside = 4 * mesh.nx() + 4;
    mesh.points[inside][0] += 16.0;
    let w = Warp::custom(mesh, b);
    let stored = placed_warp(&w, &place, &inv, sb).unwrap();
    let src = hom_apply(&inv, [460.0, 460.0]);
    let at = stored.map(src[0], src[1]);
    let got = hom_apply(&place, [at.0, at.1]);
    let want = w.map(460.0, 460.0);
    let off = (want.0 - got[0]).hypot(want.1 - got[1]);
    assert!(off < 0.5, "off by {off} px");
}

/// The fit that keeps a rotated smart object's placement follows the document warp inside the
/// contents also on a layer of real size, where the warp's seams cross the fit's patches at an
/// angle (a cylinder's fold, the knots of a custom mesh): it takes more patches then, and puts
/// them where the error is.
#[test]
fn placed_warp_follows_the_document_warp_on_a_large_rotated_layer() {
    // The layer's side, the rotation, the error allowed (document pixels).
    for (side, degrees, allowed) in [(1000.0f64, 30.0f64, 1.0f64), (1000.0, 90.0, 1.0), (1000.0, 200.0, 1.0), (3000.0, 45.0, 4.0)] {
        {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let h = side / 2.0;
            let place = Homography([cos, -sin, 1.4 * side - h * (cos - sin), sin, cos, 1.4 * side - h * (sin + cos), 0.0, 0.0, 1.0]);
            let inv = place.inverse().unwrap();
            let corners = [[0.0, 0.0], [side, 0.0], [side, side], [0.0, side]].map(|p| hom_apply(&place, p));
            let b = corners.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]);
            let sc = [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]].map(|p| hom_apply(&inv, p));
            let sb = sc.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]);
            let cylinder = Warp::cylinder(&[b[0], b[3], b[2], b[1], 0.3, 0.3, 0.5], b).unwrap();
            // A custom mesh of 3x3 patches with an inner point dragged by 5% of the layer.
            let mut mesh = BezierMesh::identity(b, 3, 3);
            let size = (b[2] - b[0]).min(b[3] - b[1]);
            let knot = 3 * mesh.nx() + 3;
            mesh.points[knot][0] += 0.05 * size;
            mesh.points[knot][1] -= 0.05 * size;
            for w in [cylinder, Warp::custom(mesh, b)] {
                let stored = placed_warp(&w, &place, &inv, sb).unwrap();
                let mut worst = 0.0f64;
                for j in 0..=100 {
                    for i in 0..=100 {
                        let (x, y) = (i as f64 * side / 100.0, j as f64 * side / 100.0);
                        let p = hom_apply(&place, [x, y]);
                        let want = w.map(p[0], p[1]);
                        let at = stored.map(x, y);
                        let got = hom_apply(&place, [at.0, at.1]);
                        worst = worst.max((want.0 - got[0]).hypot(want.1 - got[1]));
                    }
                }
                assert!(worst < allowed, "{side} px at {degrees} degrees, {:?}: off by {worst} px", w.style);
            }
        }
    }
}

/// Warp mode shows a stored cylinder as a cylinder in document space (its handles edit the
/// seven values), and Enter commits it untouched: the smart object keeps its cylinder (else the
/// next PSD save writes no warp). The same holds for its mesh, which is what a rotated placement
/// shows and what Warp mode showed before it had a cylinder editor. A changed value stays a
/// cylinder; a moved mesh point makes it a custom warp.
#[test]
fn untouched_cylinder_committed_from_warp_mode_stays_a_cylinder() {
    for scale in [100, 150] {
        let mut s = session(8);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute("edit.transform", json!({"scaleX": scale, "scaleY": 100})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        let rect = warp_bounds(&s.active().unwrap().doc, s.active().unwrap().doc.layer(id).unwrap());
        let [x0, x1] = [f64::from(rect.x0), f64::from(rect.x1)];
        let values = [x0, 40.0, x1, 10.0, 0.3, 0.3, 0.5];
        s.execute("layer.smartObjects.warp", json!({"style": "cylinder", "values": values, "rect": [rect.x0, 10, rect.x1, 40]})).unwrap();
        let stored = |s: &Session| {
            let st = s.active().unwrap();
            let LayerContent::Smart(sm) = &st.doc.layer(id).unwrap().content else { panic!("smart") };
            sm.warp.clone().unwrap()
        };
        let cylinder = stored(&s);
        assert_eq!(cylinder.style, WarpStyle::Cylinder, "{scale}");
        let shown = smart_warp_doc_space(s.active().unwrap().doc.layer(id).unwrap()).unwrap();
        assert_eq!(shown.style, WarpStyle::Cylinder, "{scale}: shown as a cylinder");
        for (v, sv) in values.iter().zip(&shown.values) {
            assert!((v - sv).abs() < 1e-6, "{scale}: the values come back in document space: {values:?} vs {:?}", shown.values);
        }
        let as_mesh = Warp::custom(shown.to_mesh(1, 1), shown.bounds);
        for (what, untouched) in [("cylinder", shown.clone()), ("mesh", as_mesh.clone())] {
            s.execute("select.all", json!({})).unwrap();
            let (sel, steps) = (s.active().unwrap().doc.selection.clone(), s.active().unwrap().history.past_len());
            let r = s.execute("edit.transform.warp", json!({"layer": id.0, "rect": untouched.bounds, "warp": untouched, "interpolation": "bicubic"})).unwrap();
            assert_eq!(r["changed"], false, "{scale} {what}");
            assert_eq!(stored(&s), cylinder, "{scale} {what}: untouched");
            let st = s.active().unwrap();
            assert!(st.doc.selection == sel && st.history.past_len() == steps, "{scale} {what}: no step, the selection stays");
        }
        // The same mesh over another box is another warp.
        let mut wider = as_mesh.clone();
        wider.bounds[2] += 10.0;
        s.execute("edit.transform.warp", json!({"layer": id.0, "rect": wider.bounds, "warp": wider})).unwrap();
        assert_eq!(stored(&s).style, WarpStyle::Custom, "{scale}: other box");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(stored(&s), cylinder);
        let mut moved = as_mesh.clone();
        if let Some(m) = moved.mesh.as_mut() {
            m.points[20][1] += 5.0;
        }
        s.execute("edit.transform.warp", json!({"layer": id.0, "rect": moved.bounds, "warp": moved})).unwrap();
        assert_eq!(stored(&s).style, WarpStyle::Custom, "{scale}: edited mesh");
        s.execute("edit.undo", json!({})).unwrap();
        // A value changed by a handle commits as a cylinder with that value, one step.
        let steps = s.active().unwrap().history.past_len();
        let mut deeper = shown.values.clone();
        deeper[4] = 0.45;
        let r = s.execute("edit.transform.warp", json!({"layer": id.0, "rect": shown.bounds, "warp": Warp::cylinder(&deeper, shown.bounds).unwrap()})).unwrap();
        assert_eq!(r["changed"], true, "{scale}: edited cylinder");
        let after = stored(&s);
        assert_eq!(after.style, WarpStyle::Cylinder, "{scale}: still a cylinder");
        assert!((after.values[4] - 0.45 * cylinder.values[4] / 0.3).abs() < 1e-9, "{scale}: the depth follows, in source units: {:?}", after.values);
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{scale}: one step");
    }
}

/// Under a rotated placement a stored cylinder has no document-space values: Warp mode shows its
/// mesh, and committing that mesh untouched still changes nothing.
#[test]
fn a_rotated_cylinder_is_shown_as_its_mesh() {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.smartObjects.warp", json!({"style": "cylinder", "values": CYL, "rect": [10, 10, 60, 40]})).unwrap();
    s.execute("edit.transform", json!({"rotate": 30})).unwrap();
    let stored = |s: &Session| {
        let st = s.active().unwrap();
        let LayerContent::Smart(sm) = &st.doc.layer(id).unwrap().content else { panic!("smart") };
        sm.warp.clone().unwrap()
    };
    assert_eq!(stored(&s).style, WarpStyle::Cylinder, "the placement turned, the source warp stays");
    let shown = smart_warp_doc_space(s.active().unwrap().doc.layer(id).unwrap()).unwrap();
    assert_eq!(shown.style, WarpStyle::Custom);
    assert!(shown.values.is_empty());
    let steps = s.active().unwrap().history.past_len();
    let r = s.execute("edit.transform.warp", json!({"layer": id.0, "rect": shown.bounds, "warp": shown})).unwrap();
    assert_eq!(r["changed"], false);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

#[test]
fn identity_and_bend_zero_are_no_ops_at_every_depth() {
    for depth in [8u64, 16, 32] {
        let mut s = session(depth);
        let before = active_surface(&s);
        let r = s.execute("edit.transform.warp", json!({"style": "custom"})).unwrap();
        assert_eq!(r["changed"], false);
        s.execute("edit.transform.warp", json!({"style": "flag", "bend": 0})).unwrap();
        // A custom identity mesh passed explicitly (forces a resample) stays within 1/255.
        let m = BezierMesh::identity([10.0, 10.0, 60.0, 40.0], 2, 2);
        let mut w = Warp::custom(m, [10.0, 10.0, 60.0, 40.0]);
        w.mesh.as_mut().unwrap().points[5][0] += 1e-12; // not exactly identity
        s.execute("edit.transform.warp", json!({"warp": w})).unwrap();
        let after = active_surface(&s);
        let r = Rect::new(10, 10, 60, 40);
        assert_eq!(after.content_bounds(), r, "{depth}");
        let worst = before.read_region(r).iter().zip(after.read_region(r)).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(worst <= 1.0 / 255.0, "{depth}: {worst}");
    }
}

#[test]
fn arc_warps_pixels_and_undoes() {
    let mut s = session(8);
    let before = active_surface(&s);
    s.execute("edit.transform.warp", json!({"style": "arc", "bend": 50})).unwrap();
    let after = active_surface(&s);
    // As in Photoshop: the bottom edge keeps its corners, the top rises and spreads.
    let c = after.content_bounds();
    assert!(c.y1 <= 41 && c.y0 < 8 && c.x0 < 8 && c.x1 > 62, "{c:?}");
    s.undo();
    assert_eq!(active_surface(&s), before);
    assert!(s.execute("edit.transform.warp", json!({"style": "spiral"})).is_err());
    assert!(s.execute("edit.transform.warp", json!({})).is_err());
    assert!(s.execute("edit.transform.warp", json!({"mesh": {"us": [0, 1], "vs": [0, 1], "points": [[0, 0]]}})).is_err());
}

#[test]
fn custom_mesh_moves_a_control_point() {
    let mut s = session(16);
    let mut m = BezierMesh::identity([10.0, 10.0, 60.0, 40.0], 1, 1);
    m.points[15] = [70.0, 50.0]; // bottom-right corner
    s.execute("edit.transform.warp", json!({"mesh": m})).unwrap();
    let b = active_surface(&s).content_bounds();
    assert!(b.x1 >= 69 && b.y1 >= 49, "{b:?}");
}

#[test]
fn split_cuts_existing_sections_instead_of_replacing_the_grid() {
    let b = [0.0, 0.0, 90.0, 60.0];
    let plain = Warp::custom(BezierMesh::identity(b, 1, 1), b);
    let cut = split_warp(&plain, Some([b[0] + 0.25 * 90.0, 30.0]), Split::Vertical).unwrap();
    let m = cut.mesh.unwrap();
    assert_eq!(m.us.len(), 3, "only the cut at 0.25: {:?}", m.us);
    assert!((m.us[1] - 0.25).abs() < 1e-6, "{:?}", m.us);
    assert_eq!(m.vs, vec![0.0, 1.0]);
    let grid = BezierMesh::identity(b, 3, 3);
    let cut = split_warp(&Warp::custom(grid.clone(), b), Some([45.0, 10.0]), Split::Vertical).unwrap();
    let m = cut.mesh.unwrap();
    assert_eq!(m.vs, grid.vs);
    assert_eq!(m.us.len(), grid.us.len() + 1);
    for u in [0.0, 1.0 / 3.0, 0.5, 2.0 / 3.0, 1.0] {
        assert!(m.us.iter().any(|k| (k - u).abs() < 1e-6), "{:?}", m.us);
    }
    let (nx0, nx1) = (grid.nx(), m.nx());
    for j in 0..grid.ny() {
        for i in 0..3 {
            assert_eq!(m.points[j * nx1 + i], grid.points[j * nx0 + i]);
        }
    }
}

#[test]
fn split_commands_edit_meshes_exactly() {
    let mut s = session(8);
    let w = Warp::preset(WarpStyle::Bulge, 30.0, [10.0, 10.0, 60.0, 40.0]);
    let r = s.execute("edit.transform.splitWarpCrosswise", json!({"warp": w, "at": [30.0, 20.0]})).unwrap();
    let split: Warp = serde_json::from_value(r["warp"].clone()).unwrap();
    let m = split.mesh.as_ref().unwrap();
    assert_eq!((m.nx(), m.ny()), (7, 7));
    let r = s.execute("edit.transform.splitWarpVertically", json!({"warp": split})).unwrap();
    let v: Warp = serde_json::from_value(r["warp"].clone()).unwrap();
    assert_eq!(v.mesh.as_ref().unwrap().us.len(), 4);
    let r = s.execute("edit.transform.removeWarpSplit", json!({"warp": v, "at": [30.0, 20.0]})).unwrap();
    let back: Warp = serde_json::from_value(r["warp"].clone()).unwrap();
    assert!(back.mesh.as_ref().unwrap().us.len() + back.mesh.as_ref().unwrap().vs.len() < 7);
    // Splitting never changes the shape.
    for (x, y) in [(15.0, 15.0), (40.0, 33.0)] {
        let (a, b) = (w.map(x, y), split.map(x, y));
        assert!((a.0 - b.0).abs() < 0.6 && (a.1 - b.1).abs() < 0.6, "{a:?} {b:?}");
    }
}

#[test]
fn smart_object_warp_is_lossless() {
    for depth in [8u64, 16, 32] {
        let mut s = session(depth);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let original = active_surface(&s);
        s.execute("layer.smartObjects.warp", json!({"style": "wave", "bend": 60})).unwrap();
        let warped = active_surface(&s);
        assert_ne!(warped, original);
        let st = s.active().unwrap();
        let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!() };
        assert!(sm.warp.is_some());
        // Removing the warp re-renders the source exactly (no accumulated resampling).
        s.execute("layer.smartObjects.warp", json!({"style": "none"})).unwrap();
        assert_eq!(active_surface(&s), original, "{depth}");
        // Warping twice equals warping once with the second warp.
        s.execute("layer.smartObjects.warp", json!({"style": "arc", "bend": 20})).unwrap();
        s.execute("layer.smartObjects.warp", json!({"style": "wave", "bend": 60})).unwrap();
        assert_eq!(active_surface(&s), warped, "{depth}");
        // Split on the stored warp keeps the appearance (within resampling of the mesh fit).
        s.execute("edit.transform.splitWarpCrosswise", json!({})).unwrap();
        let st = s.active().unwrap();
        let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!() };
        assert_eq!(sm.warp.as_ref().unwrap().style, WarpStyle::Custom);
    }
}

#[test]
fn crosswise_split_of_an_identity_custom_warp_is_two_by_two() {
    let mut s = session(8);
    let r = s.execute("edit.transform.splitWarpCrosswise", json!({"style": "custom", "rect": [0.0, 0.0, 90.0, 60.0]})).unwrap();
    let out: Warp = serde_json::from_value(r["warp"].clone()).unwrap();
    let m = out.mesh.unwrap();
    assert_eq!((m.us.len(), m.vs.len()), (3, 3), "only the centre cut: {:?}", (m.us.clone(), m.vs.clone()));
    for u in [0.0, 0.5, 1.0] {
        assert!(m.us.iter().any(|k| (k - u).abs() < 1e-6), "{:?}", m.us);
        assert!(m.vs.iter().any(|k| (k - u).abs() < 1e-6), "{:?}", m.vs);
    }
}

#[test]
fn a_crosswise_split_adds_the_line_that_fits() {
    let w = Warp::custom(BezierMesh::identity([200.0, 150.0, 600.0, 450.0], 1, 1), [200.0, 150.0, 600.0, 450.0]);
    // At s = 0.005, inside the refused 1 % of the box edge, and past the bottom edge: one line of the two.
    for (at, knots) in [([202.0, 300.0], (2, 3)), ([400.0, 451.0], (3, 2)), ([400.0, 300.0], (3, 3))] {
        let m = split_warp(&w, Some(at), Split::Crosswise).unwrap().mesh.unwrap();
        assert_eq!((m.us.len(), m.vs.len()), knots, "{at:?}");
    }
    // In the corner neither fits.
    assert!(split_warp(&w, Some([202.0, 151.0]), Split::Crosswise).is_none());
    // A crossing on a line the mesh has already makes the other line only.
    let cut = split_warp(&w, Some([400.0, 300.0]), Split::Crosswise).unwrap();
    let again = split_warp(&cut, Some([400.0, 200.0]), Split::Crosswise).unwrap();
    let m = again.mesh.unwrap();
    assert_eq!((m.us.len(), m.vs.len()), (3, 4));
    // Both lines already there: nothing to change.
    assert!(split_warp(&cut, Some([400.0, 300.0]), Split::Crosswise).is_none());
}

#[test]
fn split_warp_rejects_a_misspelled_point_before_editing_the_stored_warp() {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("layer.smartObjects.warp", json!({"style": "wave", "bend": 25})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let past = s.active().unwrap().history.past_len();

    let err = s.execute("edit.transform.splitWarpCrosswise", json!({"att": [15, 20]})).unwrap_err();
    assert!(matches!(&err, EngineError::BadParams { msg, .. } if msg.contains("unknown parameter `att`")), "{err}");
    assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().history.past_len(), past);

    let args = json!({"style": "custom", "grid": [1, 1], "rect": [0, 0, 90, 60], "at": [30, 20]});
    let reply = s.execute("edit.transform.splitWarpHorizontally", args).unwrap();
    let cut: Warp = serde_json::from_value(reply["warp"].clone()).unwrap();
    assert!(cut.mesh.unwrap().is_valid());
    assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().history.past_len(), past);
}

#[test]
fn stored_split_refuses_inline_only_options_without_changing_the_warp_or_history() {
    const CMD: &str = "edit.transform.splitWarpCrosswise";
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("layer.smartObjects.warp", json!({"style": "wave", "bend": 25})).unwrap();
    let st = s.active().unwrap();
    let id = st.active_layer.unwrap();
    let doc = st.doc.clone();
    let past = st.history.past_len();
    let original = smart_warp_doc_space(doc.layer(id).unwrap()).unwrap();
    let [x0, y0, x1, y1] = original.bounds;
    let at = [x0 + (x1 - x0) * 0.25, y0 + (y1 - y0) * 0.4];

    for (key, value) in [
        ("rect", json!(original.bounds)),
        ("grid", json!([2, 2])),
        ("bend", json!(50)),
        ("hDistort", json!(10)),
        ("vDistort", json!(10)),
        ("vertical", json!(false)),
        ("values", json!([0, 0, 0, 0, 0, 0, 0])),
        ("_pickedAnchor", json!(4)),
    ] {
        let mut args = json!({"at": at});
        args[key] = value;
        let err = s.execute(CMD, args).unwrap_err();
        assert!(matches!(&err, EngineError::BadParams { msg, .. } if msg.contains(&format!("`{key}` requires an inline warp"))), "{err}");
        assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc), "{key} changed the document");
        assert_eq!(s.active().unwrap().history.past_len(), past, "{key} added a History step");
    }

    for args in [
        json!({"warp": original}),
        json!({"mesh": BezierMesh::identity(original.bounds, 1, 1), "rect": original.bounds}),
        json!({"style": "custom", "grid": [2, 2], "rect": original.bounds, "at": at}),
    ] {
        let reply = s.execute(CMD, args).unwrap();
        assert!(reply.get("layer").is_none(), "an inline split returns its warp without editing a layer");
        let cut: Warp = serde_json::from_value(reply["warp"].clone()).unwrap();
        assert!(cut.mesh.unwrap().is_valid());
        assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
        assert_eq!(s.active().unwrap().history.past_len(), past);
    }

    let reply = s.execute(CMD, json!({"at": at})).unwrap();
    assert_eq!(reply["layer"], json!(id.0));
    assert_eq!(s.active().unwrap().history.past_len(), past + 1);
    let layer = s.active().unwrap().doc.layer(id).unwrap();
    let LayerContent::Smart(smart) = &layer.content else { panic!("expected the same Smart Object") };
    assert_eq!(json!(smart.warp), reply["warp"]);
}

#[test]
fn extreme_rect_is_bad_params_not_a_giant_warp() {
    let mut s = session(8);
    for cmd in ["edit.transform.warp", "layer.smartObjects.warp"] {
        if cmd == "layer.smartObjects.warp" {
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }
        let e = s.execute(cmd, json!({"style": "arc", "bend": 50, "rect": [-1e30, -1e30, 1e30, 1e30]})).unwrap_err();
        assert!(matches!(&e, EngineError::BadParams { msg, .. } if msg.contains("rect too large")), "{cmd}: {e}");
    }
    s.execute("layer.smartObjects.warp", json!({"style": "arc", "bend": 50, "rect": [10, 10, 60, 40]})).unwrap();
}

#[test]
fn warp_grid_fits_the_surface_and_rejects_bad_sizes() {
    let mut s = session(8);
    assert!(s.execute("edit.transform.warpGrid", json!({})).is_err());
    assert!(s.execute("edit.transform.warpGrid", json!({"size": 0})).is_err());
    assert!(s.execute("edit.transform.warpGrid", json!({"size": -3})).is_err());
    assert!(s.execute("edit.transform.warpGrid", json!({"size": 65})).is_err());
    assert!(s.execute("edit.transform.warpGrid", json!({"size": 1.5})).is_err());
    assert!(s.execute("edit.transform.warpGrid", json!({"size": "custom"})).is_err());
    assert!(s.execute("edit.transform.warpGrid", json!({"size": "nope"})).is_err());
    assert!(s.execute("edit.transform.warpGrid", json!({"grid": [3, 3]})).is_err());
    let b = [10.0, 10.0, 60.0, 40.0];
    let mut bent = BezierMesh::identity(b, 1, 1);
    bent.points[0][0] += 12.0;
    let r = s.execute("edit.transform.warpGrid", json!({"warp": Warp::custom(bent.clone(), b), "size": 4})).unwrap();
    let out: Warp = serde_json::from_value(r["warp"].clone()).unwrap();
    let m = out.mesh.unwrap();
    assert_eq!(out.style, WarpStyle::Custom);
    assert_eq!(m.us, vec![0.0, 0.25, 0.5, 0.75, 1.0]);
    assert_eq!(m.vs, m.us);
    assert!((m.eval(0.0, 0.0)[0] - bent.eval(0.0, 0.0)[0]).abs() < 1e-3);
    assert!((m.eval(1.0, 1.0)[0] - b[2]).abs() < 1e-3);
    let r = s.execute("edit.transform.warpGrid", json!({"warp": Warp::custom(m, b), "size": "default"})).unwrap();
    let back: Warp = serde_json::from_value(r["warp"].clone()).unwrap();
    assert_eq!(back.mesh.unwrap().us.len(), 2);
}

/// A selection limits the warp of a linked mask too, as it does the pixels (#4175; Free
/// Transform and Perspective Warp did this already, #3083): the moved part of the mask lines
/// up with the moved pixels and the unselected part stays put.
#[test]
fn linked_mask_with_a_selection_warps_only_the_selected_region() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        l.surface_mut().unwrap().fill_rect(Rect::new(10, 10, 30, 20), &[1.0, 0.0, 0.0, 1.0]);
        // Hide the left quarter (selected) and the right quarter (not selected).
        let m = l.mask.as_mut().unwrap();
        m.surface.fill_rect(Rect::new(10, 10, 15, 20), &[0.0]);
        m.surface.fill_rect(Rect::new(25, 10, 30, 20), &[0.0]);
        m.linked = true;
        Ok(())
    })
    .unwrap();
    let mask_at = |s: &Session, x, y| {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, y, 0)
    };
    let alpha_at = |s: &Session, x, y| {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, y)[3]
    };
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 10, "height": 10})).unwrap();
    // A mesh that translates the selected box 50 px down.
    let b = [10.0, 10.0, 20.0, 20.0];
    let mesh = BezierMesh::identity(b, 1, 1).map_points(|p| [p[0], p[1] + 50.0]);
    s.execute("edit.transform.warp", json!({"rect": [10, 10, 20, 20], "mesh": mesh})).unwrap();
    // Moved pixels and their mask line up.
    assert!(alpha_at(&s, 12, 65) > 0.99);
    assert!(mask_at(&s, 12, 65) < 0.01, "selected hidden quarter moved");
    assert!(mask_at(&s, 17, 65) > 0.99, "selected visible quarter moved");
    // The vacated area reads as revealed, with transparent pixels.
    assert!(alpha_at(&s, 12, 15) < 0.01);
    assert!(mask_at(&s, 12, 15) > 0.99);
    // The unselected part of the mask stays, aligned with the unselected pixels.
    assert!(alpha_at(&s, 27, 15) > 0.99);
    assert!(mask_at(&s, 27, 15) < 0.01, "unselected mask stays put");
    assert!(mask_at(&s, 27, 65) > 0.99, "and isn't copied along");
    for (x, y) in [(11, 61), (13, 68), (16, 61), (18, 68)] {
        let want = if x < 15 { 0.0 } else { 1.0 };
        assert!((mask_at(&s, x, y) - want).abs() < 0.01, "({x},{y}): {}", mask_at(&s, x, y));
    }
}

/// Esc stops the warp of a selected linked mask too, not only of the pixels. A fill layer has
/// no pixels to warp, so the mask is the only part that can see the cancel.
#[test]
fn a_cancelled_warp_stops_in_a_selected_linked_mask() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    s.execute("layer.newFillLayer.solidColor", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.edit("link", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap().linked = true;
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 10, "height": 10})).unwrap();
    let st = s.active().unwrap();
    let (sel, mut l) = (st.doc.selection.clone().unwrap(), st.doc.layer(st.active_layer.unwrap()).unwrap().clone());
    let rect = Rect::new(10, 10, 20, 20);
    let w = Warp::preset(WarpStyle::Flag, 35.0, rect_f(rect));
    let ctl = Interrupt::cancel_only(&|| true);
    let r = warp_layer(Some(Lift::of(&sel)), Locks::default(), &mut l, &w, rect, (Interp::Bicubic, Outline::Antialiased), None, &ctl);
    assert!(matches!(r, Err(EngineError::Cancelled)), "{r:?}");
}

/// Committing a custom warp or a cylinder on a smart object that is upright, rotated by 30 or 90
/// degrees, flipped, sheared or in Perspective keeps the placement: the stored warp sends each
/// source point to the source point the document warp sends its placed position to, so the
/// rendered pixels land where the uncommitted warp showed them (#10325). The cylinder becomes a
/// 13x13 fitted mesh when the placement isn't upright; its error stays under a pixel. The
/// rendered smart object is compared with the uncommitted warp of its placed render as well.
#[test]
fn warp_keeps_the_placement_of_a_smart_object_under_any_transform() {
    for case in ["upright", "rotate 0", "rotate 30", "rotate 90", "flip", "shear", "perspective"] {
        let mut s = session(8);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let (id, r, place0) = {
            let st = s.active().unwrap();
            let l = st.doc.layer(st.active_layer.unwrap()).unwrap();
            let LayerContent::Smart(sm) = &l.content else { panic!("smart") };
            (l.id, warp_bounds(&st.doc, l), crate::smart_cmds::placement(sm))
        };
        // The source box: where the untransformed layer's pixels come from.
        let [x0, y0, x1, y1] = rect_f(r);
        let inv0 = place0.inverse().unwrap();
        let sc = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(|p| hom_apply(&inv0, p));
        let src_box = sc.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]);
        match case {
            "rotate 0" => {
                s.execute("edit.transform", json!({"rotate": 0})).unwrap();
            }
            "rotate 30" => {
                s.execute("edit.transform", json!({"rotate": 30})).unwrap();
            }
            "rotate 90" => {
                s.execute("edit.transform", json!({"rotate": 90})).unwrap();
            }
            "flip" => {
                s.execute("edit.transform.flipHorizontal", json!({})).unwrap();
            }
            "shear" => {
                let quad = [[x0, y0], [x1, y0 + 10.0], [x1, y1 + 10.0], [x0, y1]];
                s.execute("edit.transform", json!({"layer": id.0, "rect": [x0, y0, x1, y1], "quad": quad})).unwrap();
            }
            "perspective" => {
                let quad = [[x0 + 8.0, y0], [x1 - 8.0, y0], [x1, y1], [x0, y1]];
                s.execute("edit.transform", json!({"layer": id.0, "rect": [x0, y0, x1, y1], "quad": quad})).unwrap();
            }
            _ => {}
        }
        let layer = s.active().unwrap().doc.layer(id).unwrap().clone();
        let LayerContent::Smart(sm) = &layer.content else { panic!("smart") };
        let place = crate::smart_cmds::placement(sm);
        let inv = place.inverse().unwrap();
        // The transform really took, so the non-upright cases do exercise the non-upright path.
        if !matches!(case, "upright" | "rotate 0") {
            let changed = sc.iter().any(|&p| {
                let (a, b) = (hom_apply(&place0, p), hom_apply(&place, p));
                (a[0] - b[0]).abs() + (a[1] - b[1]).abs() > 0.5
            });
            assert!(changed, "{case}: the placement didn't change");
        }
        // The document warp box: the bounds of the placed layer.
        let pc = [[src_box[0], src_box[1]], [src_box[2], src_box[1]], [src_box[2], src_box[3]], [src_box[0], src_box[3]]].map(|p| hom_apply(&place, p));
        let bb = pc.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]);
        let rect = Rect::new(bb[0].floor() as i32, bb[1].floor() as i32, bb[2].ceil() as i32, bb[3].ceil() as i32);
        let b = rect_f(rect);
        let mesh = BezierMesh::fit(&|u, v| [b[0] + u * (b[2] - b[0]) + 8.0 * v * (1.0 - v), b[1] + v * (b[3] - b[1])], vec![0.0, 1.0], vec![0.0, 1.0]);
        let cylinder = Warp::cylinder(&[b[0], b[3], b[2], b[1], 0.3, 0.3, 0.5], b).unwrap();
        for w in [Warp::custom(mesh, b), cylinder] {
            s.execute("layer.smartObjects.warp", json!({"warp": w, "rect": [rect.x0, rect.y0, rect.x1, rect.y1]})).unwrap();
            let committed = s.active().unwrap().doc.layer(id).unwrap().clone();
            s.execute("edit.undo", json!({})).unwrap();
            let LayerContent::Smart(csm) = &committed.content else { panic!("smart") };
            let stored = csm.warp.as_ref().unwrap();
            for (u, v) in [(0.2, 0.2), (0.5, 0.5), (0.8, 0.3), (0.3, 0.9), (0.9, 0.9)] {
                let src = [src_box[0] + u * (src_box[2] - src_box[0]), src_box[1] + v * (src_box[3] - src_box[1])];
                let p = hom_apply(&place, src);
                let (wx, wy) = w.map(p[0], p[1]);
                let want = hom_apply(&inv, [wx, wy]);
                let got = stored.map(src[0], src[1]);
                assert!((got.0 - want[0]).abs() < 1.0 && (got.1 - want[1]).abs() < 1.0, "{case} {:?} ({u}, {v}): {got:?} vs {want:?}", w.style);
            }
            // The rendered pixels: the committed smart object covers what the uncommitted warp of
            // its placed render covered, up to the anti-aliased edge.
            let doc = &s.active().unwrap().doc;
            let placed = crate::smart_cmds::render(doc, sm).unwrap().unwrap();
            let shown = warp_mesh_surface_with(&placed, rect, &|x: f64, y: f64| w.map(x, y), Fold::IN_PLACE, Interp::Bicubic, &Interrupt::NONE).unwrap();
            let rendered = crate::smart_cmds::render(doc, csm).unwrap().unwrap();
            let area = shown.content_bounds().union(&rendered.content_bounds());
            let alpha = |surf: &Surface, x: i32, y: i32| surf.pixel(x, y).last().copied().unwrap_or(0.0);
            let (mut covered, mut moved) = (0usize, 0usize);
            for y in area.y0..area.y1 {
                for x in area.x0..area.x1 {
                    let (before, after) = (alpha(&shown, x, y), alpha(&rendered, x, y));
                    covered += usize::from(before > 0.5);
                    moved += usize::from((before - after).abs() > 0.5);
                }
            }
            assert!(covered > 0 && moved * 8 <= covered, "{case} {:?}: {moved} of {covered} pixels moved", w.style);
        }
    }
}

#[test]
fn scalar_warp_uses_native_fold_stacking() {
    use photocraft_algo::warp::warp_mesh_gray_with;
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    let frame = Rect::new(0, 0, 64, 48);
    let bounds = rect_f(frame);
    let mut mesh = BezierMesh::identity(bounds, 1, 1);
    // Both halves land on the right; the left half is turned over and lies on top.
    for (i, p) in mesh.points.iter_mut().enumerate() {
        p[0] = [64.0, 64.0 / 3.0, 64.0 / 3.0, 64.0][i % 4];
    }
    let warp = Warp::custom(mesh, bounds);
    let map = |x: f64, y: f64| warp.map(x, y);
    for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let mut source = Surface::new(PixelFormat::new(ColorMode::Grayscale, sample, false));
        source.fill_rect(Rect::new(0, 0, 32, 48), &[1.0]);
        source.fill_rect(Rect::new(32, 0, 64, 48), &[0.2]);
        let expected = warp_mesh_gray_with(&source, &map, Fold::IN_PLACE, Interp::Nearest);
        let rows = warp_mesh_gray_with(&source, &map, Fold::Rows, Interp::Nearest);
        assert_ne!(expected.read_region(frame), rows.read_region(frame), "the fixture distinguishes fold order: {sample:?}");
        let actual = warp_scalar(&source, None, frame, &warp, Interp::Nearest, None, &Interrupt::NONE).unwrap();
        assert_eq!(actual.read_region(frame), expected.read_region(frame), "native scalar fold: {sample:?}");
    }
}

#[test]
fn composite_warp_matches_the_existing_composite_and_obeys_cancel() {
    let r = Rect::new(0, 0, 2, 1);
    let mut base = Surface::new(photocraft_color::PixelFormat::RGBA8);
    base.write_region(r, &[0.2, 0.4, 0.6, 1.0, 0.5, 0.2, 0.1, 0.4]);
    let mut top = Surface::new(base.format());
    top.write_region(r, &[0.8, 0.1, 0.3, 0.5, 0.1, 0.8, 0.4, 1.0]);
    let mut expected = base.clone();
    crate::transform_cmds::composite_over(&mut expected, &top);
    let mut actual = base.clone();
    crate::transform_cmds::composite_over_checked(&mut actual, &top, &Interrupt::NONE).unwrap();
    assert_eq!(actual.read_region(r), expected.read_region(r));
    let mut cancelled_result = base.clone();
    assert!(matches!(
        crate::transform_cmds::composite_over_checked(&mut cancelled_result, &top, &Interrupt::cancel_only(&|| true)),
        Err(EngineError::Cancelled)
    ));
    assert_eq!(cancelled_result.read_region(r), base.read_region(r));
}

/// A small edit counts as one however far out in the document the object lies (#27072).
#[test]
fn a_warp_far_from_the_origin_is_only_unchanged_when_no_point_moved() {
    let b = [1e6, 1e6, 1e6 + 200.0, 1e6 + 150.0];
    let shown = Warp::custom(BezierMesh::identity(b, 1, 1), b);
    assert!(same_warp(&shown, &shown.clone()));
    let mut edited = shown.clone();
    edited.mesh.as_mut().unwrap().points[5][0] += 0.5;
    assert!(!same_warp(&shown, &edited));
}

/// The box a warp was made on is read back with its fractions, also far from the origin (#27072).
#[test]
fn a_fractional_warp_box_far_from_the_origin_is_read_back() {
    let (sin, cos) = 20.0f64.to_radians().sin_cos();
    for at in [0.0, 1e6] {
        let place = Homography([cos, -sin, at, sin, cos, at, 0.0, 0.0, 1.0]);
        let inv = place.inverse().unwrap();
        let made = [at + 0.3, at + 10.0, at + 200.0, at + 150.4];
        let stored = hull(box_corners(made).map(|p| hom_apply(&inv, p)));
        let near = hull(box_corners(stored).map(|p| hom_apply(&place, p)));
        let got = warped_box(stored, &place, &inv, near).unwrap();
        assert!(got.iter().zip(made).all(|(g, m)| (g - m).abs() < 0.01), "{got:?} for {made:?}");
    }
}

/// Under a perspective the box of a picture with transparent corners, or the placed box on whole pixels, can touch the
/// stored box with other corners than the placed contents' box does; it is read back all the same (#27072).
#[test]
fn a_warp_box_that_touches_the_stored_box_with_other_corners_is_read_back() {
    let contents = [0.0, 0.0, 200.0, 150.0];
    for (quad, made) in [
        ([[301.0, 280.0], [182.0, 241.0], [125.0, 168.0], [371.0, 129.0]], [148.0, 148.0, 329.0, 266.0]),
        ([[335.0, 373.0], [105.0, 254.0], [210.0, 90.0], [335.0, 162.0]], [155.0, 108.0, 335.0, 345.0]),
        ([[335.0, 373.0], [105.0, 254.0], [210.0, 90.0], [335.0, 162.0]], [104.0, 90.0, 335.0, 373.0]),
    ] {
        let place = Homography::rect_to_quad(contents, quad).unwrap();
        let inv = place.inverse().unwrap();
        let stored = hull(box_corners(made).map(|p| hom_apply(&inv, p)));
        let got = warped_box(stored, &place, &inv, hull(quad));
        assert!(got.as_ref().is_ok_and(|b| b.iter().zip(made).all(|(g, m)| (g - m).abs() < 1e-3)), "{got:?} for {made:?}");
    }
}

/// Only a turn by 45 degrees leaves the box open, where Warp mode renders the object to find it; a box no commit
/// stored, as after a later transform, is told without that (#27072).
#[test]
fn a_box_no_commit_stored_is_told_from_one_the_lines_leave_open() {
    let boxed = |degrees: f64, stored: [f64; 4]| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let place = Homography([cos, -sin, 0.0, sin, cos, 0.0, 0.0, 0.0, 1.0]);
        let near = hull(box_corners(stored).map(|p| hom_apply(&place, p)));
        warped_box(stored, &place, &place.inverse().unwrap(), near)
    };
    assert_eq!(boxed(45.0, [0.0, 0.0, 100.0, 100.0]), Err(NoBox::Untold));
    // Far too long and thin for any upright box seen from 30 degrees.
    assert_eq!(boxed(30.0, [0.0, 0.0, 300.0, 10.0]), Err(NoBox::Unstored));
}

/// A smart object turned by 30 degrees with a grid stored on it that moves one point, and the grid Warp mode shows.
fn turned_smart_object_with_a_warp() -> (Session, LayerId, Warp) {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("edit.transform", json!({"rotate": 30})).unwrap();
    let LayerContent::Smart(sm) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("smart") };
    let r = sm.cache.as_ref().unwrap().content_bounds();
    let b = [r.x0, r.y0, r.x1, r.y1].map(f64::from);
    let mut w = Warp::custom(BezierMesh::identity(b, 1, 1), b);
    w.mesh.as_mut().unwrap().points[5][0] += 6.0;
    s.execute("edit.transform.warp", json!({"layer": id.0, "rect": b, "warp": w})).unwrap();
    let doc = &s.active().unwrap().doc;
    let shown = smart_warp_to_edit(doc, doc.layer(id).unwrap()).unwrap();
    (s, id, shown)
}

fn finished(s: &mut Session, params: Value) -> Value {
    let crate::jobs::Started::Job(job) = s.start("edit.transform.warp", params).unwrap() else { panic!("ran inline") };
    s.wait_job(job).unwrap()
}

/// Whether an untouched grid of a turned smart object is told from the stored warp is asked in the job, which gives
/// the same answers as inline: no step for the grid as Warp mode showed it, one for a grid with a point moved.
#[test]
fn a_started_warp_tells_the_untouched_grid_of_a_turned_smart_object_in_its_job() {
    let (mut s, id, shown) = turned_smart_object_with_a_warp();
    let steps = s.active().unwrap().history.past_len();
    let stored = |s: &Session| match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.warp.clone(),
        _ => panic!("smart"),
    };
    let before = stored(&s);
    let r = finished(&mut s, json!({"layer": id.0, "rect": shown.bounds, "warp": shown}));
    assert_eq!(r["changed"], false);
    assert_eq!((stored(&s), s.active().unwrap().history.past_len()), (before.clone(), steps), "untouched");

    let mut nudged = shown.clone();
    nudged.mesh.as_mut().unwrap().points[5][0] += 2.0;
    let r = finished(&mut s, json!({"layer": id.0, "rect": nudged.bounds, "warp": nudged}));
    assert_eq!(r["changed"], true);
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    assert_ne!(stored(&s), before);
}

/// The read of the stored warp for editing, which a commit compares with in its job, stops once the job is cancelled.
#[test]
fn a_cancelled_job_stops_reading_the_stored_warp_of_a_turned_smart_object() {
    let (s, id, shown) = turned_smart_object_with_a_warp();
    let doc = &s.active().unwrap().doc;
    let layer = doc.layer(id).unwrap();
    let ctx = crate::jobs::JobCtx::new();
    assert_eq!(smart_warp_to_edit_in(doc, layer, &ctx).unwrap().as_ref(), Some(&shown));
    assert!(is_stored_fit(doc, id, &shown, &ctx).unwrap());
    ctx.cancel();
    assert!(matches!(smart_warp_to_edit_in(doc, layer, &ctx), Err(EngineError::Cancelled)));
    assert!(matches!(is_stored_fit(doc, id, &shown, &ctx), Err(EngineError::Cancelled)));
}
