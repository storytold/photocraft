//! #30235: Clouds and Difference Clouds run in a Multichannel document right after conversion,
//! drawing one shared seed across every ink plate in one history step without storing a seed in
//! Last Filter or recorded actions, while leaving alpha channels and the empty Background untouched.

use photocraft_doc::Document;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 32, y1: 24 };
const CLOUDS: &str = "filter.render.clouds";
const DIFFERENCE: &str = "filter.render.differenceClouds";

fn converted(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "depth": depth, "background": "white"})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha", "fill": "black"})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 10, 24), &[0.1, 0.9, 0.6, 1.0]);
        surface.fill_rect(Rect::new(10, 0, 32, 9), &[0.8, 0.2, 0.6, 1.0]);
        surface.fill_rect(Rect::new(18, 12, 30, 20), &[0.4, 0.2, 0.1, 1.0]);
        doc.channels[0].surface.fill_rect(Rect::new(4, 4, 20, 20), &[1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.active().unwrap().channel_view.all_inks, "conversion targets every ink");
    s
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn channels(s: &Session) -> Vec<Vec<f32>> {
    doc(s).channels.iter().map(|c| c.surface.read_region(CANVAS)).collect()
}

fn steps_of(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn clouds_and_difference_clouds_are_enabled_and_share_one_pattern_across_inks() {
    for depth in [8, 16] {
        for (id, step_name) in [(CLOUDS, "Clouds"), (DIFFERENCE, "Difference Clouds")] {
            let mut s = converted(depth);
            let before = channels(&s);
            let count = steps_of(&s);
            assert!(s.is_enabled(id), "{depth}-bit {id}: {:?}", s.disabled_reason(id));

            let reply = s.execute(id, json!({})).unwrap_or_else(|e| panic!("{depth}-bit {id}: {e}"));
            let seed = reply["filter"]["seed"].as_u64().expect("drawn seed in filter reply");
            assert_ne!(seed, 0, "{depth}-bit {id} draws a nonzero seed");

            let after = channels(&s);
            let mut alone = converted(depth);
            for ink in 0..3 {
                alone.execute("channel.target", json!({"channel": ink})).unwrap();
                // Single-channel targeting switches the swatches to MASK_COLORS; match the all-inks pair.
                alone.execute("tools.setColors", json!({"foreground": [0.0, 0.0, 0.0, 1.0], "background": [1.0, 1.0, 1.0, 1.0]})).unwrap();
                alone.execute(id, json!({"seed": seed})).unwrap();
                assert_ne!(after[ink], before[ink], "{depth}-bit {id}: ink {ink} changed");
                assert_eq!(after[ink], channels(&alone)[ink], "{depth}-bit {id}: ink {ink} matches single-channel run");
            }
            if id == CLOUDS {
                assert_eq!(after[0], after[1], "{depth}-bit Clouds shares pattern between Cyan and Magenta");
                assert_eq!(after[1], after[2], "{depth}-bit Clouds shares pattern between Magenta and Yellow");
            }
            assert_eq!(after[3], before[3], "{depth}-bit {id}: alpha channel untouched");
            assert!(doc(&s).is_multichannel_inks_only(), "{depth}-bit {id}: Background row stays empty");
            assert_eq!((steps_of(&s), s.active().unwrap().history.undo_label()), (count + 1, Some(step_name)));

            s.undo();
            assert_eq!((channels(&s), steps_of(&s)), (before, count));
            assert!(s.active().unwrap().channel_view.all_inks);
        }
    }
}

#[test]
fn consecutive_runs_last_filter_and_recorded_action_draw_fresh_patterns() {
    for id in [CLOUDS, DIFFERENCE] {
        let mut s = converted(8);
        s.execute("actions.record", json!({"name": format!("Rec-{id}")})).unwrap();
        s.execute(id, json!({})).unwrap();
        s.execute("actions.stop", json!({})).unwrap();

        let recorded_steps = s.execute("actions.get", json!({"action": format!("Rec-{id}")})).unwrap()["steps"].clone();
        assert_eq!(recorded_steps, json!([[id, {}]]), "recorded step must omit target and seed: {recorded_steps}");

        let first = channels(&s);
        s.execute(id, json!({})).unwrap();
        let second = channels(&s);
        assert_ne!(second[0], first[0], "{id}: second run draws a new pattern");
        assert_eq!(second[3], first[3]);

        assert!(s.is_enabled("filter.lastFilter"), "{id}: {:?}", s.disabled_reason("filter.lastFilter"));
        s.execute("filter.lastFilter", json!({})).unwrap();
        let third = channels(&s);
        assert_ne!(third[0], second[0], "{id}: Last Filter draws a new pattern");
        assert_eq!(third[3], second[3]);
    }
}

#[test]
fn single_targeted_channel_only_changes_that_channel() {
    for id in [CLOUDS, DIFFERENCE] {
        let mut s = converted(8);
        let before = channels(&s);
        s.execute("channel.target", json!({"channel": 1})).unwrap();
        s.execute(id, json!({})).unwrap();
        let after = channels(&s);
        assert_eq!(after[0], before[0], "{id}: untargeted ink 0 stays");
        assert_ne!(after[1], before[1], "{id}: targeted ink 1 changes");
        assert_eq!(after[2], before[2], "{id}: untargeted ink 2 stays");
        assert_eq!(after[3], before[3], "{id}: alpha stays");
    }
}

#[test]
fn explicit_seed_is_preserved_across_inks_and_in_journal() {
    let mut s = converted(8);
    s.execute(CLOUDS, json!({"seed": 77})).unwrap();
    let first = channels(&s);
    assert_eq!(first[0], first[1]);
    assert_eq!(first[1], first[2]);
    let (_, last_params) = crate::filters::last_filter(&s).unwrap();
    assert_eq!(last_params, Value::Object(serde_json::Map::from_iter([("seed".into(), json!(77))])));
}

/// A Multichannel PSD opens with its channels and no layers: the plates have no layer for the filter to start from.
fn layerless(s: &mut Session) {
    s.edit("strip layers", |doc, active| {
        doc.layers.clear();
        *active = None;
        Ok(())
    })
    .unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(s.active().unwrap().channel_view.all_inks && doc(s).layers.is_empty());
}

#[test]
fn layerless_multichannel_keeps_clouds_and_last_filter_disabled() {
    for id in [CLOUDS, DIFFERENCE] {
        let mut s = converted(8);
        s.execute(id, json!({})).unwrap();
        layerless(&mut s);
        let before = channels(&s);
        assert!(!s.is_enabled(id), "{id} needs a layer to start from");
        assert!(!s.is_enabled("filter.lastFilter"), "Last Filter repeating {id} needs a layer too");
        // A layer id that names nothing is no layer either, with the inks or one channel as the target.
        for params in [json!({}), json!({"layer": 999}), json!({"layer": 999, "target": {"channel": 0}})] {
            assert!(s.execute(id, params.clone()).is_err(), "{id} {params}");
        }
        assert!(s.execute("filter.lastFilter", json!({"layer": 999})).is_err());
        assert_eq!(channels(&s), before, "{id}: a refused run leaves every plate as it was");
    }
}

#[test]
fn drawn_seed_past_u32_is_replaced_once_for_the_whole_run() {
    for id in [CLOUDS, DIFFERENCE] {
        let mut s = converted(8);
        let reply = s.execute(id, json!({"_drawnSeed": 4_294_967_296u64})).unwrap();
        let seed = reply["filter"]["seed"].as_u64().expect("drawn seed in filter reply");
        assert!(seed != 0 && u32::try_from(seed).is_ok(), "{id}: one valid seed, got {seed}");
        let after = channels(&s);
        if id == CLOUDS {
            assert_eq!(after[0], after[1]);
            assert_eq!(after[1], after[2]);
        }
    }
}
