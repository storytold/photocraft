//! #30559: Create Clipping Mask with several adjacent layers selected clips every one of them to the layer below the
//! lowest, in one history state. A selection whose lowest layer is the Background or has no layer below it in its
//! group was not measured and keeps the old rule (the lowest becomes the base). A selection with a gap, or from
//! different groups, keeps it in `clipping_mask_targets`; the command itself refuses those (#30561).

use serde_json::{Value, json};

use photocraft_doc::LayerId;

use crate::Session;

/// Background, then `names` from bottom to top, each a new layer above the last; a group `Grp` holding `G1` (bottom)
/// and `G2` on top of them when `group` is set.
fn stack(names: &[&str], group: bool) -> Session {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 8, "height": 8}));
    for name in names {
        run(&mut s, "layer.new.layer", json!({"name": name}));
    }
    if group {
        for name in ["G1", "G2"] {
            run(&mut s, "layer.new.layer", json!({"name": name}));
        }
        choose(&mut s, &["G1", "G2"]);
        run(&mut s, "layer.groupLayers", json!({"name": "Grp"}));
    }
    s
}

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn id(s: &Session, name: &str) -> LayerId {
    s.active().unwrap().doc.walk().iter().find(|(_, _, l)| l.name == name).map(|(_, _, l)| l.id).unwrap_or_else(|| panic!("no layer {name}"))
}

fn choose(s: &mut Session, names: &[&str]) {
    let ids = names.iter().map(|name| id(s, name)).collect::<Vec<_>>();
    crate::layer_multi_cmds::set_selection(s, ids.clone(), ids.last().copied(), None).unwrap();
}

/// The clipped layers, bottom to top.
fn clipped(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.walk().iter().filter(|(_, _, l)| l.clipped).map(|(_, _, l)| l.name.clone()).collect()
}

/// The names of the layers `clipping_mask_targets` names for the layers called `names`, bottom to top.
fn targets(s: &Session, names: &[&str]) -> Vec<String> {
    let doc = &s.active().unwrap().doc;
    let ids = names.iter().map(|name| id(s, name)).collect::<Vec<_>>();
    super::clipping_mask_targets(doc, &ids).iter().filter_map(|i| doc.layer(*i)).map(|l| l.name.clone()).collect()
}

fn create(s: &mut Session) -> (Value, usize) {
    let before = s.active().unwrap().history.past_len();
    let out = run(s, "layer.createClippingMask", json!({}));
    let st = s.active().unwrap();
    assert_eq!(st.history.undo_label(), Some("Create Clipping Mask"));
    (out, st.history.past_len() - before)
}

#[test]
fn two_adjacent_layers_both_clip_to_the_layer_below() {
    let mut s = stack(&["Base", "A", "B"], false);
    choose(&mut s, &["A", "B"]);
    let (out, steps) = create(&mut s);
    assert_eq!(clipped(&s), ["A", "B"], "the lowest selected layer is clipped too");
    assert_eq!(steps, 1, "one history state");
    assert_eq!(out["layers"], json!([id(&s, "A").0, id(&s, "B").0]));
    run(&mut s, "edit.undo", json!({}));
    assert!(clipped(&s).is_empty(), "one undo takes both back");
}

#[test]
fn three_adjacent_layers_all_clip_to_the_layer_below_the_lowest() {
    let mut s = stack(&["Base", "A", "B", "C"], false);
    // The selection order doesn't matter.
    choose(&mut s, &["C", "A", "B"]);
    let (_, steps) = create(&mut s);
    assert_eq!(clipped(&s), ["A", "B", "C"]);
    assert_eq!(steps, 1);
}

#[test]
fn adjacent_layers_inside_a_group_clip_to_the_layer_below_them_there() {
    let mut s = stack(&["Base"], true);
    let g2 = id(&s, "G2");
    run(&mut s, "layer.select", json!({"layer": g2.0, "mode": "replace"}));
    run(&mut s, "layer.new.layer", json!({"name": "G3"}));
    choose(&mut s, &["G2", "G3"]);
    create(&mut s);
    assert_eq!(clipped(&s), ["G2", "G3"]);
}

#[test]
fn a_selection_starting_at_the_background_keeps_the_old_rule() {
    let mut s = stack(&["A"], false);
    choose(&mut s, &["Background", "A"]);
    create(&mut s);
    assert_eq!(clipped(&s), ["A"], "not measured: the Background stays the base");
}

#[test]
fn a_selection_with_nothing_below_it_in_its_group_keeps_the_old_rule() {
    let mut s = stack(&["Base"], true);
    choose(&mut s, &["G1", "G2"]);
    create(&mut s);
    assert_eq!(clipped(&s), ["G2"], "not measured: G1 stays the base");
}

#[test]
fn a_selection_with_a_gap_keeps_the_old_rule() {
    let mut s = stack(&["Base", "A", "B", "C"], false);
    choose(&mut s, &["A", "C"]);
    assert_eq!(targets(&s, &["A", "C"]), ["C"], "not measured: A stays the base");
    assert!(s.execute("layer.createClippingMask", json!({})).is_err(), "the command refuses a gap");
    assert!(clipped(&s).is_empty());
}

#[test]
fn layers_from_different_groups_keep_the_old_rule() {
    let mut s = stack(&["Base"], true);
    choose(&mut s, &["Base", "G1"]);
    assert_eq!(targets(&s, &["Base", "G1"]), ["G1"]);
    assert!(s.execute("layer.createClippingMask", json!({})).is_err(), "the command refuses layers from different groups");
    assert!(clipped(&s).is_empty());
}

#[test]
fn a_named_layer_or_a_single_selected_layer_is_unchanged() {
    let mut s = stack(&["Base", "A", "B"], false);
    choose(&mut s, &["A"]);
    create(&mut s);
    assert_eq!(clipped(&s), ["A"]);
    run(&mut s, "layer.releaseClippingMask", json!({}));
    choose(&mut s, &["A", "B"]);
    let b = id(&s, "B");
    run(&mut s, "layer.createClippingMask", json!({"layer": b.0}));
    assert_eq!(clipped(&s), ["B"], "an explicit layer clips just that layer");
}

#[test]
fn a_filter_layer_as_the_lowest_stays_the_base_as_before() {
    // A filter layer can't be clipped (#11408): the layers above it still clip to it, as before #30559.
    let mut s = stack(&["Base"], false);
    let filter = LayerId(run(&mut s, "layer.newFilterLayer.blur.gaussianBlur", json!({"radius": 2.0}))["layer"].as_u64().unwrap());
    run(&mut s, "layer.new.layer", json!({"name": "R"}));
    let r = id(&s, "R");
    crate::layer_multi_cmds::set_selection(&mut s, vec![filter, r], Some(r), None).unwrap();
    create(&mut s);
    assert_eq!(clipped(&s), ["R"]);
}
