//! #15140: `layer.layerStyle.stroke {"add": true}` stops at ten strokes, like the Layer Style
//! dialog. Editing a stroke still works on a layer with ten or more, and a layer that already
//! holds more (from a file or a script) keeps them all.

use super::*;
use serde_json::json;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

fn effects(s: &Session) -> Vec<Effect> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().effects.items.clone()
}

fn strokes(s: &Session) -> Vec<f32> {
    effects(s)
        .iter()
        .filter_map(|e| match e {
            Effect::Stroke(st) => Some(st.size),
            _ => None,
        })
        .collect()
}

fn add_strokes(s: &mut Session, n: usize) {
    for i in 0..n {
        s.execute("layer.layerStyle.stroke", json!({"size": i + 1, "add": true})).unwrap();
    }
}

#[test]
fn adding_an_eleventh_stroke_is_refused_and_leaves_the_layer_unchanged() {
    let mut s = session();
    add_strokes(&mut s, MAX_INSTANCES);
    assert_eq!(strokes(&s).len(), 10);
    let before = effects(&s);
    let doc = std::sync::Arc::clone(&s.active().unwrap().doc);

    let err = s.execute("layer.layerStyle.stroke", json!({"size": 11, "add": true}));
    assert!(err.is_err(), "an 11th stroke must be refused: {err:?}");
    assert_eq!(effects(&s), before);
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "a refused add leaves the document as it was");
    // Each kind has its own count: a drop shadow still goes next to ten strokes.
    s.execute("layer.layerStyle.dropShadow", json!({"add": true})).unwrap();
    assert_eq!(effects(&s).len(), 11);
}

#[test]
fn a_layer_with_more_than_ten_strokes_keeps_them_and_can_still_edit_one() {
    let mut s = session();
    // A file or a script can carry more than ten strokes; they all stay.
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("Load", |doc, _| {
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let one = effect_from_params("stroke", &json!({"size": 1})).unwrap();
        l.effects.items = vec![one; 12];
        Ok(())
    })
    .unwrap();
    assert_eq!(strokes(&s).len(), 12);

    s.execute("layer.layerStyle.stroke", json!({"size": 9})).unwrap();
    let sizes = strokes(&s);
    assert_eq!(sizes.len(), 12);
    assert_eq!(sizes.first(), Some(&9.0));
    assert!(s.execute("layer.layerStyle.stroke", json!({"size": 3, "add": true})).is_err());
    assert_eq!(strokes(&s).len(), 12);
}

fn drop_shadows(s: &Session) -> usize {
    effects(s).iter().filter(|e| matches!(e, Effect::DropShadow(_))).count()
}

/// #26504: the dialog adds no eleventh Drop Shadow (#14891), and neither does a script: the call is refused as a
/// parameter error with no History step. Inner Shadow, which the dialog doesn't limit, still adds on.
#[test]
fn adding_an_eleventh_drop_shadow_is_refused_like_the_dialog() {
    let mut s = session();
    for i in 0..MAX_INSTANCES {
        s.execute("layer.layerStyle.dropShadow", json!({"distance": i + 1, "add": true})).unwrap();
    }
    assert_eq!(drop_shadows(&s), 10);
    let doc = std::sync::Arc::clone(&s.active().unwrap().doc);
    let err = s.execute("layer.layerStyle.dropShadow", json!({"distance": 11, "add": true})).unwrap_err();
    assert_eq!(err.automation_code(), crate::error::AutomationErrorCode::InvalidParameters, "{err}");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "a refused add leaves the document as it was");
    // Editing one of the ten still works.
    s.execute("layer.layerStyle.dropShadow", json!({"distance": 30})).unwrap();
    assert_eq!(drop_shadows(&s), 10);

    // Each kind has its own count: a stroke still goes next to ten drop shadows.
    let shadows = |s: &Session| effects(s).into_iter().filter(|e| matches!(e, Effect::DropShadow(_))).collect::<Vec<_>>();
    let shadows_before = shadows(&s);
    s.execute("layer.layerStyle.stroke", json!({"add": true})).unwrap();
    assert_eq!(strokes(&s).len(), 1);
    assert_eq!(shadows(&s), shadows_before, "all ten drop shadows stay beside the new stroke");
    for _ in 0..12 {
        s.execute("layer.layerStyle.innerShadow", json!({"add": true})).unwrap();
    }
    assert_eq!(effects(&s).iter().filter(|e| matches!(e, Effect::InnerShadow(_))).count(), 12);
}

/// Copying a Drop Shadow onto a layer that has ten (an ⌥-drag of its fx row) is refused too, as for strokes.
#[test]
fn copying_a_drop_shadow_onto_a_layer_with_ten_is_refused() {
    let mut s = session();
    let from = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let to = s.active().unwrap().active_layer.unwrap();
    for _ in 0..MAX_INSTANCES {
        s.execute("layer.layerStyle.dropShadow", json!({"add": true})).unwrap();
    }
    let doc = std::sync::Arc::clone(&s.active().unwrap().doc);
    assert!(s.execute("layer.layerStyle.transferEffects", json!({"from": from.0, "to": to.0, "effect": 0, "copy": true})).is_err());
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc));
}
