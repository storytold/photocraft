//! #27783: Reset (or any other way back to a flat grid) on a smart object that already has a warp removes the stored
//! warp on commit. The session took the flat warp for "nothing changed" and dropped it.

use photocraft_geom::Rect;
use serde_json::json;

use super::super::*;

const SQUARE: [i32; 4] = [16, 16, 48, 48];

/// A 64 x 64 document whose square is a smart object warped with `params`.
fn warped(params: serde_json::Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 16, "y": 16, "width": 32, "height": 32})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("edit.transform.warp", params).unwrap();
    assert_ne!(bounds(&app), square(), "the stored warp shows");
    app
}

fn arc() -> serde_json::Value {
    json!({"style": "arc", "bend": 50, "rect": SQUARE})
}

/// The square with its top left corner dragged out, as a custom warp.
fn dragged() -> serde_json::Value {
    let rect = SQUARE.map(f64::from);
    let mut mesh = BezierMesh::identity(rect, 1, 1);
    mesh.points[0] = [6.0, 6.0];
    json!({"warp": Warp::custom(mesh, rect), "rect": rect})
}

fn square() -> Rect {
    Rect::new(SQUARE[0], SQUARE[1], SQUARE[2], SQUARE[3])
}

fn bounds(app: &PhotocraftApp) -> Rect {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds()
}

fn stored(app: &PhotocraftApp) -> Option<Warp> {
    let st = app.session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Smart(sm) => sm.warp.clone(),
        _ => panic!("not a smart object"),
    }
}

fn steps(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

fn session_warp(app: &PhotocraftApp) -> Warp {
    app.ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| w.warp.clone()).expect("Warp mode")
}

#[test]
fn reset_removes_a_stored_warp() {
    let ctx = egui::Context::default();
    for params in [arc(), dragged()] {
        let mut app = warped(params);
        let (before, shown) = (steps(&app), bounds(&app));
        begin_warp(&mut app, &ctx).unwrap();
        reset_warp(&mut app);
        commit(&mut app);
        assert!(app.ui.transform.is_none(), "the session closes");
        assert_eq!(bounds(&app), square(), "back to the unwarped square");
        assert_eq!(steps(&app).len(), before.len() + 1, "one step");
        assert_eq!(steps(&app).last().map(String::as_str), Some("Free Transform"));

        begin_warp(&mut app, &ctx).unwrap();
        let w = session_warp(&app);
        assert!(w.style == WarpStyle::Custom && w.is_identity(), "Warp opens flat again");
        cancel(&mut app);

        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(bounds(&app), shown, "Undo brings the warp back");
    }
}

/// The placement stays: a rotated, unevenly scaled or distorted object loses only its warp.
#[test]
fn reset_under_a_placement_removes_only_the_warp() {
    let ctx = egui::Context::default();
    for placement in [
        json!({"rotate": 30, "reference": [32, 32]}),
        json!({"scaleX": 120, "scaleY": 80, "reference": [32, 32]}),
        json!({"rect": SQUARE, "quad": [[14, 18], [50, 12], [46, 50], [18, 44]]}),
    ] {
        let placed = |app: &mut PhotocraftApp| app.run("edit.transform", placement.clone()).unwrap();
        let mut plain = warped(arc());
        plain.run("edit.undo", json!({})).unwrap();
        placed(&mut plain);

        let mut app = warped(arc());
        placed(&mut app);
        assert_ne!(bounds(&app), bounds(&plain), "{placement}: the warp shows");
        begin_warp(&mut app, &ctx).unwrap();
        reset_warp(&mut app);
        commit(&mut app);
        assert!(stored(&app).is_none(), "{placement}: no warp is stored");
        assert_eq!(bounds(&app), bounds(&plain), "{placement}: where the unwarped object is");
    }
}

/// A flat grid committed on a flipped object removes its warp and keeps the flip (#27072). It used to store a warp that
/// turned the source back. A document may still hold one: it opens as the picture shows it, turned. Left alone, or
/// after a drag that ends where it began, it stays; Reset removes it, also when such a drag follows.
#[test]
fn reset_removes_a_stored_warp_that_turns_a_flipped_source_back() {
    use craft::behavior::{EditEvent, EditEvents, GestureId};

    let ctx = egui::Context::default();
    let flip = json!({"scaleX": -100, "reference": [32, 32]});
    let mut plain = warped(arc());
    plain.run("edit.undo", json!({})).unwrap();
    plain.run("edit.transform", flip.clone()).unwrap();

    let mut app = warped(arc());
    app.run("edit.transform", flip).unwrap();
    begin_warp(&mut app, &ctx).unwrap();
    let b = session_warp(&app).bounds;
    cancel(&mut app);
    app.run("edit.transform.warp", json!({"warp": Warp::custom(BezierMesh::identity(b, 1, 1), b), "rect": b})).unwrap();
    assert!(stored(&app).is_none(), "a flat grid is no warp under a flip either");
    assert_eq!(bounds(&app), bounds(&plain), "where the unwarped object is");
    app.run("edit.undo", json!({})).unwrap();

    let b = stored(&app).expect("the arc").bounds;
    let turned = Warp::custom(BezierMesh::identity(b, 1, 1).map_points(|[x, y]| [b[0] + b[2] - x, y]), b);
    app.session
        .edit("Turned back", |doc, active| {
            if let Some(LayerContent::Smart(sm)) = active.and_then(|id| doc.layer_mut(id)).map(|l| &mut l.content) {
                sm.warp = Some(turned.clone());
            }
            Ok(())
        })
        .unwrap();
    let kept = stored(&app).expect("a warp is stored");
    assert!(!kept.is_identity(), "not flat over the source");
    let before = steps(&app);

    begin_warp(&mut app, &ctx).unwrap();
    let shown = session_warp(&app);
    let ends = [shown.bounds[0], shown.bounds[2]].map(|x| shown.map(x, shown.bounds[1]).0);
    assert!(ends[0] > ends[1], "turned in the document, as the picture is: {ends:?}");
    let drag_and_back = |app: &mut PhotocraftApp| {
        let now = app.ui.transform.as_ref().and_then(|t| t.session.warp()).unwrap().mesh.clone();
        let mut dragged = now.clone();
        dragged.points[0].x -= 4.0;
        for mesh in [&dragged, &now] {
            super::super::warp::grid_edit(app, &EditEvents::from(EditEvent::update(GestureId::new(1), mesh.clone())), false);
        }
    };
    drag_and_back(&mut app);
    commit(&mut app);
    assert_eq!((stored(&app), steps(&app)), (Some(kept.clone()), before), "nothing was edited");

    for drag_after in [false, true] {
        begin_warp(&mut app, &ctx).unwrap();
        reset_warp(&mut app);
        if drag_after {
            drag_and_back(&mut app);
        }
        assert!(app.ui.transform.as_ref().is_some_and(|t| t.warp_differs_from_opening()), "Reset is an unsaved change");
        commit(&mut app);
        assert!(stored(&app).is_none(), "drag after Reset {drag_after}: no warp is stored");
        assert_eq!(bounds(&app), bounds(&plain), "where the unwarped object is");
        app.run("edit.undo", json!({})).unwrap();
    }

    // A Free Transform copy, whose session keeps no opening state.
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransformCopy", json!({})).unwrap();
    enter_warp(&mut app, &ctx).unwrap();
    assert!(app.ui.transform.as_ref().is_some_and(|t| t.made.is_some()), "a copy");
    assert_eq!(session_warp(&app).mesh, shown.mesh, "on the same grid");
    drag_and_back(&mut app);
    commit(&mut app);
    assert_eq!(stored(&app), Some(kept), "the copy keeps the warp");
}

/// Edits between entering Warp and going flat, and leaving Warp mode and coming back, don't lose that a warp is stored.
#[test]
fn a_flat_warp_after_other_edits_removes_it_too() {
    let ctx = egui::Context::default();
    let mut app = warped(arc());
    begin_warp(&mut app, &ctx).unwrap();
    leave_warp(&mut app);
    enter_warp(&mut app, &ctx).unwrap();
    for bend in [20.0, 0.0] {
        let w = session_warp(&app);
        super::super::warp::set_warp(&mut app, Warp { bend, ..w });
    }
    commit(&mut app);
    assert_eq!(bounds(&app), square());
}

/// Arrow keys after Reset move the flat warp (#27831): the commit keeps that move instead of taking the warp for none.
/// Reset takes an earlier arrow move back with the warp.
#[test]
fn an_arrow_move_after_reset_is_committed_and_reset_takes_one_back() {
    use craft::behavior::kurbo::Vec2;

    let ctx = egui::Context::default();
    for (before_reset, after_reset, expected) in [(0.0, 5.0, square().translate(5, 0)), (5.0, 0.0, square()), (5.0, 3.0, square().translate(3, 0))] {
        let mut app = warped(arc());
        begin_warp(&mut app, &ctx).unwrap();
        super::super::warp::nudge_warp(&mut app, Vec2::new(before_reset, 0.0), 0.0);
        reset_warp(&mut app);
        super::super::warp::nudge_warp(&mut app, Vec2::new(after_reset, 0.0), 0.0);
        commit(&mut app);
        assert!(app.ui.transform.is_none(), "{}", app.ui.status);
        assert_eq!(bounds(&app), expected, "{before_reset} before Reset, {after_reset} after it");
    }
}

#[test]
fn reset_without_a_stored_warp_still_changes_nothing() {
    let ctx = egui::Context::default();
    let mut app = warped(arc());
    app.run("edit.undo", json!({})).unwrap();
    let before = steps(&app);
    begin_warp(&mut app, &ctx).unwrap();
    reset_warp(&mut app);
    assert!(app.ui.transform.as_ref().is_some_and(|t| t.untouched()));
    cancel(&mut app);
    assert_eq!((steps(&app), bounds(&app)), (before, square()));
}

/// Warp finds a source linked next to the document, as the commit does: confirmed untouched, it adds no step (#27072).
#[test]
fn an_untouched_warp_of_a_rotated_linked_object_adds_no_step() {
    let ctx = egui::Context::default();
    let folder = tempfile::tempdir().unwrap();
    let mut app = warped(arc());
    app.run("edit.undo", json!({})).unwrap();
    app.session
        .edit("Link", |doc, active| {
            let Some(LayerContent::Smart(sm)) = active.and_then(|id| doc.layer_mut(id)).map(|l| &mut l.content) else { panic!("not a smart object") };
            let photocraft_doc::SmartSource::Embedded { file_name, bytes } = sm.source.clone() else { panic!("embedded") };
            std::fs::write(folder.path().join(&file_name), bytes.as_slice()).unwrap();
            sm.source = photocraft_doc::SmartSource::Linked { path: file_name };
            Ok(())
        })
        .unwrap();
    app.session.active_mut().unwrap().path = Some(folder.path().join("doc.psd").to_string_lossy().into_owned());
    app.run("edit.transform", json!({"rotate": 30, "reference": [32, 32]})).unwrap();
    let b = bounds(&app);
    let b = [b.x0, b.y0, b.x1, b.y1].map(f64::from);
    let mut mesh = BezierMesh::identity(b, 1, 1);
    mesh.points[5] = [mesh.points[5][0] + 6.0, mesh.points[5][1] + 4.0];
    app.run("edit.transform.warp", json!({"warp": Warp::custom(mesh, b), "rect": b})).unwrap();
    let (kept, before) = (stored(&app), steps(&app));
    assert!(kept.is_some());

    begin_warp(&mut app, &ctx).unwrap();
    assert_eq!(session_warp(&app).bounds, b, "over the box it was made on");
    commit(&mut app);
    assert_eq!((stored(&app), steps(&app)), (kept, before), "nothing was edited");
}
