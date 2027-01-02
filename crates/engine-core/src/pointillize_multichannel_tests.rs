//! Pointillize runs on all selected inks as a single edit (#31670).

use serde_json::json;

use super::box_blur_multichannel_tests::{channels, converted, steps_of};

const ID: &str = "filter.pixelate.pointillize";

fn set_ink_background(s: &mut crate::Session, level: f32) {
    s.execute("channel.target", json!({"channel":0})).unwrap();
    s.tools.background = [level, level, level, 1.0];
    s.execute("channel.target", json!({"channel":"composite"})).unwrap();
}

#[test]
fn last_filter_reads_the_new_ink_swatch() {
    let params = json!({"cellSize":7,"seed":19});
    let mut repeat = converted(8);
    let mut direct = converted(8);
    for s in [&mut repeat, &mut direct] {
        set_ink_background(s, 0.2);
        s.execute(ID, params.clone()).unwrap();
        set_ink_background(s, 0.8);
    }
    repeat.execute("filter.lastFilter", json!({})).unwrap();
    direct.execute(ID, params).unwrap();
    assert!(channels(&repeat) == channels(&direct), "the repeated filter uses the current background");
}

#[test]
fn recording_only_keeps_an_explicit_background() {
    for params in [json!({"cellSize":7,"seed":19}), json!({"cellSize":7,"seed":19,"background":[0.3,0.3,0.3,1.0]})] {
        let mut s = converted(8);
        s.execute("actions.record", json!({"name":"Dots"})).unwrap();
        s.execute(ID, params.clone()).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        let result = s.execute("actions.get", json!({"action":"Dots"})).unwrap();
        assert_eq!(result["steps"], json!([[ID, params]]));
    }
}

#[test]
fn each_ink_matches_its_own_seeded_run_and_one_undo_restores_every_ink() {
    let params = json!({"cellSize": 7, "seed": 19});
    let mut s = converted(8);
    set_ink_background(&mut s, 0.45);
    assert_ne!(s.tools.background, s.tools.other_colors[1]);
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
        single.tools.background = [0.45, 0.45, 0.45, 1.0];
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
