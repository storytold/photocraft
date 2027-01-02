//! #29838: a Fibers run without a seed draws a new one, names it in its reply and keeps it for Last Filter, a recorded
//! step and a smart filter, as in the reference application.

use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::ActionsExt;
use crate::filters_ext::FIBERS;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32, "background": "#808080"})).unwrap();
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    s
}

/// The active layer's pixels, a smart object's as rendered.
fn pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
}

/// Runs `id` with `params` and undoes it, so that every run starts from the same state: the seed in the reply and the
/// pixels.
fn drawn(s: &mut Session, id: &str, params: Value) -> (Value, Vec<f32>) {
    let reply = s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let out = pixels(s);
    s.execute("edit.undo", json!({})).unwrap();
    (reply["filter"]["seed"].clone(), out)
}

#[test]
fn runs_without_a_seed_draw_a_new_one_and_name_it() {
    for params in [json!({}), json!({"variance": 20, "strength": 7}), Value::Null] {
        let mut s = session();
        let (seed, first) = drawn(&mut s, FIBERS, params.clone());
        let mut named = if params.is_null() { json!({}) } else { params.clone() };
        named["seed"] = seed.clone();
        assert!(drawn(&mut s, FIBERS, named).1 == first, "{params}: the seed in the reply gives the same pattern");
        let (other, second) = drawn(&mut s, FIBERS, params.clone());
        assert!(other != seed && second != first, "{params}: a second run from the same state");
        assert!(drawn(&mut s, "filter.lastFilter", json!({})) == (other, second), "{params}: Last Filter repeats it");
    }
}

#[test]
fn a_recorded_step_keeps_the_seed_that_was_drawn() {
    let mut s = session();
    s.execute("actions.record", json!({"name": "Fibres"})).unwrap();
    let seed = s.execute(FIBERS, json!({"variance": 20})).unwrap()["filter"]["seed"].clone();
    s.execute("actions.stop", json!({})).unwrap();
    let first = pixels(&s);
    assert_eq!(s.actions().list.actions()[0].steps[0].params["seed"], seed);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(pixels(&s) != first);
    s.execute("actions.play", json!({"action": "Fibres"})).unwrap();
    assert!(pixels(&s) == first, "playing the action draws the recorded pattern");
}

/// 0 is a seed like any other here: only a run that names none draws one.
#[test]
fn a_given_seed_repeats_its_pattern() {
    let mut s = session();
    let mut patterns = Vec::new();
    for seed in [json!(0), json!(-7), json!(12), json!(4_000_000_000_u32)] {
        let (_, first) = drawn(&mut s, FIBERS, json!({"seed": seed}));
        assert!(drawn(&mut s, FIBERS, json!({"seed": seed})).1 == first, "seed {seed}");
        assert!(drawn(&mut s, "filter.lastFilter", json!({})).1 == first, "seed {seed}: Last Filter");
        assert!(!patterns.contains(&first), "seed {seed} has its own pattern");
        patterns.push(first);
    }
}

#[test]
fn smart_filters_keep_their_pattern() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(FIBERS, json!({})).unwrap();
    let first = pixels(&s);
    let stored = {
        let st = s.active().unwrap();
        let LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
        smart.smart_filters[0].params["seed"].clone()
    };
    assert!(stored.is_u64(), "the smart filter stores the seed: {stored}");
    // Hidden and shown again: both render the object anew.
    for visible in [false, true] {
        s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": visible})).unwrap();
    }
    assert!(pixels(&s) == first);
    // One from before, with no seed or seed 0, renders seed 0.
    let mut render = |params: Value| {
        s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": params, "replace": true})).unwrap();
        pixels(&s)
    };
    let none = render(json!({"variance": 16}));
    assert!(render(json!({"variance": 16, "seed": 0})) == none);
    assert!(render(json!({"variance": 16})) == none, "rendered again");
}
