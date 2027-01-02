//! #27281, #29471, #29801, #32167, #32459: Add Noise, Diffuse, Extrude, Tiles and Wind draw a new pattern on every run,
//! as in the reference application, unless the call names a nonzero seed or settings that are not random.

use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

/// Every random setting of the five filters.
fn random_runs() -> Vec<(&'static str, Value)> {
    vec![
        ("filter.noise.addNoise", json!({"amount": 20, "distribution": "uniform"})),
        ("filter.noise.addNoise", json!({"amount": 20, "distribution": "gaussian", "monochromatic": true})),
        ("filter.stylize.diffuse", json!({})),
        ("filter.stylize.diffuse", json!({"mode": "normal"})),
        ("filter.stylize.diffuse", json!({"mode": "darkenOnly"})),
        ("filter.stylize.diffuse", json!({"mode": "lightenOnly"})),
        ("filter.stylize.extrude", json!({})),
        ("filter.stylize.extrude", json!({"type": "blocks", "size": 8, "depth": 20, "depthMode": "random"})),
        ("filter.stylize.extrude", json!({"type": "pyramids", "size": 8, "depth": 20, "depthMode": "random"})),
        ("filter.stylize.tiles", json!({"count": 6, "maxOffset": 30})),
        ("filter.stylize.wind", json!({"method": "wind"})),
        ("filter.stylize.wind", json!({"method": "blast"})),
        ("filter.stylize.wind", json!({"method": "stagger", "direction": "fromLeft"})),
    ]
}

fn fixed_runs() -> Vec<(&'static str, Value)> {
    vec![
        ("filter.stylize.diffuse", json!({"mode": "anisotropic"})),
        ("filter.stylize.extrude", json!({"type": "blocks", "size": 8, "depth": 20, "depthMode": "levelBased"})),
        ("filter.stylize.extrude", json!({"type": "pyramids", "size": 8, "depth": 20, "depthMode": "levelBased"})),
    ]
}

/// A layer of clouds, on which another pattern gives other pixels.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 96, "height": 64})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.render.clouds", json!({"seed": 3})).unwrap();
    s
}

fn smart_session() -> Session {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s
}

/// The active layer's pixels, a smart object's as rendered.
fn pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
}

/// Runs `id` with `params`, returns the pixels it gave and undoes it, so that every run starts from the same state.
fn drawn(s: &mut Session, id: &str, params: Value) -> Vec<f32> {
    s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let out = pixels(s);
    s.execute("edit.undo", json!({})).unwrap();
    out
}

/// `params` with `more` on top.
fn with(params: &Value, more: Value) -> Value {
    let mut out = params.clone();
    out.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    out
}

fn stored_params(s: &Session) -> Value {
    let st = s.active().unwrap();
    let LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    smart.smart_filters[0].params.clone()
}

#[test]
fn runs_without_a_seed_or_with_seed_0_draw_a_new_pattern() {
    let mut s = session();
    for (id, params) in random_runs() {
        for params in [params.clone(), with(&params, json!({"seed": 0}))] {
            let first = drawn(&mut s, id, params.clone());
            assert!(drawn(&mut s, id, params.clone()) != first, "{id} {params}: a second run from the same state");
            assert!(drawn(&mut s, "filter.lastFilter", json!({})) != first, "{id} {params}: Last Filter");
        }
    }
}

#[test]
fn a_nonzero_seed_repeats_its_pattern() {
    let mut s = session();
    for (id, params) in random_runs() {
        let seeded = with(&params, json!({"seed": 37}));
        let first = drawn(&mut s, id, seeded.clone());
        assert!(drawn(&mut s, id, seeded.clone()) == first, "{id} {seeded}");
        assert!(drawn(&mut s, "filter.lastFilter", json!({})) == first, "{id} {seeded}: Last Filter");
        assert!(drawn(&mut s, id, with(&params, json!({"seed": 38}))) != first, "{id} {seeded}: another seed");
    }
}

#[test]
fn settings_that_are_not_random_repeat_their_result() {
    let mut s = session();
    for (id, params) in fixed_runs() {
        let first = drawn(&mut s, id, params.clone());
        assert!(drawn(&mut s, id, with(&params, json!({"seed": 0, "_drawnSeed": 77}))) == first, "{id} {params}: from its dialog");
        assert!(drawn(&mut s, "filter.lastFilter", json!({})) == first, "{id} {params}: Last Filter");
    }
}

/// The dialog sends the seed it drew for its preview beside the Seed field's 0.
#[test]
fn a_seed_drawn_by_the_dialog_is_used_once_and_left_out_of_the_step() {
    for (id, params) in random_runs() {
        let mut s = session();
        let previewed = drawn(&mut s, id, with(&params, json!({"seed": 77})));
        s.execute("actions.record", json!({"name": "Random"})).unwrap();
        s.execute(id, with(&params, json!({"seed": 0, "_drawnSeed": 77}))).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        assert!(pixels(&s) == previewed, "{id} {params}: OK applies the previewed pattern");
        s.execute("edit.undo", json!({})).unwrap();
        assert!(drawn(&mut s, "filter.lastFilter", json!({})) != previewed, "{id} {params}: Last Filter");
        assert!(drawn(&mut s, "actions.play", json!({"action": "Random"})) != previewed, "{id} {params}: the played step");
        let step = s.actions().list.actions()[0].steps[0].params.clone();
        assert_eq!((step["seed"].as_f64(), step.get("_drawnSeed")), (Some(0.0), None), "{id}: {step}");
        s.execute("actions.save", json!({"action": "Random"})).unwrap_or_else(|e| panic!("{id} {step}: {e}"));
    }
}

#[test]
fn recording_a_step_again_leaves_the_drawn_seed_out() {
    let mut s = session();
    for (index, (id, params)) in random_runs().into_iter().enumerate() {
        let name = format!("Random {index}");
        s.actions_mut().list.push(Action::new(name.clone(), vec![ActionStep::new(id, params.clone())])).unwrap();
        s.execute("actions.recordAgain", json!({"action": name, "step": 0, "params": with(&params, json!({"seed": 0, "_drawnSeed": 77}))})).unwrap();
        let step = &s.actions().list.actions()[index].steps[0].params;
        assert_eq!((step["seed"].as_f64(), step.get("_drawnSeed")), (Some(0.0), None), "{id}: {step}");
    }
}

#[test]
fn a_new_smart_filter_keeps_the_pattern_it_was_drawn_with() {
    for (id, params) in random_runs() {
        let mut s = smart_session();
        s.execute(id, params.clone()).unwrap();
        let first = pixels(&s);
        assert!(stored_params(&s)["seed"].as_u64().is_some_and(|seed| seed != 0), "{id} {params}: the smart filter records its seed");
        // Hidden and shown again: both render the object anew.
        for visible in [false, true] {
            s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": visible})).unwrap();
        }
        assert!(pixels(&s) == first, "{id} {params}");
    }
}

/// Smart filters from before have no seed, or seed 0, and render the pattern of seed 0 as they did.
#[test]
fn an_older_smart_filter_without_a_seed_keeps_its_pattern() {
    for (id, params) in random_runs() {
        let mut s = smart_session();
        s.execute(id, with(&params, json!({"seed": 5}))).unwrap();
        let mut render = |params: Value| {
            s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": params, "replace": true})).unwrap();
            pixels(&s)
        };
        let none = render(params.clone());
        let other = render(with(&params, json!({"seed": 6})));
        assert!(render(with(&params, json!({"seed": 0}))) == none, "{id} {params}: seed 0");
        assert!(render(params.clone()) == none, "{id} {params}: rendered again");
        assert!(none != other, "{id} {params}");
    }
}
