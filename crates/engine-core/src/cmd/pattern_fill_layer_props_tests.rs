use crate::pattern_fill_cmds::{CREATE, preview};
use photocraft_doc::{BlendMode, Fill, LabelColor, LayerContent, LayerId};
use serde_json::json;
use std::sync::Arc;

#[test]
fn explicit_layer_properties_override_reused_empty_layer_and_undo_restores_it() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let empty = LayerId(
        session.execute("layer.new.layer", json!({"name": "Custom", "color": "red", "mode": "Multiply", "opacity": 0.75})).unwrap()["layer"].as_u64().unwrap(),
    );
    let before = session.active().unwrap().doc.clone();
    session.execute(CREATE, json!({"pattern": "Checkerboard"})).unwrap();
    let reused = session.active().unwrap().doc.layer(empty).unwrap();
    assert_eq!((reused.name.as_str(), reused.label, reused.blend, reused.opacity), ("Custom", LabelColor::Red, BlendMode::Multiply, 0.75));
    assert!(matches!(reused.content, LayerContent::Fill(Fill::Pattern { .. })));
    session.undo();

    let p = json!({"pattern": "Checkerboard", "name": "Pat X", "labelColor": "blue", "mode": "Screen", "opacity": 0.5, "clipped": true});
    let shown = preview(&session, CREATE, &p).unwrap();
    let history = session.active().unwrap().history.past_len();
    assert_eq!(session.execute(CREATE, p).unwrap()["layer"], empty.0);
    let st = session.active().unwrap();
    assert_eq!(*st.doc, shown, "the preview and commit reuse the same layer");
    let layer = st.doc.layer(empty).unwrap();
    assert_eq!((layer.name.as_str(), layer.label, layer.blend, layer.opacity, layer.clipped), ("Pat X", LabelColor::Blue, BlendMode::Screen, 0.5, true));
    assert_eq!(st.history.past_len(), history + 1);
    assert!(session.undo());
    assert_eq!(*session.active().unwrap().doc, *before);
}

#[test]
fn invalid_properties_leave_a_floating_selection_and_history_untouched() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    session.execute("select.rect", json!({"x": 4, "y": 5, "width": 12, "height": 9})).unwrap();
    session.execute("select.float", json!({"dx": 2, "dy": 1})).unwrap();
    let st = session.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some());
    let before = st.doc.clone();
    let history = st.history.past_len();
    for invalid in [
        json!({"name": 3}),
        json!({"labelColor": "unknown"}),
        json!({"mode": "Pass Through"}),
        json!({"opacity": -0.5}),
        json!({"opacity": 1.5}),
        json!({"opacity": "50"}),
        json!({"clipped": "true"}),
    ] {
        assert!(preview(&session, CREATE, &invalid).is_err(), "{invalid}");
        assert!(session.execute(CREATE, invalid.clone()).is_err(), "{invalid}");
        let st = session.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some(), "{invalid}: selection dropped");
        assert!(Arc::ptr_eq(&st.doc, &before));
        assert_eq!(st.history.past_len(), history);
    }
}

/// A linked Pattern Fill with a finite `fxrp` reference point tiles from it (rounded), as the
/// compositor does, so the phase commands measure from the same point whatever the masks are.
#[test]
fn a_linked_pattern_fill_anchors_its_phase_at_the_fxrp_reference_point() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let id = LayerId(session.execute(CREATE, json!({"pattern": "Checkerboard"})).unwrap()["layer"].as_u64().unwrap());
    let anchor = |session: &crate::Session, link: bool| {
        let st = session.active().unwrap();
        crate::pattern_cmds::phase_anchor(&st.doc, st.doc.layer(id).unwrap(), link)
    };
    let set = |session: &mut crate::Session, reference: Option<(f64, f64)>| {
        session
            .edit("reference", |doc, _| {
                doc.layer_mut(id).unwrap().effects.reference = reference;
                Ok(())
            })
            .unwrap();
    };
    set(&mut session, Some((11.4, 2.6)));
    assert_eq!(anchor(&session, true), (11, 3));
    assert_eq!(anchor(&session, false), (0, 0), "an unlinked pattern is anchored at the origin");
    set(&mut session, Some((f64::NAN, 2.6)));
    assert_eq!(anchor(&session, true), (0, 0), "a non-finite reference is no reference");
}
