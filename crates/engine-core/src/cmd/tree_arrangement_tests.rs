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

/// What the active layer holds, after Last Filter has run on a new layer of Tree.
fn layer_pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
}

#[test]
fn last_filter_repeats_tree_and_a_random_one_draws_a_new_tree() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    // A random run, as its dialog sends it with the seed drawn for its preview.
    s.execute(TREE, json!({"newLayer": true, "randomizeShapes": true, DRAWN_SEED: 4321})).unwrap();
    let drawn = layer_pixels(&s);
    assert_eq!(crate::filters::last_filter(&s).unwrap().0, TREE);
    assert!(s.is_enabled("filter.lastFilter"));
    let layers = s.active().unwrap().doc.layer_count();
    s.execute("filter.lastFilter", json!({})).unwrap();
    let (id, step) = s.journal.last().unwrap();
    assert_eq!(id, TREE);
    assert!(step["randomizeShapes"] == true && step.get("seed").is_none(), "{step}");
    assert_eq!(s.active().unwrap().doc.layer_count(), layers + 1, "Tree's own newLayer carries over");
    assert_ne!(layer_pixels(&s), drawn, "the repeat draws another tree");
    // A fixed Arrangement repeats as the same tree.
    s.execute(TREE, json!({"newLayer": true, "arrangement": 3})).unwrap();
    let fixed = layer_pixels(&s);
    s.execute("filter.lastFilter", json!({})).unwrap();
    assert_eq!(layer_pixels(&s), fixed);
}

#[test]
fn last_filter_refuses_tree_on_a_smart_object_as_tree_does() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    s.execute(TREE, json!({})).unwrap();
    assert!(s.is_enabled("filter.lastFilter"));
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert!(!s.is_enabled(TREE));
    assert!(!s.is_enabled("filter.lastFilter"));
    assert!(s.execute("filter.lastFilter", json!({})).is_err());
    // A Tree that drew on a new layer repeats on one, which a Smart Object takes.
    s.execute(TREE, json!({"newLayer": true})).unwrap();
    assert!(s.is_enabled("filter.lastFilter"));
    assert!(s.execute("filter.lastFilter", json!({})).is_ok());
}
