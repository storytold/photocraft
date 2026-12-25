//! #28381: `edit.transform.convertWarpAnchorPoint` switches a split point of a warp between smooth and corner, on the
//! warp being edited or on the active smart object's, and refuses a warp with nothing to convert.

use super::*;

const ID: &str = "edit.transform.convertWarpAnchorPoint";
const BOX: [f64; 4] = [200.0, 150.0, 600.0, 450.0];

/// An 800 x 600 document with a painted pixel layer, the active one.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surface.format(), [0.8, 0.2, 0.1, 1.0]);
        surface.fill_rect(Rect::new(200, 150, 600, 450), &px);
        Ok(())
    })
    .unwrap();
    s
}

fn grid(n: usize) -> Warp {
    Warp::custom(BezierMesh::identity(BOX, n, n), BOX)
}

/// Runs warp command `id` on `warp` and gives back the edited warp.
fn run(s: &mut Session, id: &str, warp: &Warp, at: [f64; 2]) -> Warp {
    let r = s.execute(id, json!({"warp": warp, "at": at})).unwrap();
    serde_json::from_value(r["warp"].clone()).unwrap()
}

fn stored(s: &Session) -> Warp {
    let st = s.active().unwrap();
    let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    sm.warp.clone().unwrap()
}

#[test]
fn converting_twice_gives_the_smooth_point_back() {
    let mut s = session();
    let r = s.execute(ID, json!({"warp": grid(2), "at": [405, 290]})).unwrap();
    assert_eq!(r["corner"], true);
    let corner: Warp = serde_json::from_value(r["warp"].clone()).unwrap();
    assert!(corner.is_corner(24), "the point nearest to `at`");
    assert_eq!(corner.mesh, grid(2).mesh, "nothing moves");
    assert_eq!(run(&mut s, ID, &corner, [400.0, 300.0]), grid(2));
}

#[test]
fn a_corner_outlives_other_splits_and_goes_with_its_own_line() {
    let mut s = session();
    let corner = run(&mut s, ID, &grid(2), [400.0, 300.0]);
    let split = run(&mut s, "edit.transform.splitWarpVertically", &corner, [300.0, 200.0]);
    assert_eq!(split.corners, corner.corners, "a split elsewhere keeps it");
    let removed = run(&mut s, "edit.transform.removeWarpSplit", &corner, [400.0, 200.0]);
    assert!(removed.corners.is_empty(), "its line is gone: {:?}", removed.corners);
}

#[test]
fn another_grid_size_keeps_a_corner_that_is_still_on_a_split_line() {
    let mut s = session();
    let corner = run(&mut s, ID, &grid(2), [400.0, 300.0]);
    let mut resize = |n: usize| -> Warp {
        let r = s.execute("edit.transform.warpGrid", json!({"warp": corner, "size": n})).unwrap();
        serde_json::from_value(r["warp"].clone()).unwrap()
    };
    assert_eq!(resize(4).corners, corner.corners);
    assert!(resize(3).corners.is_empty(), "no line of a 3 x 3 grid runs through the centre");
}

/// [`session`] with the layer made a smart object whose warp has one handle of its inner split point pulled up.
fn warped_smart_object() -> Session {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let mut bent = grid(2);
    bent.mesh.as_mut().unwrap().points[25][1] -= 40.0;
    s.execute("edit.transform.warp", json!({"warp": bent})).unwrap();
    s
}

#[test]
fn a_smart_objects_warp_is_converted_in_one_step() {
    let mut s = warped_smart_object();
    let before = stored(&s);
    let steps = s.active().unwrap().history.past_len();
    s.execute(ID, json!({"at": [420, 300]})).unwrap();
    assert!(stored(&s).is_corner(24));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    let st = s.active().unwrap();
    let shown = smart_warp_doc_space(st.doc.layer(st.active_layer.unwrap()).unwrap()).unwrap();
    assert!(shown.is_corner(24), "Warp mode opens with the corner");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(stored(&s), before);
}

#[test]
fn an_unevenly_scaled_smart_object_converts_as_warp_mode_does() {
    let mut s = warped_smart_object();
    s.edit("squash", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        sm.transform = photocraft_geom::Affine { m: [1.5, 0.0, 0.0, 0.5, 0.0, 0.0] }.mul(&sm.transform);
        Ok(())
    })
    .unwrap();
    let shown = |s: &Session| {
        let st = s.active().unwrap();
        smart_warp_doc_space(st.doc.layer(st.active_layer.unwrap()).unwrap()).unwrap()
    };
    let at = shown(&s).mesh.unwrap().points[24];
    s.execute(ID, json!({"at": at})).unwrap();
    let corner = shown(&s);
    let in_warp_mode = run(&mut s, ID, &corner, at);
    s.execute(ID, json!({"at": at})).unwrap();
    let points = |w: Warp| w.mesh.unwrap().points;
    let (got, want) = (points(shown(&s)), points(in_warp_mode));
    assert_ne!(want, points(corner), "the handles line up");
    for (g, w) in got.iter().zip(&want) {
        assert!((g[0] - w[0]).hypot(g[1] - w[1]) < 1e-6, "{g:?} is not where Warp mode puts it, {w:?}");
    }
}

#[test]
fn a_locked_smart_object_keeps_its_warp() {
    let mut s = warped_smart_object();
    s.execute("layer.lockLayers", json!({"position": true})).unwrap();
    let before = stored(&s);
    assert!(s.execute(ID, json!({"at": [400, 300]})).is_err());
    assert_eq!(stored(&s), before);
}

#[test]
fn without_its_contents_a_smart_object_converts_only_where_nothing_moves() {
    let mut s = warped_smart_object();
    s.edit("lose the contents", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        sm.source = photocraft_doc::SmartSource::Linked { path: "no-such-folder/gone.png".into() };
        Ok(())
    })
    .unwrap();
    s.execute(ID, json!({"at": [400, 300]})).unwrap();
    let corner = stored(&s);
    assert!(corner.is_corner(24), "smooth to corner moves nothing");
    assert!(s.execute(ID, json!({"at": [400, 300]})).is_err(), "lining the handles up needs a new render");
    assert_eq!(stored(&s), corner);
}

#[test]
fn a_linked_file_the_path_policy_refuses_is_named_as_the_reason() {
    let mut s = warped_smart_object();
    s.execute(ID, json!({"at": [400, 300]})).unwrap();
    s.edit("link a file that is not followed", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        sm.source = photocraft_doc::SmartSource::Linked { path: "jar:logo.png".into() };
        Ok(())
    })
    .unwrap();
    let message = s.execute(ID, json!({"at": [400, 300]})).unwrap_err().to_string();
    assert!(message.contains("jar:logo.png is not opened"), "{message}");
}

#[test]
fn smooth_to_corner_leaves_the_rendered_pixels_alone() {
    let mut s = warped_smart_object();
    let cache = |s: &Session| {
        let st = s.active().unwrap();
        let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
        sm.cache.clone()
    };
    let before = cache(&s);
    s.execute(ID, json!({"at": [400, 300]})).unwrap();
    assert!(stored(&s).is_corner(24));
    assert_eq!(cache(&s), before);
}

#[test]
fn a_warp_without_a_split_point_is_refused() {
    let mut s = session();
    for p in [
        json!({"warp": grid(1), "at": [400, 300]}),
        json!({"warp": Warp::preset(WarpStyle::Arc, 40.0, BOX), "at": [400, 300]}),
        json!({"warp": grid(2)}),
        json!({"warp": grid(2), "at": "here"}),
        json!({"warp": grid(2), "_pickedAnchor": 0}),
        json!({"warp": grid(2), "_pickedAnchor": 9_999}),
        json!({"at": [400, 300]}),
    ] {
        assert!(s.execute(ID, p.clone()).is_err(), "{p}");
    }
}

#[test]
fn options_of_an_inline_warp_are_refused_on_a_smart_object() {
    let mut s = warped_smart_object();
    let before = stored(&s);
    for (key, value) in [("grid", json!([3, 3])), ("rect", json!(BOX)), ("_pickedAnchor", json!(24))] {
        let mut args = json!({"at": [400, 300]});
        args[key] = value;
        let err = s.execute(ID, args).unwrap_err();
        assert!(err.to_string().contains(&format!("`{key}` requires an inline warp")), "{err}");
    }
    assert_eq!(stored(&s), before);
}
