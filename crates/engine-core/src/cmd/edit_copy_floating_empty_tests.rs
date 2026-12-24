//! Copy and Cut of an area that holds only transparent pixels once a floating selection is placed refuse
//! before the piece drops: it keeps floating, and the pixels, selection and History stay as they were (#29664).

use super::*;

/// A document with a layer painted at 0,0 – 8,8. The pixels at 0,16 – 8,24 are transparent but still store a colour,
/// as an eraser leaves them.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("patch", |doc, a| {
        let surface = doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap();
        surface.write_region(Rect::new(0, 0, 8, 8), &[0.8, 0.2, 0.1, 1.0].repeat(64));
        surface.write_region(Rect::new(0, 16, 8, 24), &[0.8, 0.2, 0.1, 0.0].repeat(64));
        Ok(())
    })
    .unwrap();
    s
}

/// The layer's pixels, the selection, the number of History steps and the floating piece's offset.
fn state(s: &Session) -> (Surface, Option<Surface>, usize, Option<(i32, i32)>) {
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone();
    (pixels, st.doc.selection.clone(), st.history.past_len(), crate::float_cmds::floating(st).map(|f| f.offset))
}

#[test]
fn a_refused_copy_or_cut_leaves_a_floating_selection_of_transparent_pixels_floating() {
    for (id, name) in [("edit.copy", "Copy"), ("edit.cut", "Cut")] {
        let mut s = session();
        // Transparent pixels cannot float (#27188); the mask over them can.
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 16, "width": 8, "height": 8})).unwrap();
        s.execute("select.float", json!({"dx": 4, "dy": 4, "target": "mask"})).unwrap();
        let before = state(&s);
        assert_eq!(before.3, Some((4, 4)));
        let error = s.execute(id, json!({})).unwrap_err().to_string();
        assert!(error.contains(name) && error.contains("empty"), "{id}: {error}");
        assert!(state(&s) == before, "{id} changed the piece, pixels, selection or History");
        assert!(s.clipboard.is_none(), "{id} took a clip");
    }
}

#[test]
fn a_call_naming_the_pixels_target_refuses_before_the_piece_drops() {
    for (id, name) in [("edit.copy", "Copy"), ("edit.cut", "Cut")] {
        let mut s = session();
        // Transparent pixels cannot float (#27188); the mask over them can.
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 16, "width": 8, "height": 8})).unwrap();
        s.execute("select.float", json!({"dx": 4, "dy": 4, "target": "mask"})).unwrap();
        let before = state(&s);
        let error = s.execute(id, json!({"target": "pixels"})).unwrap_err().to_string();
        assert!(error.contains(name) && error.contains("empty"), "{id}: {error}");
        assert!(state(&s) == before, "{id} changed the piece, pixels, selection or History");
        assert!(s.clipboard.is_none(), "{id} took a clip");
    }
}

#[test]
fn a_multichannel_document_keeps_its_own_check_for_a_floating_selection_of_transparent_pixels() {
    for id in ["edit.copy", "edit.cut"] {
        let mut s = session();
        s.execute("image.mode.multichannel", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 16, "width": 8, "height": 8})).unwrap();
        s.execute("select.float", json!({"dx": 4, "dy": 4})).unwrap();
        let result = s.execute(id, json!({}));
        let message = result.as_ref().err().map(ToString::to_string).unwrap_or_default();
        assert!(message != EMPTY_AREA_COPY && message != EMPTY_AREA_CUT, "{id}: {message}");
    }
}

#[test]
fn copy_of_a_floating_selection_with_visible_pixels_drops_it_and_copies() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 20, "dy": 20})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    assert!(state(&s).3.is_none(), "the piece dropped");
    assert!(s.clipboard.is_some());
}
