//! #27246: right after Image > Mode > Multichannel every ink is the target, and Box Blur and the
//! other filters measured there run on every ink, as one step.

use photocraft_doc::{Document, Layer};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::ActionsExt;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 32, y1: 24 };
const BOX_BLUR: &str = "filter.blur.boxBlur";

/// The filters measured to run in a Multichannel document. Displace reads the document behind.
fn filters() -> [(&'static str, Value); 8] {
    [
        (BOX_BLUR, json!({"radius": 3})),
        ("filter.blur.gaussianBlur", json!({"radius": 2})),
        ("filter.blur.motionBlur", json!({"angle": 30, "distance": 8})),
        ("filter.blur.radialBlur", json!({"amount": 40})),
        ("filter.blur.shapeBlur", json!({"radius": 5, "shape": "ring"})),
        ("filter.blur.surfaceBlur", json!({"radius": 4, "threshold": 200})),
        ("filter.distort.displace", json!({"horizontal": 40, "vertical": 20, "fit": "stretch", "undefinedAreas": "repeat", "mapDocument": 1})),
        ("filter.distort.pinch", json!({"amount": 60})),
    ]
}

/// A picture whose red, green and blue have edges in different places, with an alpha channel,
/// converted to Multichannel: three inks, and the alpha channel behind them.
pub(super) fn converted(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "depth": depth, "background": "white"})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha", "fill": "black"})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 10, 24), &[0.1, 0.9, 0.6, 1.0]);
        surface.fill_rect(Rect::new(10, 0, 32, 9), &[0.8, 0.2, 0.6, 1.0]);
        surface.fill_rect(Rect::new(18, 12, 30, 20), &[0.4, 0.2, 0.1, 1.0]);
        doc.channels[0].surface.fill_rect(Rect::new(4, 4, 20, 20), &[1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.active().unwrap().channel_view.all_inks, "the conversion targets every ink");
    // A ramp for Displace to read.
    s.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    s.edit("ramp", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for x in 0..32 {
            surface.fill_rect(Rect::new(x, 0, x + 1, 24), &[x as f32 / 31.0, 0.2, 0.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    assert!(s.set_active(0));
    s
}

pub(super) fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

/// Every channel's samples: the three inks, then the alpha channel.
pub(super) fn channels(s: &Session) -> Vec<Vec<f32>> {
    doc(s).channels.iter().map(|c| c.surface.read_region(CANVAS)).collect()
}

pub(super) fn steps_of(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn a_filter_right_after_the_conversion_changes_every_ink_as_if_each_was_targeted_alone() {
    for depth in [8, 16, 32] {
        for (id, params) in filters() {
            let mut alone = converted(depth);
            let before = channels(&alone);
            for ink in 0..3 {
                alone.execute("channel.target", json!({"channel": ink})).unwrap();
                alone.execute(id, params.clone()).unwrap();
            }
            let mut s = converted(depth);
            assert!(s.is_enabled(id), "{depth}-bit {id}: {:?}", s.disabled_reason(id));
            s.execute(id, params).unwrap_or_else(|e| panic!("{depth}-bit {id}: {e}"));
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
fn it_is_one_step_that_one_undo_takes_back_and_every_ink_stays_targeted() {
    let mut s = converted(8);
    let (before, count) = (channels(&s), steps_of(&s));
    // `start` is how the dialog's OK runs it.
    s.start(BOX_BLUR, json!({"radius": 3})).unwrap();
    assert_eq!((steps_of(&s), s.active().unwrap().history.undo_label()), (count + 1, Some("Box Blur")));
    assert!(s.active().unwrap().channel_view.all_inks);
    s.undo();
    assert_eq!((channels(&s), steps_of(&s)), (before, count));
    assert!(s.active().unwrap().channel_view.all_inks);
}

#[test]
fn last_filter_repeats_it_on_every_ink_as_a_step_of_its_own() {
    let mut s = converted(8);
    assert!(!s.is_enabled("filter.lastFilter"), "nothing to repeat");
    s.execute(BOX_BLUR, json!({"radius": 3})).unwrap();
    let (once, count) = (channels(&s), steps_of(&s));
    assert!(s.is_enabled("filter.lastFilter"), "{:?}", s.disabled_reason("filter.lastFilter"));
    s.execute("filter.lastFilter", json!({})).unwrap();
    let twice = channels(&s);
    assert!((0..3).all(|ink| twice[ink] != once[ink]), "every ink again");
    assert_eq!(twice[3], once[3]);
    assert_eq!(steps_of(&s), count + 1);
    s.undo();
    assert_eq!(channels(&s), once);
}

/// A document in `mode` with an edge, converted to Multichannel.
fn converted_from(mode: &str, alpha: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "mode": mode, "background": "white"})).unwrap();
    if alpha {
        s.execute("channel.new", json!({"name": "Alpha", "fill": "black"})).unwrap();
    }
    s.edit("edges", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 12, 24), &vec![1.0 / 3.0; surface.channels()]);
        for channel in &mut doc.channels {
            channel.surface.fill_rect(Rect::new(4, 4, 20, 20), &[1.0]);
        }
        Ok(())
    })
    .unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s
}

/// Records Box Blur with `params` on the four inks of a CMYK picture.
fn recorded(params: Value) -> Session {
    let mut s = converted_from("cmyk", false);
    assert_eq!(doc(&s).channels.len(), 4);
    s.execute("actions.record", json!({"name": "Blur"})).unwrap();
    s.execute(BOX_BLUR, params).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    s
}

#[test]
fn a_recorded_filter_is_one_step_that_finds_the_inks_of_the_document_it_is_played_in() {
    let mut recorder = recorded(json!({"radius": 3}));
    let steps = recorder.execute("actions.get", json!({"action": "Blur"})).unwrap()["steps"].clone();
    assert_eq!(steps, json!([[BOX_BLUR, {"radius": 3}]]), "one step, without a channel");

    // Three inks, and an alpha channel where the recording had its fourth ink.
    let mut direct = converted_from("rgb", true);
    let mut played = converted_from("rgb", true);
    assert_eq!(doc(&played).channels.len(), 4);
    let (before, count) = (channels(&played), steps_of(&played));
    direct.execute(BOX_BLUR, json!({"radius": 3})).unwrap();
    played.actions_mut().list.push(recorder.actions().list.actions()[0].clone()).unwrap();
    let reply = played.execute("actions.play", json!({"action": "Blur"})).unwrap();
    assert!(reply.get("failed").is_none(), "{reply}");
    let after = channels(&played);
    assert!((0..3).all(|ink| after[ink] != before[ink]), "every ink");
    assert_eq!(after, channels(&direct), "each once");
    assert_eq!(after[3], before[3], "the alpha channel stays");
    assert_eq!(steps_of(&played), count + 1);
    played.execute("edit.fade", json!({"opacity": 0})).unwrap();
    assert!(channels(&played) == before, "Fade follows the inks in the playback document");
}

#[test]
fn a_recorded_filter_that_names_a_channel_keeps_it() {
    let mut recorder = recorded(json!({"radius": 3, "target": {"channel": 0}}));
    let steps = recorder.execute("actions.get", json!({"action": "Blur"})).unwrap()["steps"].clone();
    assert_eq!(steps, json!([[BOX_BLUR, {"radius": 3, "target": {"channel": 0}}]]));
}

/// A key the caller gives joins its own calls into one step, and stays in the recording.
#[test]
fn a_history_key_of_the_caller_still_joins_two_runs_and_is_kept() {
    let mut s = converted(8);
    let (before, count) = (channels(&s), steps_of(&s));
    for _ in 0..2 {
        s.execute(BOX_BLUR, json!({"radius": 3, "coalesce": "mine"})).unwrap();
    }
    assert_eq!(steps_of(&s), count + 1);
    let run = (BOX_BLUR.to_string(), json!({"radius": 3, "coalesce": "mine"}));
    assert_eq!(s.journal[s.journal.len() - 2..], [run.clone(), run]);
    s.execute("edit.fade", json!({"opacity": 0})).unwrap();
    assert!(channels(&s) == before, "Fade reaches back before both runs");
}

#[test]
fn fade_after_last_filter_uses_the_retained_document_at_one_history_state() {
    let mut s = converted(16);
    s.active_mut().unwrap().history.max_states = 1;
    s.execute(BOX_BLUR, json!({"radius": 3})).unwrap();
    let once = channels(&s);
    s.execute("filter.lastFilter", json!({})).unwrap();
    assert!(channels(&s) != once && steps_of(&s) == 0);
    s.execute("edit.fade", json!({"opacity": 0})).unwrap();
    assert!(channels(&s) == once, "restore every ink to the result of the first blur");
}

/// A zero-opacity Fade restores all filtered inks in a single step (#29252).
#[test]
fn fade_restores_every_ink_and_leaves_the_alpha_and_target_alone() {
    for (id, params) in filters() {
        let mut s = converted(8);
        let before = channels(&s);
        s.execute(id, params).unwrap();
        let (filtered, count) = (channels(&s), steps_of(&s));
        assert!(s.is_enabled("edit.fade"), "{id}: {:?}", s.disabled_reason("edit.fade"));
        s.execute("edit.fade", json!({"opacity": 0})).unwrap();
        assert!(channels(&s) == before, "{id}: all inks restored");
        assert!(s.active().unwrap().channel_view.all_inks, "{id}");
        assert_eq!(steps_of(&s), count + 1, "{id}");
        s.undo();
        assert!(channels(&s) == filtered, "{id}: undo restores the filtered inks");
    }
}

#[test]
fn fade_preview_and_replacement_use_the_same_ink_tones_as_ok() {
    let mut s = converted(8);
    let before = channels(&s);
    s.execute(BOX_BLUR, json!({"radius": 8})).unwrap();
    let (filtered, count) = (channels(&s), steps_of(&s));
    let params = json!({"opacity": 50, "mode": "multiply"});
    let preview = crate::edit_menu_cmds::fade_preview(&s, &params).unwrap().render().unwrap();
    assert!(channels(&s) == filtered && steps_of(&s) == count);
    s.execute("edit.fade", params).unwrap();
    let faded = channels(&s);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Fade Box Blur"));
    for (i, channel) in preview.channels.iter().enumerate() {
        assert!(channel.surface.read_region(CANVAS) == faded[i], "preview channel {i}");
    }
    assert!(faded[3] == before[3], "keep the alpha channel");
    for i in 0..3 {
        for ((&base, &top), &got) in before[i].iter().zip(&filtered[i]).zip(&faded[i]) {
            // The surfaces hold amounts of ink. Multiply acts on the complementary light levels.
            let expected = 1.0 - (1.0 - base) * (1.0 - 0.5 * top);
            assert!((got - expected).abs() <= 1.0 / 255.0, "ink {i}: {got} vs {expected}");
        }
    }
    s.execute("edit.fade", json!({"opacity": 0})).unwrap();
    assert!(channels(&s) == before, "the second Fade replaces the first");
    assert_eq!(steps_of(&s), count + 1);
}

/// An ink blend that moves equal pixels reaches the ones outside the content bounds too.
#[test]
fn fade_difference_blends_unchanged_default_ink_pixels_like_the_rest() {
    let mut s = converted(8);
    let before = channels(&s);
    s.execute(BOX_BLUR, json!({"radius": 3})).unwrap();
    let filtered = channels(&s);
    let params = json!({"opacity": 100, "mode": "difference"});
    let preview = crate::edit_menu_cmds::fade_preview(&s, &params).unwrap().render().unwrap();
    s.execute("edit.fade", params).unwrap();
    let faded = channels(&s);
    for i in 0..3 {
        assert!(preview.channels[i].surface.read_region(CANVAS) == faded[i], "preview ink {i}");
        for ((&base, &top), &got) in before[i].iter().zip(&filtered[i]).zip(&faded[i]) {
            // The difference of the light levels, as amounts of ink.
            let expected = 1.0 - (top - base).abs();
            assert!((got - expected).abs() <= 1.0 / 255.0, "ink {i}: {got} vs {expected}");
        }
    }
}

/// Nothing is left of a run that fails on a later ink: the edit before it can still be faded.
#[test]
fn a_run_that_fails_on_a_later_ink_keeps_the_document_and_the_fade_before_it() {
    let mut s = converted(8);
    s.execute(BOX_BLUR, json!({"radius": 3, "target": {"channel": 1}})).unwrap();
    assert!(s.is_enabled("edit.fade"));
    let before = (channels(&s), steps_of(&s));
    // The document has no channel 99.
    assert!(s.dispatch_on_each_ink(BOX_BLUR, json!({"radius": 3}), &[0, 99]).is_err());
    assert_eq!((channels(&s), steps_of(&s)), before);
    assert!(s.is_enabled("edit.fade"));
}

/// The first ink's step, run by a control client, marks the recording; the failed run takes both back.
#[test]
fn a_run_that_fails_on_a_later_ink_leaves_the_users_recording_unmarked() {
    let mut s = converted(8);
    s.execute("actions.record", json!({"name": "Mine"})).unwrap();
    s.authorize = Some(|_, _| Ok(()));
    assert!(s.dispatch_on_each_ink(BOX_BLUR, json!({"radius": 3}), &[0, 99]).is_err());
    s.authorize = None;
    s.execute("actions.stop", json!({})).unwrap();
    let action = &s.actions().list.actions()[0];
    assert!(action.steps.is_empty() && !action.automation, "{action:?}");
}

#[test]
fn one_channel_that_is_targeted_or_named_is_filtered_alone() {
    let named = |s: &mut Session, ink: usize| s.execute(BOX_BLUR, json!({"radius": 3, "target": {"channel": ink}})).unwrap();
    let targeted = |s: &mut Session, ink: usize| {
        s.execute("channel.target", json!({"channel": ink})).unwrap();
        s.execute(BOX_BLUR, json!({"radius": 3})).unwrap()
    };
    for run in [&named as &dyn Fn(&mut Session, usize) -> Value, &targeted] {
        // The first ink, which stands for all of them in the Channels view; another one; the alpha channel.
        for channel in [0, 1, 3] {
            let mut s = converted(8);
            let before = channels(&s);
            run(&mut s, channel);
            let changed: Vec<usize> = channels(&s).iter().zip(&before).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
            assert_eq!(changed, [channel]);
        }
    }
}

#[test]
fn the_filters_that_were_not_measured_stay_refused_until_a_channel_is_targeted() {
    let mut s = converted(8);
    let before = channels(&s);
    // One that Last Filter could repeat is not a way around it.
    s.execute("filter.noise.addNoise", json!({"target": {"channel": 3}})).unwrap();
    s.undo();
    for id in ["filter.noise.addNoise", "filter.pixelate.crystallize", "filter.blur.average", "filter.lastFilter"] {
        assert!(!s.is_enabled(id), "{id}");
        assert!(s.execute(id, json!({})).unwrap_err().to_string().contains("target a channel"), "{id}");
    }
    assert_eq!(channels(&s), before);
}

/// Each ink would read a map that the inks before it had already changed.
#[test]
fn displace_with_the_document_as_its_own_map_stays_refused() {
    let mut s = converted(8);
    let before = channels(&s);
    let error = s.execute("filter.distort.displace", json!({"mapDocument": 0})).unwrap_err().to_string();
    assert!(error.contains("target a channel"), "{error}");
    assert_eq!(channels(&s), before);
}

/// A layer with pixels of its own is filtered as before; the rule is for the inks-only document
/// that the conversion makes.
#[test]
fn a_pixel_layer_in_a_multichannel_document_is_filtered_itself() {
    let mut s = converted(8);
    s.edit("layer", |doc, active| {
        let mut layer = Layer::raster("Pixels", doc.pixel_format());
        layer.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 16, 16), &[0.9, 0.3, 0.1, 1.0]);
        *active = Some(layer.id);
        doc.layers.push(layer);
        Ok(())
    })
    .unwrap();
    assert!(s.active().unwrap().channel_view.all_inks);
    let pixels = |s: &Session| doc(s).layers.last().unwrap().surface().unwrap().read_region(CANVAS);
    let (inks, layer) = (channels(&s), pixels(&s));
    s.execute(BOX_BLUR, json!({"radius": 3})).unwrap();
    assert_eq!(channels(&s), inks);
    assert_ne!(pixels(&s), layer);
}
