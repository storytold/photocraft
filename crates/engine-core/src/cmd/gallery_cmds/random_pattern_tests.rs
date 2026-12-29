//! #28574, #28770: Spatter, Sprayed Strokes, Diffuse Glow and Ocean Ripple draw a new pattern on every run, as in the
//! reference application, unless the call names a nonzero seed. The other gallery filters give the same result every time.

use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::ActionsExt;

const RANDOM: [&str; 4] = ["spatter", "sprayedStrokes", "diffuseGlow", "oceanRipple"];

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.render.clouds", json!({"seed": 3})).unwrap();
    s
}

fn smart_session() -> Session {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s
}

fn pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
}

/// Runs `id` and undoes it, so that every run starts from the same picture.
fn drawn(s: &mut Session, id: &str, params: Value) -> Vec<f32> {
    s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let out = pixels(s);
    s.execute("edit.undo", json!({})).unwrap();
    out
}

fn stack(effects: &[Value]) -> Value {
    json!({"effects": effects})
}

/// The ways to run `filter` with its settings `params`: its own command, and a stack with the settings nested or flat.
fn runs(filter: &str, params: &Value) -> [(String, Value); 3] {
    let mut flat = params.clone();
    flat["filter"] = json!(filter);
    [
        (format!("filter.gallery.{filter}"), params.clone()),
        (super::GALLERY.into(), stack(&[json!({"filter": filter, "params": params})])),
        (super::GALLERY.into(), stack(&[flat])),
    ]
}

fn stored_params(s: &Session) -> Value {
    let st = s.active().unwrap();
    let LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    smart.smart_filters[0].params.clone()
}

#[test]
fn runs_without_a_seed_or_with_seed_0_draw_a_new_pattern() {
    let mut s = session();
    for filter in RANDOM {
        for params in [json!({}), json!({"seed": 0})] {
            for (id, params) in runs(filter, &params) {
                let first = drawn(&mut s, &id, params.clone());
                assert!(drawn(&mut s, &id, params.clone()) != first, "{id} {params}: a second run");
                assert!(drawn(&mut s, "filter.lastFilter", json!({})) != first, "{id} {params}: Last Filter");
            }
        }
    }
}

#[test]
fn a_nonzero_seed_repeats_its_pattern() {
    let mut s = session();
    for filter in RANDOM {
        let [first, second, third] = runs(filter, &json!({"seed": 37})).map(|(id, params)| {
            let first = drawn(&mut s, &id, params.clone());
            assert!(drawn(&mut s, &id, params.clone()) == first, "{id} {params}");
            assert!(drawn(&mut s, "filter.lastFilter", json!({})) == first, "{id} {params}: Last Filter");
            first
        });
        assert!(first == second && second == third, "{filter}: one seed gives one pattern however it is run");
        for (id, params) in runs(filter, &json!({"seed": 38})) {
            assert!(drawn(&mut s, &id, params) != first, "{id}: another seed");
        }
    }
}

#[test]
fn the_other_gallery_filters_repeat_their_result() {
    let mut s = session();
    for filter in super::GalleryFilter::ALL.iter().map(|f| f.key()).filter(|key| !RANDOM.contains(key)) {
        for (id, params) in runs(filter, &json!({})) {
            let first = drawn(&mut s, &id, params.clone());
            assert!(drawn(&mut s, &id, params) == first, "{id} {filter}");
        }
    }
}

/// The gallery window sends the seed it drew for its preview beside the stack.
#[test]
fn a_seed_drawn_by_the_window_is_used_once_and_left_out_of_the_step() {
    for filter in RANDOM {
        let mut s = session();
        let effects = |params: Value| json!({"effects": [{"filter": "cutout"}, {"filter": filter, "params": params, "visible": true}]});
        let from_window = effects(json!({"_drawnSeed": 77}));
        let previewed = drawn(&mut s, super::GALLERY, effects(json!({"seed": 77})));
        s.execute("actions.record", json!({"name": "Random"})).unwrap();
        s.execute(super::GALLERY, from_window).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        assert!(pixels(&s) == previewed, "{filter}: OK applies the previewed pattern");
        s.execute("edit.undo", json!({})).unwrap();
        assert!(drawn(&mut s, "filter.lastFilter", json!({})) != previewed, "{filter}: Last Filter");
        assert!(drawn(&mut s, "actions.play", json!({"action": "Random"})) != previewed, "{filter}: the played step");
        let step = s.actions().list.actions()[0].steps[0].params.clone();
        assert_eq!(step["effects"][1]["params"], json!({}), "{filter}: {step}");
        s.execute("actions.save", json!({"action": "Random"})).unwrap_or_else(|e| panic!("{filter} {step}: {e}"));
    }
}

#[test]
fn a_new_smart_filter_keeps_the_pattern_it_was_drawn_with() {
    for filter in RANDOM {
        for (id, params) in runs(filter, &json!({})) {
            let mut s = smart_session();
            s.execute(&id, params.clone()).unwrap();
            let first = pixels(&s);
            s.execute("layer.smartFilter.disableSmartFilters", json!({})).unwrap();
            assert!(pixels(&s) != first, "{id} {params}: hidden");
            s.execute("layer.smartFilter.disableSmartFilters", json!({})).unwrap();
            assert!(pixels(&s) == first, "{id} {params}: hidden and shown again");
            let stored = stored_params(&s);
            assert!(stored.to_string().contains("\"seed\":"), "{id}: {stored}");
            s.execute("edit.undo", json!({})).unwrap();
            s.execute("edit.undo", json!({})).unwrap();
            s.execute("edit.undo", json!({})).unwrap();
            assert!(drawn(&mut s, &id, params.clone()) != first, "{id} {params}: a second new smart filter");
        }
    }
}

/// A smart filter stored before there was a seed keeps its look: seed 0 is the pattern that every run used to draw.
#[test]
fn a_stored_smart_filter_without_a_seed_keeps_its_look() {
    for filter in RANDOM {
        let filter = super::GalleryFilter::from_key(filter).unwrap();
        for params in [json!({}), json!({"seed": 0})] {
            assert_eq!(super::effect_from_json(filter, &params, &json!({})), photocraft_algo::GalleryEffect::new(filter), "{params}");
        }
        assert_eq!(super::effect_from_json(filter, &json!({"seed": 5}), &json!({})).seed, 5);
    }
}

#[test]
fn two_effects_of_one_stack_draw_different_patterns() {
    let mut params =
        json!({"effects": [{"filter": "spatter"}, {"filter": "cutout"}, {"filter": "spatter", "params": {"seed": 9}}, {"filter": "spatter", "params": {}}]});
    super::resolve_seeds(&mut params);
    let effects = &params["effects"];
    let seeds = [&effects[0]["seed"], &effects[2]["params"]["seed"], &effects[3]["params"]["seed"]].map(|seed| seed.as_u64().unwrap());
    assert!(seeds[0] != 0 && seeds[1] == 9 && seeds[2] != 0 && seeds[0] != seeds[2], "{params}");
    assert_eq!(effects[1], json!({"filter": "cutout"}));
}

/// Record Again adds the Seed row's 0 to a step; it still goes into an action file, which holds no seed.
#[test]
fn a_step_with_seed_0_is_saved_to_an_action_file_and_one_with_a_seed_is_not() {
    for filter in RANDOM {
        for (params, saved) in [(json!({}), true), (json!({"seed": 0}), true), (json!({"seed": 5}), false)] {
            let mut s = session();
            let step = crate::actions_cmds::ActionStep::new(format!("filter.gallery.{filter}"), params.clone());
            s.actions_mut().list.push(crate::actions_cmds::Action::new("Random", vec![step])).unwrap();
            assert_eq!(s.execute("actions.save", json!({"action": "Random"})).is_ok(), saved, "{filter} {params}");
        }
    }
}
