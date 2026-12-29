//! Pointillize runs on all selected inks as a single edit (#31670).

use serde_json::json;

use super::box_blur_multichannel_tests::{channels, converted, steps_of};

const ID: &str = "filter.pixelate.pointillize";

#[test]
fn each_ink_matches_its_own_seeded_run_and_one_undo_restores_every_ink() {
    let params = json!({"cellSize": 7, "seed": 19});
    let mut s = converted(8);
    let before = channels(&s);
    let steps = steps_of(&s);
    assert!(s.is_enabled(ID), "{:?}", s.disabled_reason(ID));
    s.start(ID, params.clone()).unwrap();
    let after = channels(&s);
    assert_eq!(after[3], before[3], "alpha");
    assert_eq!(steps_of(&s), steps + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Pointillize"));
    assert!(s.active().unwrap().channel_view.all_inks);
    for ink in 0..3 {
        let mut single = converted(8);
        single.execute("channel.target", json!({"channel": ink})).unwrap();
        single.execute(ID, params.clone()).unwrap();
        let mut expected = before.clone();
        assert_ne!(after[ink], before[ink], "ink {ink}");
        expected[ink] = after[ink].clone();
        assert_eq!(channels(&single), expected, "ink {ink} targeted alone");
    }
    s.undo();
    assert_eq!(channels(&s), before);
    assert!(s.active().unwrap().channel_view.all_inks);
}

#[test]
fn matching_inks_receive_the_same_dots_even_without_a_seed() {
    for params in [json!({}), json!({"seed": 51})] {
        let mut s = converted(8);
        s.edit("Match inks", |doc, _| {
            doc.channels[1].surface = doc.channels[0].surface.clone();
            Ok(())
        })
        .unwrap();
        let before = channels(&s);
        s.execute(ID, params).unwrap();
        let after = channels(&s);
        assert_ne!(after[0], before[0]);
        assert_eq!(after[0], after[1]);
    }
}
