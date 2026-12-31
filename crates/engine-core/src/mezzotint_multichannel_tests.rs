//! #30882: right after Image > Mode > Multichannel every ink is the target, and Mezzotint runs on every ink as one step.
//! The inks share the pattern of the run, also when it draws a new one (#30872).

use serde_json::{Value, json};

use super::box_blur_multichannel_tests::{channels, converted, doc, steps_of};

const ID: &str = "filter.pixelate.mezzotint";

#[test]
fn right_after_the_conversion_every_ink_changes_as_if_it_was_targeted_alone() {
    let params = json!({"type": "mediumDots", "seed": 7});
    for depth in [8, 16, 32] {
        let mut alone = converted(depth);
        let before = channels(&alone);
        for ink in 0..3 {
            alone.execute("channel.target", json!({"channel": ink})).unwrap();
            alone.execute(ID, params.clone()).unwrap();
        }
        let mut s = converted(depth);
        assert!(s.is_enabled(ID), "{depth}-bit: {:?}", s.disabled_reason(ID));
        s.execute(ID, params.clone()).unwrap_or_else(|e| panic!("{depth}-bit: {e}"));
        let after = channels(&s);
        for ink in 0..3 {
            assert_ne!(after[ink], before[ink], "{depth}-bit: ink {ink}");
            assert_eq!(after[ink], channels(&alone)[ink], "{depth}-bit: ink {ink}");
        }
        assert_eq!(after[3], before[3], "{depth}-bit: the alpha channel stays");
        assert!(doc(&s).is_multichannel_inks_only(), "{depth}-bit: the Background row stays empty");
    }
}

/// Two inks with the same content are still the same afterwards, and the next run draws another pattern. So does one with a
/// drawn seed no dialog sends.
#[test]
fn every_ink_takes_the_pattern_of_the_run() {
    let mut s = converted(8);
    s.edit("grey inks", |doc, _| {
        let canvas = doc.bounds();
        doc.channels[0].surface.fill_rect(canvas, &[0.5]);
        doc.channels[1].surface = doc.channels[0].surface.clone();
        Ok(())
    })
    .unwrap();
    let mut runs: Vec<Vec<f32>> = Vec::new();
    for (id, params) in [(ID, json!({})), (ID, Value::Null), (ID, json!({"seed": 0})), (ID, json!({"_drawnSeed": -1})), ("filter.lastFilter", json!({}))] {
        let count = steps_of(&s);
        s.execute(id, params.clone()).unwrap();
        let inks = channels(&s);
        assert_eq!(inks[0], inks[1], "{id} {params}");
        assert!(!runs.contains(&inks[0]), "{id} {params} draws a new pattern");
        assert_eq!((steps_of(&s), s.active().unwrap().history.undo_label()), (count + 1, Some("Mezzotint")));
        assert!(s.active().unwrap().channel_view.all_inks, "every ink stays targeted");
        let (_, kept) = s.journal.iter().rfind(|(id, _)| id == ID).unwrap();
        assert!(kept.get("_drawnSeed").is_none() && kept["seed"].as_u64().unwrap_or(0) == 0, "a recorded step stays random: {kept}");
        s.undo();
        runs.push(inks[0].clone());
    }
}
