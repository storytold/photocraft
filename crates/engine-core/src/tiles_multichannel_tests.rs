//! Tiles on all inks must use the same arrangement on each plate (#32178).

use serde_json::json;

use super::box_blur_multichannel_tests::{channels, converted, doc, steps_of};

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
