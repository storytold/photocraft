//! #30224: right after Image > Mode > Multichannel every ink is the target, and Facet and Fragment
//! run on every ink as one step, as the filters of #27246 do.

use serde_json::json;

use super::box_blur_multichannel_tests::{channels, converted, doc, steps_of};
use crate::Session;
use photocraft_geom::Rect;

/// The command and its history label.
const FILTERS: [(&str, &str); 2] = [("filter.pixelate.facet", "Facet"), ("filter.pixelate.fragment", "Fragment")];

/// The converted picture with one pixel in each ink that contrasts with its flat surroundings.
/// Facet keeps flat areas and hard-edged rectangles as they are, so only such a pixel shows that it
/// ran on an ink.
fn converted_with_specks(depth: u32) -> Session {
    let mut s = converted(depth);
    s.edit("specks", |doc, _| {
        for (ink, value) in [1.0, 0.0, 0.0].into_iter().enumerate() {
            doc.channels[ink].surface.fill_rect(Rect::new(4, 12, 5, 13), &[value]);
        }
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn facet_and_fragment_right_after_the_conversion_change_every_ink_as_if_each_was_targeted_alone() {
    for depth in [8, 16, 32] {
        for (id, _) in FILTERS {
            let mut alone = converted_with_specks(depth);
            let before = channels(&alone);
            for ink in 0..3 {
                alone.execute("channel.target", json!({"channel": ink})).unwrap();
                alone.execute(id, json!({})).unwrap();
            }
            let mut s = converted_with_specks(depth);
            assert!(s.is_enabled(id), "{depth}-bit {id}: {:?}", s.disabled_reason(id));
            s.execute(id, json!({})).unwrap_or_else(|e| panic!("{depth}-bit {id}: {e}"));
            let after = channels(&s);
            for ink in 0..3 {
                assert_ne!(after[ink], before[ink], "{depth}-bit {id}: ink {ink}");
                assert_eq!(after[ink], channels(&alone)[ink], "{depth}-bit {id}: ink {ink}");
            }
            assert_eq!(after[3], before[3], "{depth}-bit {id}: the alpha channel stays");
            assert!(doc(&s).is_multichannel_inks_only(), "{depth}-bit {id}: the Background row stays empty");
        }
    }
}

#[test]
fn facet_and_fragment_are_one_step_that_one_undo_takes_back_and_every_ink_stays_targeted() {
    for (id, label) in FILTERS {
        let mut s = converted_with_specks(8);
        let (before, count) = (channels(&s), steps_of(&s));
        // `start` is how OK runs it.
        s.start(id, json!({})).unwrap();
        assert_eq!((steps_of(&s), s.active().unwrap().history.undo_label()), (count + 1, Some(label)), "{id}");
        assert!(s.active().unwrap().channel_view.all_inks);
        s.undo();
        assert_eq!((channels(&s), steps_of(&s)), (before, count), "{id}");
        assert!(s.active().unwrap().channel_view.all_inks);
    }
}

/// One channel that is targeted is filtered alone, as before the fix. One that is named used to be
/// refused right after the conversion and now is filtered alone too.
#[test]
fn facet_and_fragment_on_one_targeted_or_named_channel_change_only_that_channel() {
    for (id, _) in FILTERS {
        // Facet leaves the alpha channel's one hard-edged square unchanged, so it can't show which
        // channel ran; Fragment changes the square's edges, so the alpha channel is tested for it.
        let channels_to_test: &[usize] = if id == "filter.pixelate.fragment" { &[0, 1, 3] } else { &[0, 1] };
        for &channel in channels_to_test {
            for named in [false, true] {
                let mut s = converted_with_specks(8);
                let before = channels(&s);
                if named {
                    s.execute(id, json!({"target": {"channel": channel}})).unwrap();
                } else {
                    s.execute("channel.target", json!({"channel": channel})).unwrap();
                    s.execute(id, json!({})).unwrap();
                }
                let changed: Vec<usize> = channels(&s).iter().zip(&before).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
                assert_eq!(changed, [channel], "{id} channel {channel}, named: {named}");
            }
        }
    }
}
