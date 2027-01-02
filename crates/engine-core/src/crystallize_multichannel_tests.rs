//! #27722: right after Image > Mode > Multichannel, Crystallize runs on every ink as one step, with the same cells.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use super::box_blur_multichannel_tests::{channels, converted, doc, steps_of};
use crate::Session;

const CRYSTALLIZE: &str = "filter.pixelate.crystallize";

/// A converted document whose three inks hold the same picture.
fn same_inks(depth: u32) -> Session {
    let mut s = converted(depth);
    s.edit("picture", |doc, _| {
        let bounds = doc.bounds();
        for channel in doc.channels.iter_mut().take(3) {
            channel.surface.fill_rect(bounds, &[0.9]);
            channel.surface.fill_rect(Rect::new(6, 5, 20, 16), &[0.2]);
        }
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn every_ink_is_cut_into_the_same_cells_as_one_step() {
    for depth in [8, 16, 32] {
        for params in [json!({"cellSize": 6}), json!({"cellSize": 6, "seed": 0}), json!({"cellSize": 6, "seed": 7})] {
            let case = format!("{depth} bit {params}");
            let mut s = same_inks(depth);
            assert!(s.is_enabled(CRYSTALLIZE), "{case}");
            let (before, steps) = (channels(&s), steps_of(&s));
            s.execute(CRYSTALLIZE, params.clone()).unwrap();
            let after = channels(&s);
            assert_ne!(after[0], before[0], "{case}");
            assert!(after[0] == after[1] && after[1] == after[2], "{case}: the cells are in the same places");
            assert_eq!(after[3], before[3], "{case}: the alpha channel stays");
            assert_eq!(steps_of(&s), steps + 1, "{case}: one step");
            assert!(s.active().unwrap().channel_view.all_inks, "{case}: every ink is still targeted");
            assert!(doc(&s).layers[0].surface().is_none_or(|surface| surface.content_bounds().is_empty()), "{case}: the Background row stays empty");
            assert_eq!(s.journal.last().unwrap(), &(CRYSTALLIZE.to_string(), params), "{case}: the recorded step");
            s.undo();
            assert_eq!(channels(&s), before, "{case}: one undo");
        }
    }
}

#[test]
fn a_seed_repeats_the_cells_and_a_run_without_one_draws_new_ones() {
    let run = |params: Value| {
        let mut s = same_inks(8);
        s.execute(CRYSTALLIZE, params).unwrap();
        channels(&s)
    };
    assert_eq!(run(json!({"cellSize": 6, "seed": 7})), run(json!({"cellSize": 6, "seed": 7})));
    assert_ne!(run(json!({"cellSize": 6})), run(json!({"cellSize": 6})));
}

#[test]
fn one_targeted_channel_changes_alone() {
    let mut s = same_inks(8);
    s.execute("channel.target", json!({"channel": 1})).unwrap();
    let before = channels(&s);
    s.execute(CRYSTALLIZE, json!({"cellSize": 6, "seed": 7})).unwrap();
    let after = channels(&s);
    assert_ne!(after[1], before[1]);
    assert!([0, 2, 3].iter().all(|&i| after[i] == before[i]));
}

/// A run that fails on a later ink leaves no values behind: the next run without a cell size uses the last one that worked.
#[test]
fn a_run_that_fails_on_a_later_ink_keeps_the_remembered_cell_size() {
    let mut s = same_inks(8);
    // The document has no channel 99.
    assert!(s.dispatch_on_each_ink(CRYSTALLIZE, json!({"cellSize": 30}), &[0, 99]).is_err());
    assert_eq!(s.take_filter_run(CRYSTALLIZE), None, "nothing ran yet");
    s.execute(CRYSTALLIZE, json!({"cellSize": 6})).unwrap();
    s.take_filter_run(CRYSTALLIZE);
    assert!(s.dispatch_on_each_ink(CRYSTALLIZE, json!({"cellSize": 30}), &[0, 99]).is_err());
    assert_eq!(s.take_filter_run(CRYSTALLIZE), None, "the dialog is not told of it");
    s.execute(CRYSTALLIZE, json!({"seed": 7})).unwrap();
    assert_eq!(s.journal.last().unwrap().1["cellSize"], 6);
}
