use super::box_blur_multichannel_tests::{channels, converted, steps_of};
use serde_json::json;

#[test]
fn adjustments_act_on_the_three_inks_as_one_undoable_step() {
    for (id, label) in [("image.adjustments.invert", "Invert"), ("image.adjustments.equalize", "Equalize")] {
        let mut s = converted(8);
        let before = channels(&s);
        let steps = steps_of(&s);
        let mark = s.journal.len();
        assert!(s.is_enabled(id), "{id}: {:?}", s.disabled_reason(id));
        s.execute(id, json!({})).unwrap();
        let after = channels(&s);
        for ink in 0..3 {
            assert_ne!(after[ink], before[ink], "{id} ink {ink}");
        }
        assert_eq!(after[3], before[3]);
        assert_eq!(s.journal.len(), mark + 1);
        assert!(s.journal[mark].1.get("target").is_none());
        assert_eq!((steps_of(&s), s.active().unwrap().history.undo_label()), (steps + 1, Some(label)));
        s.undo();
        assert_eq!(channels(&s), before);

        for target in [json!({"target":{"channel":0}}), json!({})] {
            if target.get("target").is_none() {
                s.execute("channel.target", json!({"channel":0})).unwrap();
            }
            s.execute(id, target).unwrap();
            let one = channels(&s);
            assert_eq!(one[0], after[0]);
            assert_eq!(one[1..], before[1..]);
            s.undo();
        }
    }
}
