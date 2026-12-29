//! `path.deleteAnchor` on a path's last anchor: a saved path (#12764), the Work Path and a shape's
//! path (#33463) are left empty; a vector mask and a Type Path keep refusing it.

use photocraft_doc::text::TextShape;
use photocraft_doc::{Document, LayerContent, LayerId, Path, Subpath};
use serde_json::{Value, json};

use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 400, "background": "white"})).unwrap();
    s
}

fn lone() -> Value {
    json!({"subpaths": [{"closed": false, "knots": [[100, 300]]}]})
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

/// "Path 1" with one subpath of one anchor, emptied by deleting that anchor.
fn emptied() -> Session {
    let mut s = session();
    s.execute("path.set", json!({"name": "Path 1", "path": lone()})).unwrap();
    s.execute("path.deleteAnchor", json!({"name": "Path 1", "subpath": 0, "knot": 0})).unwrap();
    s
}

#[test]
fn deleting_a_saved_paths_last_anchor_leaves_it_empty_in_one_undoable_step() {
    let mut s = session();
    s.execute("path.set", json!({"name": "Path 1", "path": lone()})).unwrap();
    let before = doc(&s).paths[0].path.clone();
    let steps = s.active().unwrap().history.entries().len();
    let r = s.execute("path.deleteAnchor", json!({"name": "Path 1", "subpath": 0, "knot": 0})).unwrap();
    assert_eq!(r["subpathRemoved"], json!(true));
    assert_eq!(s.active().unwrap().history.entries().len(), steps + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Delete Anchor Point"));
    let list = s.execute("path.list", json!({})).unwrap();
    assert_eq!(list["paths"], json!([{"name": "Path 1", "knots": 0, "subpaths": 0}]), "Path 1 stays in the Paths panel");
    let info = s.execute("path.info", json!({"name": "Path 1"})).unwrap();
    assert_eq!(info["path"]["subpaths"], json!([]));
    assert!(s.undo());
    assert_eq!(doc(&s).paths[0].path, before, "Undo brings the anchor back");
    assert!(s.redo());
    assert!(doc(&s).paths[0].path.subpaths.is_empty());
    assert_eq!(s.execute("path.list", json!({})).unwrap()["paths"], json!([{"name": "Path 1", "knots": 0, "subpaths": 0}]));
}

/// ⌫ / Delete on the Add Anchor Point tool's selected anchor (`segments`, #12703) empties a
/// saved path like the click, while the Work Path refuses it (not measured, #33463).
#[test]
fn deleting_the_only_anchor_with_its_segments_empties_a_saved_path_and_refuses_the_work_path() {
    let s = &mut session();
    s.execute("path.set", json!({"name": "Path 1", "path": lone()})).unwrap();
    let r = s.execute("path.deleteAnchor", json!({"name": "Path 1", "subpath": 0, "knot": 0, "segments": true})).unwrap();
    assert_eq!(r["subpathRemoved"], json!(true));
    assert!(doc(s).paths[0].path.subpaths.is_empty());
    s.execute("path.set", json!({"path": lone()})).unwrap();
    let e = s.execute("path.deleteAnchor", json!({"subpath": 0, "knot": 0, "segments": true})).unwrap_err();
    assert!(e.to_string().contains("only anchor"), "{e}");
    assert_eq!(doc(s).work_path.as_ref().map(|p| p.subpaths.len()), Some(1));
}

#[test]
fn a_vector_masks_last_anchor_is_still_refused() {
    let mut s = session();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    s.execute("layer.vectorMask.add", json!({"layer": id, "path": lone()})).unwrap();
    let steps_mask = s.active().unwrap().history.entries().len();
    let e = s.execute("path.deleteAnchor", json!({"name": "layer", "layer": id, "subpath": 0, "knot": 0})).unwrap_err();
    assert!(e.to_string().contains("only anchor"), "{e}");
    assert_eq!(doc(&s).layer(LayerId(id)).unwrap().vector_mask.as_ref().unwrap().path.subpaths.len(), 1);
    assert_eq!(s.active().unwrap().history.entries().len(), steps_mask);
}

/// #33463: the last anchor of the Work Path and of a shape goes in one step; the emptied shape layer stays, draws
/// nothing at full density (also when it was inverted, as a subtracting shape is read from a file) and survives saving.
#[test]
fn deleting_the_last_anchor_empties_the_work_path_and_a_shape_that_then_draws_nothing() {
    let mut s = session();
    let id = s.execute("shape.create", json!({"kind": "path", "path": lone(), "fill": "#0000ff"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("path.set", json!({"path": lone()})).unwrap();
    s.edit("invert", |doc, _| {
        let (format, canvas) = (doc.pixel_format(), doc.bounds());
        if let Some(LayerContent::Shape(sh)) = doc.layer_mut(LayerId(id)).map(|l| &mut l.content) {
            sh.path.inverted = true;
            sh.cache = Some(photocraft_vector::render_shape(sh, format, canvas));
        }
        Ok(())
    })
    .unwrap();
    let shape = |d: &Document| {
        d.walk().into_iter().find_map(|(_, _, l)| match &l.content {
            LayerContent::Shape(sh) => Some((sh.path.clone(), sh.cache.as_ref().is_some_and(|c| c.content_bounds().is_empty()))),
            _ => None,
        })
    };
    let before = shape(doc(&s)).unwrap();
    assert!(!before.1, "inverted: it fills the canvas");
    let work = |d: &Document| d.work_path.as_ref().map(|p| p.subpaths.len());
    for target in [json!({"subpath": 0, "knot": 0}), json!({"name": "layer", "layer": id, "subpath": 0, "knot": 0})] {
        let steps = s.active().unwrap().history.past_len();
        s.execute("path.deleteAnchor", target).unwrap();
        let history = &s.active().unwrap().history;
        assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Delete Anchor Point")));
    }
    let emptied = (Some(0), Some((Path::default(), true)));
    assert_eq!((work(doc(&s)), shape(doc(&s))), emptied);
    let pcraft = photocraft_format::load_from_bytes(&photocraft_format::save_to_bytes(doc(&s), &Default::default()).unwrap()).unwrap();
    let psd = photocraft_io::export(doc(&s), "x.psd", &Default::default()).unwrap().bytes;
    let psd = photocraft_io::import("x.psd", &psd).unwrap().document;
    for back in [&pcraft, &psd] {
        assert_eq!((work(back), shape(back)), emptied);
    }
    assert!(s.undo());
    assert_eq!(shape(doc(&s)), Some(before));
    assert!(s.undo());
    assert_eq!(work(doc(&s)), Some(1));
}

/// A blue shape with `density` and `feather` whose only anchor is deleted: its rendering.
fn emptied_soft_shape(density: f32, feather: f32) -> photocraft_raster::Surface {
    let mut s = session();
    let id = s.execute("shape.create", json!({"kind": "path", "path": lone(), "fill": "#0000ff"})).unwrap()["layer"].as_u64().unwrap();
    s.edit("soften", |doc, _| {
        if let Some(LayerContent::Shape(sh)) = doc.layer_mut(LayerId(id)).map(|l| &mut l.content) {
            sh.density = density;
            sh.feather = feather;
        }
        Ok(())
    })
    .unwrap();
    s.execute("path.deleteAnchor", json!({"name": "layer", "layer": id, "subpath": 0, "knot": 0})).unwrap();
    let LayerContent::Shape(sh) = &doc(&s).layer(LayerId(id)).unwrap().content else { panic!("shape") };
    assert!(sh.path.is_empty() && !sh.path.inverted, "density {density}, feather {feather}");
    sh.cache.clone().unwrap()
}

/// At full density an emptied shape draws nothing, with a feather or without (a lower density
/// shows its fill instead, see the next test).
#[test]
fn an_emptied_shape_with_a_reduced_density_or_a_feather_still_draws_nothing() {
    for feather in [0.0, 4.0] {
        assert!(emptied_soft_shape(1.0, feather).content_bounds().is_empty(), "feather {feather}");
    }
}

/// An emptied shape's density is its vector mask's, as for any path (measured: a blue shape on
/// white gives 128, 128, 255 over the whole canvas at 50 % density, with or without a feather):
/// the fill shows at `1 - density` everywhere.
#[test]
fn an_emptied_shape_shows_its_fill_at_one_minus_its_density_everywhere() {
    for feather in [0.0, 4.0] {
        let cache = emptied_soft_shape(0.5, feather);
        for (x, y) in [(0, 0), (200, 200), (399, 399)] {
            let alpha = *cache.pixel(x, y).last().unwrap();
            assert!((alpha - 0.5).abs() < 0.01, "feather {feather}, ({x}, {y}): {alpha}");
        }
    }
}

#[test]
fn an_empty_saved_path_selects_fills_and_strokes_nothing() {
    let mut s = emptied();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let pixels = |s: &Session| doc(s).layer(id).unwrap().surface().unwrap().clone();
    let before = pixels(&s);
    assert_eq!(s.execute("path.toSelection", json!({"name": "Path 1"})).unwrap(), json!({"selected": false}));
    assert!(doc(&s).selection.is_none());
    s.execute("path.fill", json!({"name": "Path 1", "color": "#ff0000"})).unwrap();
    let r = s.execute("path.stroke", json!({"name": "Path 1", "tool": "pencil", "size": 4, "color": "#0000ff"})).unwrap();
    assert_eq!(r["damage"], json!([0, 0, 0, 0]));
    assert!(pixels(&s) == before, "an empty path paints nothing");
}

#[test]
fn an_empty_saved_path_survives_pcraft_and_psd_round_trips() {
    let s = emptied();
    let bytes = photocraft_format::save_to_bytes(doc(&s), &Default::default()).unwrap();
    let back = photocraft_format::load_from_bytes(&bytes).unwrap();
    assert_eq!(back.paths.iter().map(|p| (p.name.as_str(), p.path.subpaths.len())).collect::<Vec<_>>(), [("Path 1", 0)]);
    let psd = photocraft_io::export(doc(&s), "x.psd", &Default::default()).unwrap().bytes;
    let back = photocraft_io::import("x.psd", &psd).unwrap().document;
    assert_eq!(back.paths.iter().map(|p| (p.name.as_str(), p.path.subpaths.len())).collect::<Vec<_>>(), [("Path 1", 0)]);
}

#[test]
fn an_empty_clipping_path_survives_a_psd_round_trip() {
    let mut s = emptied();
    s.execute("path.clippingPath.set", json!({"name": "Path 1"})).unwrap();
    let psd = photocraft_io::export(doc(&s), "x.psd", &Default::default()).unwrap().bytes;
    let back = photocraft_io::import("x.psd", &psd).unwrap().document;
    assert_eq!(back.paths.iter().map(|p| (p.name.as_str(), p.path.subpaths.len())).collect::<Vec<_>>(), [("Path 1", 0)]);
    assert_eq!(back.clipping_path.map(|c| c.name).as_deref(), Some("Path 1"));
}

/// A Type Path is not a saved path: its only anchor stays refused. No command makes a one-anchor
/// Type Path (attaching and editing need two points), so the document is trimmed directly.
#[test]
fn a_type_paths_last_anchor_is_still_refused() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 20, "y": 70, "text": "Hello", "size": 36, "color": "#000000"})).unwrap()["layer"].as_u64().unwrap();
    s.edit("path", |doc, _| {
        doc.work_path = Some(Path::new(vec![Subpath::polyline(&[(150.0, 10.0), (150.0, 110.0)])]));
        Ok(())
    })
    .unwrap();
    s.execute("type.attachToPath", json!({"layer": id})).unwrap();
    s.edit("trim", |doc, _| {
        if let Some(LayerContent::Text(t)) = doc.layer_mut(LayerId(id)).map(|l| &mut l.content)
            && let TextShape::Path { path, .. } = &mut t.shape
        {
            path.knots.truncate(1);
        }
        Ok(())
    })
    .unwrap();
    let type_path = |s: &Session| match &doc(s).layer(LayerId(id)).unwrap().content {
        LayerContent::Text(t) => crate::type_extra_cmds::type_path(t),
        _ => None,
    };
    let before = type_path(&s).unwrap();
    assert_eq!(before.subpaths.iter().map(|sp| sp.knots.len()).collect::<Vec<_>>(), [1]);
    let steps = s.active().unwrap().history.entries().len();
    let e = s.execute("path.deleteAnchor", json!({"name": "layer", "layer": id, "typePath": true, "subpath": 0, "knot": 0})).unwrap_err();
    assert!(e.to_string().contains("only anchor"), "{e}");
    assert_eq!(type_path(&s), Some(before));
    assert_eq!(s.active().unwrap().history.entries().len(), steps);
}

/// ⌫ / Delete on the Delete Anchor Point tool's last anchor of a subpath among others (#12761)
/// takes the subpath as one Delete Selection step; the tool's click keeps Delete Anchor Point.
#[test]
fn deleting_a_subpaths_last_anchor_with_its_segments_is_delete_selection() {
    let two = || json!({"subpaths": [{"closed": false, "knots": [[100, 300], [200, 300]]}, {"closed": false, "knots": [[400, 300]]}]});
    let s = &mut session();
    s.execute("path.set", json!({"name": "Path 1", "path": two()})).unwrap();
    let before = doc(s).paths[0].path.clone();
    let r = s.execute("path.deleteAnchor", json!({"name": "Path 1", "subpath": 1, "knot": 0, "segments": true})).unwrap();
    assert_eq!(r["subpathRemoved"], json!(true));
    assert_eq!(doc(s).paths[0].path.subpaths.len(), 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Delete Selection"));
    assert!(s.undo());
    assert_eq!(doc(s).paths[0].path, before);
    s.execute("path.deleteAnchor", json!({"name": "Path 1", "subpath": 1, "knot": 0})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Delete Anchor Point"), "the click's label is unchanged");
}

/// ⌫ / Delete with every anchor of a subpath selected (#33084) takes the subpath in one edit, and refuses the only
/// subpath of a path that can't be empty with nothing changed.
#[test]
fn deleting_a_whole_subpath_is_one_delete_selection_step() {
    let two = json!({"subpaths": [{"closed": false, "knots": [[100, 300], [200, 300], [250, 350]]}, {"closed": true, "knots": [[300, 300], [350, 300], [350, 350]]}]});
    let s = &mut session();
    s.execute("path.set", json!({"path": two})).unwrap();
    let (before, steps) = (doc(s).work_path.clone().unwrap(), s.active().unwrap().history.past_len());
    assert!(s.execute("path.deleteAnchor", json!({"subpath": 0, "knot": 3, "whole": true})).is_err(), "no such anchor");
    s.execute("path.deleteAnchor", json!({"subpath": 0, "knot": 1, "whole": true})).unwrap();
    assert_eq!(doc(s).work_path.as_ref().unwrap().subpaths, before.subpaths[1..]);
    let history = &s.active().unwrap().history;
    assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Delete Selection")));
    let e = s.execute("path.deleteAnchor", json!({"subpath": 0, "knot": 0, "whole": true})).unwrap_err();
    assert!(e.to_string().contains("every anchor of the path"), "{e}");
    assert_eq!(doc(s).work_path.as_ref().unwrap().subpaths, before.subpaths[1..], "refused: the subpath keeps its anchors");
}
