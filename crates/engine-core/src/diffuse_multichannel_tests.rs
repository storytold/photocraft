//! #29491, #29863: right after Image > Mode > Multichannel every ink is the target, and Diffuse and Fibers run on every
//! ink as one step with one pattern, as the filters of #27246 do.

use serde_json::{Value, json};

use super::box_blur_multichannel_tests::{channels, doc, steps_of};
use crate::Session;

const DIFFUSE: &str = "filter.stylize.diffuse";
const FIBERS: &str = "filter.render.fibers";

/// The converted picture of the other filters with a fine texture in part of every ink: its flat areas give Anisotropic
/// nothing to do.
fn converted(depth: u32) -> Session {
    let mut s = super::box_blur_multichannel_tests::converted(depth);
    s.edit("texture", |doc, _| {
        for (ink, channel) in (0..).zip(doc.channels.iter_mut().take(3)) {
            for (x, y) in (0..24).flat_map(|y| (0..12).map(move |x| (x, y))) {
                channel.surface.write_pixel(x, y, &[((x * 7 + y * (3 + ink)) % 23) as f32 / 22.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn cases() -> Vec<(&'static str, Value)> {
    let modes = ["normal", "darkenOnly", "lightenOnly", "anisotropic"];
    let mut cases: Vec<_> = modes.into_iter().map(|mode| (DIFFUSE, json!({"mode": mode, "seed": 7}))).collect();
    // With its colours: targeting one channel changes the tools' own.
    cases.push((FIBERS, json!({"variance": 16, "strength": 4, "seed": 7, "foreground": [0.2, 0.2, 0.2, 1.0], "background": [0.9, 0.9, 0.9, 1.0]})));
    cases
}

#[test]
fn right_after_the_conversion_every_ink_changes_as_if_it_was_targeted_alone() {
    for depth in [8, 16, 32] {
        for (id, params) in cases() {
            let mut alone = converted(depth);
            let before = channels(&alone);
            for ink in 0..3 {
                alone.execute("channel.target", json!({"channel": ink})).unwrap();
                alone.execute(id, params.clone()).unwrap();
            }
            let mut s = converted(depth);
            assert!(s.is_enabled(id), "{depth}-bit {id}: {:?}", s.disabled_reason(id));
            s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{depth}-bit {id}: {e}"));
            let after = channels(&s);
            for ink in 0..3 {
                assert_ne!(after[ink], before[ink], "{depth}-bit {id} {params}: ink {ink}");
                assert_eq!(after[ink], channels(&alone)[ink], "{depth}-bit {id} {params}: ink {ink}");
            }
            assert_eq!(after[3], before[3], "{depth}-bit {id}: the alpha channel stays");
            assert!(doc(&s).is_multichannel_inks_only(), "{depth}-bit {id}: the Background row stays empty");
        }
    }
}

/// Two inks with the same content are still the same afterwards.
#[test]
fn every_ink_takes_the_same_pattern() {
    // Without a seed the inks share the one that is drawn.
    for (id, params) in cases().into_iter().chain([(DIFFUSE, json!({"mode": "normal"}))]) {
        let mut s = converted(8);
        s.edit("the second ink like the first", |doc, _| {
            doc.channels[1].surface = doc.channels[0].surface.clone();
            Ok(())
        })
        .unwrap();
        s.execute(id, params.clone()).unwrap();
        assert_eq!(channels(&s)[0], channels(&s)[1], "{id} {params}");
    }
}

#[test]
fn it_is_one_step_that_one_undo_takes_back_and_every_ink_stays_targeted() {
    for (id, name) in [(DIFFUSE, "Diffuse"), (FIBERS, "Fibers")] {
        let mut s = converted(8);
        let (before, count) = (channels(&s), steps_of(&s));
        // `start` is how the dialog's OK runs it.
        s.start(id, json!({})).unwrap();
        assert_eq!((steps_of(&s), s.active().unwrap().history.undo_label()), (count + 1, Some(name)));
        assert!(s.active().unwrap().channel_view.all_inks, "{name}");
        s.undo();
        assert_eq!((channels(&s), steps_of(&s)), (before, count), "{name}");
        assert!(s.active().unwrap().channel_view.all_inks, "{name}");
    }
}
