//! #32280: Tree's Arrangement picks a fixed tree, and Randomize Shapes draws another one on every run.

use serde_json::{Value, json};

use crate::Session;
use crate::filters_ext::DRAWN_SEED;

const TREE: &str = "filter.render.tree";

/// What a run with `params` draws on an empty layer, and the seed it reports.
fn run(s: &mut Session, params: Value) -> (Vec<f32>, u64) {
    let reply = s.execute(TREE, params).unwrap();
    let st = s.active().unwrap();
    let drawn = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds());
    s.execute("edit.undo", json!({})).unwrap();
    (drawn, reply["seed"].as_u64().unwrap())
}

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

#[test]
fn an_arrangement_is_a_fixed_tree_and_a_recorded_seed_keeps_its_own() {
    let mut s = session();
    let first = run(&mut s, json!({"arrangement": 1.0}));
    let second = run(&mut s, json!({"arrangement": 2}));
    assert_ne!(first.0, second.0);
    assert_eq!(run(&mut s, json!({"arrangement": 2.0, "randomizeShapes": false})), second);
    assert_eq!(run(&mut s, json!({})), first, "the default tree is the one it was");
    // A step recorded with a seed, also as its dialog sends it again; another Arrangement chosen there counts.
    let recorded = run(&mut s, json!({"seed": 700}));
    assert_eq!(recorded.1, 700);
    assert_eq!(run(&mut s, json!({"seed": 700, "arrangement": 1})), recorded);
    assert_eq!(run(&mut s, json!({"seed": 700, "arrangement": 2})), second);
}

#[test]
fn random_shapes_differ_and_can_be_repeated_by_their_seed() {
    let mut s = session();
    let random = json!({"randomizeShapes": true, "arrangement": 2});
    let (one, other) = (run(&mut s, random.clone()), run(&mut s, random.clone()));
    assert_ne!(one.0, other.0);
    assert_eq!(run(&mut s, json!({"seed": one.1})), one);
    // The dialog's preview and its OK share a seed. The step stays random.
    let mut drawn = random;
    drawn[DRAWN_SEED] = json!(4321);
    assert_eq!(run(&mut s, drawn.clone()), run(&mut s, drawn));
    let (_, step) = s.journal.iter().rfind(|(id, _)| id == TREE).unwrap();
    assert!(step.get(DRAWN_SEED).is_none() && step["randomizeShapes"] == true, "{step}");
}
