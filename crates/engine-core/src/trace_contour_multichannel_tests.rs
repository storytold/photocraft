//! #32294: right after Image > Mode > Multichannel every ink is the target, and Trace Contour runs on every
//! ink as one step, as the filters of #27246 do.

use serde_json::json;

use super::box_blur_multichannel_tests::{channels, converted, doc, steps_of};

const ID: &str = "filter.stylize.traceContour";

fn params() -> serde_json::Value {
    json!({"level": 128, "edge": "lower"})
}

#[test]
fn trace_contour_right_after_the_conversion_changes_every_ink_as_if_each_was_targeted_alone() {
    for depth in [8, 16, 32] {
        let mut alone = converted(depth);
        let before = channels(&alone);
        for ink in 0..3 {
            alone.execute("channel.target", json!({"channel": ink})).unwrap();
            alone.execute(ID, params()).unwrap();
        }
        let mut s = converted(depth);
        assert!(s.is_enabled(ID), "{depth}-bit: {:?}", s.disabled_reason(ID));
        s.execute(ID, params()).unwrap_or_else(|e| panic!("{depth}-bit: {e}"));
        let after = channels(&s);
        for ink in 0..3 {
            assert_ne!(after[ink], before[ink], "{depth}-bit: ink {ink}");
            assert_eq!(after[ink], channels(&alone)[ink], "{depth}-bit: ink {ink}");
        }
        assert_eq!(after[3], before[3], "{depth}-bit: the alpha channel stays");
        assert!(doc(&s).is_multichannel_inks_only(), "{depth}-bit: the Background row stays empty");
    }
}

#[test]
fn trace_contour_is_one_step_that_one_undo_takes_back_and_every_ink_stays_targeted() {
    let mut s = converted(8);
    let (before, count) = (channels(&s), steps_of(&s));
    // `start` is how the dialog's OK runs it.
    s.start(ID, params()).unwrap();
    assert_eq!((steps_of(&s), s.active().unwrap().history.undo_label()), (count + 1, Some("Trace Contour")));
    assert!(s.active().unwrap().channel_view.all_inks);
    s.undo();
    assert_eq!((channels(&s), steps_of(&s)), (before, count));
    assert!(s.active().unwrap().channel_view.all_inks);
}

/// One channel that is targeted is filtered alone, as before the fix. One that is named used to be
/// refused right after the conversion and now is filtered alone too.
#[test]
fn trace_contour_on_one_targeted_or_named_channel_changes_only_that_channel() {
    for channel in [0, 1, 3] {
        for named in [false, true] {
            let mut s = converted(8);
            let before = channels(&s);
            if named {
                let mut p = params();
                p["target"] = json!({"channel": channel});
                s.execute(ID, p).unwrap();
            } else {
                s.execute("channel.target", json!({"channel": channel})).unwrap();
                s.execute(ID, params()).unwrap();
            }
            let changed: Vec<usize> = channels(&s).iter().zip(&before).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
            assert_eq!(changed, [channel], "named: {named}");
        }
    }
}
