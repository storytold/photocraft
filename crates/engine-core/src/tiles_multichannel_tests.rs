//! Tiles on all inks must use the same arrangement on each plate (#32178).

use photocraft_geom::Rect;
use serde_json::json;

use super::box_blur_multichannel_tests::{channels, converted, doc, steps_of};
use crate::Session;
use crate::filters::last_param;
use crate::jobs::Started;

const TILES: &str = "filter.stylize.tiles";

#[test]
fn tiles_on_every_ink_matches_individual_runs_and_one_undo_restores_all_plates() {
    let params = json!({"count": 4, "maxOffset": 80, "seed": 37});
    let mut s = converted(8);
    let before = channels(&s);
    let count = steps_of(&s);
    assert!(s.is_enabled(TILES), "{:?}", s.disabled_reason(TILES));
    s.start(TILES, params.clone()).unwrap();
    let after = channels(&s);
    assert_eq!(steps_of(&s), count + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Tiles"));
    assert!(s.active().unwrap().channel_view.all_inks);
    assert!(doc(&s).is_multichannel_inks_only());
    assert_eq!(after[3], before[3], "alpha");
    for ink in 0..3 {
        let mut alone = converted(8);
        alone.execute("channel.target", json!({"channel": ink})).unwrap();
        alone.execute(TILES, params.clone()).unwrap();
        let mut expected = before.clone();
        expected[ink] = after[ink].clone();
        assert_ne!(after[ink], before[ink], "ink {ink}");
        assert_eq!(channels(&alone), expected, "ink {ink}");
    }
    s.undo();
    assert_eq!(channels(&s), before);
    assert!(s.active().unwrap().channel_view.all_inks);
}

#[test]
fn tiles_without_a_seed_moves_matching_inks_together() {
    let mut s = converted(8);
    s.edit("Matching inks", |doc, _| {
        doc.channels[1].surface = doc.channels[0].surface.clone();
        Ok(())
    })
    .unwrap();
    let before = channels(&s);
    s.execute(TILES, json!({"count": 4, "maxOffset": 80})).unwrap();
    let after = channels(&s);
    assert_ne!(after[0], before[0]);
    assert_eq!(after[0], after[1]);
}

/// The picture of `converted`, an alpha channel included, converted by `Session::start` as the headless runner's
/// `command_begin` does, with no other document and no channel picked afterwards.
fn converted_by_start() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha", "fill": "black"})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 10, 24), &[0.1, 0.9, 0.6, 1.0]);
        surface.fill_rect(Rect::new(10, 0, 32, 9), &[0.8, 0.2, 0.6, 1.0]);
        surface.fill_rect(Rect::new(18, 12, 30, 20), &[0.4, 0.2, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(matches!(s.start("image.mode.multichannel", json!({})).unwrap(), Started::Done(_)));
    s
}

/// `Session::start` doesn't sync the swatches after a command: the conversion has to, or the gaps take the pixel pair.
#[test]
fn tiles_right_after_a_conversion_by_start_fills_the_gaps_as_each_ink_alone() {
    let params = json!({"count": 4, "maxOffset": 80, "seed": 37});
    let mut s = converted_by_start();
    assert!(s.tools.several_on, "the conversion leaves every ink together with their swatches");
    let before = channels(&s);
    assert!(matches!(s.start(TILES, params.clone()).unwrap(), Started::Done(_)));
    let after = channels(&s);
    for ink in 0..3 {
        let mut alone = converted_by_start();
        alone.execute("channel.target", json!({"channel": ink})).unwrap();
        alone.execute(TILES, params.clone()).unwrap();
        assert_ne!(after[ink], before[ink], "ink {ink}");
        assert_eq!(channels(&alone)[ink], after[ink], "ink {ink}");
    }
}

/// Targeting the composite again selects every ink without a layer: the plates are the surfaces Tiles works on.
#[test]
fn tiles_on_every_ink_needs_no_selected_layer() {
    let params = json!({"count": 4, "maxOffset": 80, "seed": 37});
    let mut s = converted(8);
    s.execute("select.deselectLayers", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(s.active().unwrap().active_layer.is_none());
    assert!(s.is_enabled(TILES), "{:?}", s.disabled_reason(TILES));
    let before = channels(&s);
    s.execute(TILES, params.clone()).unwrap();
    let after = channels(&s);
    for ink in 0..3 {
        let mut alone = converted(8);
        alone.execute("channel.target", json!({"channel": ink})).unwrap();
        alone.execute(TILES, params.clone()).unwrap();
        assert_ne!(after[ink], before[ink], "ink {ink}");
        assert_eq!(channels(&alone)[ink], after[ink], "ink {ink}");
    }
    // A layer the call names is still looked up.
    let mut named = converted(8);
    named.execute("select.deselectLayers", json!({})).unwrap();
    named.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(named.execute(TILES, json!({"layer": "No such layer"})).is_err());
    assert_eq!(channels(&named), channels(&converted(8)));
}

/// What a run that failed on a later ink noted for the next call that leaves its settings out is taken back with it.
#[test]
fn a_run_that_fails_on_a_later_ink_keeps_the_settings_of_the_last_successful_run() {
    let mut s = converted(8);
    let remembered = |s: &Session| (last_param(s, TILES, "count"), last_param(s, TILES, "maxOffset"));
    assert_eq!(remembered(&s), (None, None));
    // The document has no channel 99: the first plate runs and the second fails.
    assert!(s.dispatch_on_each_ink(TILES, json!({"count": 7, "maxOffset": 33, "seed": 1}), &[0, 99]).is_err());
    assert_eq!(remembered(&s), (None, None), "nothing ran before it");
    s.execute(TILES, json!({"count": 4, "maxOffset": 80, "seed": 37})).unwrap();
    assert_eq!(remembered(&s), (Some(json!(4)), Some(json!(80))));
    assert!(s.dispatch_on_each_ink(TILES, json!({"count": 7, "maxOffset": 33, "seed": 1}), &[0, 99]).is_err());
    assert_eq!(remembered(&s), (Some(json!(4)), Some(json!(80))));
    // The next call without them runs with the last successful ones.
    let mut repeated = converted(8);
    repeated.execute(TILES, json!({"count": 4, "maxOffset": 80, "seed": 37})).unwrap();
    let (a, b) = (s.journal.len(), repeated.journal.len());
    s.execute(TILES, json!({"seed": 5})).unwrap();
    repeated.execute(TILES, json!({"seed": 5})).unwrap();
    assert_eq!(channels(&s), channels(&repeated));
    assert_eq!(s.journal.len() - a, repeated.journal.len() - b);
}
