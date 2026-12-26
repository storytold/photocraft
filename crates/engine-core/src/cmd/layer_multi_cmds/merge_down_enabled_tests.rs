//! #27146: Merge Down (Ctrl+E with one layer selected) is unavailable where the reference application greys it, and then
//! changes neither the layers nor the history. A call that names its `layer`, Merge Group, Merge Clipping Mask and
//! several selected layers keep what they did.

use super::*;

/// Merge Down itself, and Merge Layers, which Ctrl+E runs and which merges one selected layer down.
const COMMANDS: [&str; 2] = ["layer.mergeDown", "layer.mergeLayers"];

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

/// A document with a Background and the painted pixel layers `Lower` and `Upper`; `Upper` is active.
fn stack() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    let [lower, upper] = [("Lower", [1.0, 0.0, 0.0, 1.0]), ("Upper", [0.0, 0.0, 1.0, 1.0])].map(|(name, rgba)| {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        let id = active(&s);
        s.edit("paint", |doc, _| {
            doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 32, 24), &rgba);
            Ok(())
        })
        .unwrap();
        id
    });
    (s, lower, upper)
}

fn set(s: &mut Session, id: LayerId, props: Value) {
    let mut params = props;
    params["layer"] = json!(id.0);
    s.execute("layer.setProps", params).unwrap();
}

fn select(s: &mut Session, id: LayerId) {
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
}

fn undo_label(s: &Session) -> Option<&str> {
    s.active().unwrap().history.undo_label()
}

fn assert_refused(case: &str, s: &mut Session) {
    let state = |s: &Session| {
        let d = s.active().unwrap();
        (d.doc.layers.clone(), d.selected_layers().to_vec(), d.active_layer, d.history.entries())
    };
    let before = state(s);
    for cmd in COMMANDS {
        assert!(!s.is_enabled(cmd), "{case}: {cmd} is greyed");
        assert!(s.execute(cmd, json!({})).is_err(), "{case}: {cmd} is refused");
        assert!(state(s) == before, "{case}: {cmd} changes neither the layers nor the history");
    }
}

/// Both commands are live, and Merge Layers merges the active layer into the one below in one step.
fn assert_merges(case: &str, mut s: Session) {
    for cmd in COMMANDS {
        assert!(s.is_enabled(cmd), "{case}: {cmd} is live");
    }
    let count = s.active().unwrap().doc.layer_count();
    s.execute("layer.mergeLayers", json!({})).unwrap();
    assert_eq!(undo_label(&s), Some("Merge Down"), "{case}");
    assert_eq!(s.active().unwrap().doc.layer_count(), count - 1, "{case}: the two layers became one");
}

#[test]
fn a_hidden_or_fully_locked_layer_of_the_pair_refuses() {
    for (case, below, props) in [
        ("the layer below hidden", true, json!({"visible": false})),
        ("the layer below with Lock all", true, json!({"locks": {"all": true}})),
        ("the active layer hidden", false, json!({"visible": false})),
        ("the active layer with Lock all", false, json!({"locks": {"all": true}})),
    ] {
        let (mut s, lower, upper) = stack();
        set(&mut s, if below { lower } else { upper }, props);
        assert_refused(case, &mut s);
    }
}

#[test]
fn a_group_directly_below_refuses() {
    let (mut s, lower, upper) = stack();
    select(&mut s, lower);
    s.execute("layer.groupLayers", json!({})).unwrap();
    select(&mut s, upper);
    assert_refused("a group below", &mut s);
}

#[test]
fn a_layer_with_nothing_below_in_its_group_refuses() {
    let (mut s, _, _) = stack();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let inside = s.active().unwrap().doc.layer(active(&s)).unwrap().children().unwrap()[0].id;
    select(&mut s, inside);
    assert_refused("nothing below in the group", &mut s);
}

/// Also with an unlocked, visible pixel layer below the shape: only the layer directly below counts.
#[test]
fn a_type_layer_directly_above_a_shape_refuses_and_above_a_pixel_layer_merges() {
    let typed = |s: &mut Session| s.execute("type.create", json!({"text": "Hi", "size": 10, "x": 4, "y": 16})).unwrap();
    let (mut s, _, _) = stack();
    s.execute("shape.create", json!({"kind": "rect", "rect": [4, 4, 12, 8], "fill": "#00ff00"})).unwrap();
    typed(&mut s);
    assert_refused("type above a shape", &mut s);

    let (mut s, _, _) = stack();
    typed(&mut s);
    assert_merges("type above a pixel layer", s);
}

/// The first two are measured; a shape above a shape and a lock held by a group are not, and keep what they did.
#[test]
fn the_other_pairs_stay_live_and_merge() {
    let (mut s, _, upper) = stack();
    set(&mut s, upper, json!({"locks": {"pixels": true}}));
    assert_merges("Lock image pixels on the active layer", s);

    let (mut s, _, _) = stack();
    s.execute("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    assert_merges("an adjustment layer above a pixel layer", s);

    let (mut s, _, _) = stack();
    for x in [2, 16] {
        s.execute("shape.create", json!({"kind": "rect", "rect": [x, 4, 8, 8], "fill": "#00ff00"})).unwrap();
    }
    assert_merges("a shape above a shape", s);

    let (mut s, lower, upper) = stack();
    set_selection(&mut s, vec![lower, upper], Some(upper), Some(upper)).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = active(&s);
    set(&mut s, group, json!({"locks": {"all": true}}));
    select(&mut s, upper);
    assert_merges("Lock all on the group around both", s);
}

#[test]
fn merge_group_merge_clipping_mask_and_several_layers_ignore_the_layer_below() {
    // A lone group above a hidden layer.
    let (mut s, lower, _) = stack();
    set(&mut s, lower, json!({"visible": false}));
    s.execute("layer.groupLayers", json!({})).unwrap();
    assert!(s.is_enabled("layer.mergeLayers"));
    s.execute("layer.mergeLayers", json!({})).unwrap();
    assert_eq!(undo_label(&s), Some("Merge Group"));

    // The base of a clipping group above a hidden layer.
    let (mut s, lower, upper) = stack();
    set(&mut s, lower, json!({"visible": false}));
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.createClippingMask", json!({})).unwrap();
    select(&mut s, upper);
    assert!(s.is_enabled("layer.mergeLayers"));
    s.execute("layer.mergeLayers", json!({})).unwrap();
    assert_eq!(undo_label(&s), Some("Merge Clipping Mask"));

    // Two selected layers, the active one hidden.
    let (mut s, lower, upper) = stack();
    set(&mut s, upper, json!({"visible": false}));
    set_selection(&mut s, vec![lower, upper], Some(upper), Some(upper)).unwrap();
    assert!(s.is_enabled("layer.mergeLayers"));
    s.execute("layer.mergeLayers", json!({})).unwrap();
    assert_eq!(undo_label(&s), Some("Merge Layers"));
}

/// Measured on a call without `layer` only: a script or an action that names its layer still merges it, whichever layer
/// is active, and the availability query for that call agrees.
#[test]
fn a_call_that_names_its_layer_still_merges_into_a_hidden_locked_layer() {
    let (mut s, lower, upper) = stack();
    set(&mut s, lower, json!({"visible": false, "locks": {"all": true}}));
    let background = s.active().unwrap().doc.background().unwrap().id;
    select(&mut s, background);
    let params = json!({"layer": upper.0});
    assert!(s.is_enabled_with("layer.mergeDown", &params));
    s.execute("layer.mergeDown", params).unwrap();
    assert_eq!(undo_label(&s), Some("Merge Down"));
    assert!(s.active().unwrap().doc.layer(upper).is_none());
}
