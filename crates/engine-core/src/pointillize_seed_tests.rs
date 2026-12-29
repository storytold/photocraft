//! #31653: Pointillize draws new dots on every run, as in the reference application, unless the call names a nonzero
//! seed. A smart filter keeps the dots it was drawn with, and the seed a dialog drew for its preview stays out of the
//! journal, so Last Filter and a recorded step draw new dots too.

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};
use crate::filters_ext::fresh_seed;
use crate::tests::controlled_draws;

const POINTILLIZE: &str = "filter.pixelate.pointillize";
const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 48, y1: 32 };

/// A gradient layer on which dots at other positions give other colours.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, y) in (0..32).flat_map(|y| (0..48).map(move |x| (x, y))) {
            surface.write_pixel(x, y, &[x as f32 / 47.0, y as f32 / 31.0, (x % 7) as f32 / 6.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The active layer's pixels, a smart object's as rendered.
fn pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(CANVAS)
}

/// Runs `id` with `params`, returns the pixels it gave and undoes it, so that every run starts from the same state.
fn drawn(s: &mut Session, id: &str, params: Value) -> Vec<f32> {
    s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let out = pixels(s);
    s.execute("edit.undo", json!({})).unwrap();
    out
}

fn smart_seed(s: &Session) -> Option<u64> {
    let st = s.active().unwrap();
    let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    sm.smart_filters[0].params.get("seed").and_then(Value::as_u64)
}

#[test]
fn the_generator_never_draws_seed_0() {
    assert_ne!(fresh_seed(), 0);
}

#[test]
fn runs_without_a_seed_or_with_seed_0_draw_new_dots() {
    let _draws = controlled_draws::start(1);
    let mut s = session();
    for params in [json!({"cellSize": 10}), json!({"cellSize": 10, "seed": 0})] {
        let first = drawn(&mut s, POINTILLIZE, params.clone());
        assert_ne!(drawn(&mut s, POINTILLIZE, params.clone()), first, "{params}: a second run from the same state");
        assert_ne!(drawn(&mut s, "filter.lastFilter", json!({})), first, "{params}: Last Filter");
    }
}

#[test]
fn a_recorded_step_draws_new_dots_each_time_it_plays_and_saves_to_atn() {
    let _draws = controlled_draws::start(1);
    let mut s = session();
    s.execute("actions.record", json!({"name": "Dots"})).unwrap();
    s.execute(POINTILLIZE, json!({"cellSize": 10, "seed": 0, "_drawnSeed": 77})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.execute("actions.save", json!({"action": "Dots"})).is_ok(), "a recorded step without a typed seed saves cleanly");
    let first = drawn(&mut s, "actions.play", json!({"action": "Dots"}));
    assert_ne!(drawn(&mut s, "actions.play", json!({"action": "Dots"})), first);
}

#[test]
fn a_nonzero_seed_repeats_its_dots() {
    let mut s = session();
    let first = drawn(&mut s, POINTILLIZE, json!({"cellSize": 10, "seed": 37}));
    assert_eq!(drawn(&mut s, POINTILLIZE, json!({"cellSize": 10, "seed": 37})), first);
    assert_eq!(drawn(&mut s, "filter.lastFilter", json!({})), first, "Last Filter repeats the seed too");
    assert_ne!(drawn(&mut s, POINTILLIZE, json!({"cellSize": 10, "seed": 38})), first);
}

/// The dialog sends the seed it drew for its preview beside the Seed field's 0.
#[test]
fn a_seed_drawn_by_the_dialog_is_used_once_and_not_kept() {
    let _draws = controlled_draws::start(1);
    let mut s = session();
    let previewed = drawn(&mut s, POINTILLIZE, json!({"cellSize": 10, "seed": 77}));
    assert_eq!(drawn(&mut s, POINTILLIZE, json!({"cellSize": 10, "seed": 0, "_drawnSeed": 77})), previewed, "OK applies the previewed dots");
    assert_eq!(s.journal.iter().rfind(|(id, _)| id == POINTILLIZE).map(|(_, p)| p.clone()), Some(json!({"cellSize": 10, "seed": 0})));
    assert_ne!(drawn(&mut s, "filter.lastFilter", json!({})), previewed, "Last Filter draws new dots");
    let typed = drawn(&mut s, POINTILLIZE, json!({"cellSize": 10, "seed": 37, "_drawnSeed": 77}));
    assert_eq!(typed, drawn(&mut s, POINTILLIZE, json!({"cellSize": 10, "seed": 37})), "a typed seed wins");
}

#[test]
fn recording_the_step_again_does_not_store_the_dialogs_drawn_seed() {
    let mut s = session();
    s.actions_mut().list.push(Action::new("Dots", vec![ActionStep::new(POINTILLIZE, json!({"cellSize": 5}))])).unwrap();
    s.execute("actions.recordAgain", json!({"action": "Dots", "step": 0, "params": {"cellSize": 10, "seed": 0, "_drawnSeed": 77}})).unwrap();
    assert_eq!(s.actions().list.actions()[0].steps[0].params, json!({"cellSize": 10, "seed": 0}));
}

/// Smart filters keep the dots of the seed they were drawn with across re-renders.
#[test]
fn a_new_smart_filter_keeps_the_dots_it_was_drawn_with() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(POINTILLIZE, json!({"cellSize": 10})).unwrap();
    let dots = pixels(&s);
    assert!(smart_seed(&s).is_some_and(|seed| seed != 0), "the smart filter records its seed");
    for visible in [false, true] {
        s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": visible})).unwrap();
    }
    assert_eq!(pixels(&s), dots);
}

/// PSD has no seed for Pointillize: ours is saved beside the filter, so a reopened file renders the same dots.
#[test]
fn a_smart_filter_saved_to_psd_keeps_its_dots() {
    let _draws = controlled_draws::start(1);
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(POINTILLIZE, json!({"cellSize": 10})).unwrap();
    let dots = pixels(&s);
    let file = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap();
    let back = photocraft_io::import("x.psd", &file.bytes).unwrap().document;
    s.add_document(back, None);
    for visible in [false, true] {
        s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": visible})).unwrap();
    }
    assert_eq!(pixels(&s), dots);
}

/// Smart filters from before have no seed, or seed 0, and render the dots of seed 0 as they did.
#[test]
fn an_older_smart_filter_without_a_seed_keeps_its_dots() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(POINTILLIZE, json!({"cellSize": 10, "seed": 5})).unwrap();
    let mut render = |params: Value| {
        s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": params, "replace": true})).unwrap();
        pixels(&s)
    };
    let none = render(json!({"cellSize": 10}));
    let other = render(json!({"cellSize": 10, "seed": 6}));
    assert_eq!(render(json!({"cellSize": 10, "seed": 0})), none);
    assert_eq!(render(json!({"cellSize": 10})), none, "rendered again");
    assert_ne!(none, other);
}
