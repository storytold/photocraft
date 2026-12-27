//! Adaptive Wide Angle (#27516) and Lens Correction (#30703) warp the whole pixel layer.
//! RAW Develop and a smart object's filter still take the selection.

use photocraft_doc::LayerContent;
use photocraft_raster::{Surface, from_rgba};
use serde_json::{Value, json};

use super::{RAW, WIDE};
use crate::Session;

const W: i32 = 120;
const H: i32 = 80;

/// A document whose active layer (its Background, or a pixel layer above it) shows a coloured grid.
fn session(on_background: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H})).unwrap();
    if !on_background {
        s.execute("layer.new.layer", json!({})).unwrap();
    }
    s.edit("grid", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        for y in 0..H {
            for x in 0..W {
                let v = if x % 12 < 2 || y % 12 < 2 { 0.9 } else { 0.35 };
                surf.write_pixel(x, y, &from_rgba(&fmt, [v, v * 0.9, v * 0.7, 1.0]));
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The left half of the canvas, with `feather` pixels of soft edge.
fn select_left_half(s: &mut Session, feather: u32) {
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": W / 2, "height": H, "feather": feather})).unwrap();
}

fn wide(s: &mut Session) {
    s.execute(WIDE, json!({"model": "perspective", "scale": 60})).unwrap();
}

fn pixels(s: &Session) -> Surface {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone()
}

fn selection(s: &Session) -> Option<Surface> {
    s.active().unwrap().doc.selection.clone()
}

/// The pixels of the active layer that differ from `before`, on the left and on the right of the canvas' middle.
fn changed(s: &Session, before: &Surface) -> (usize, usize) {
    let now = pixels(s);
    let count = |xs: std::ops::Range<i32>| xs.flat_map(|x| (0..H).map(move |y| (x, y))).filter(|&(x, y)| now.rgba(x, y) != before.rgba(x, y)).count();
    (count(0..W / 2), count(W / 2..W))
}

#[test]
fn a_selection_does_not_change_the_result_on_a_pixel_layer() {
    check_whole_layer(wide);
}

pub(super) fn check_whole_layer(apply: impl Fn(&mut Session)) {
    let mut whole = session(false);
    let unfiltered = pixels(&whole);
    apply(&mut whole);
    assert!(pixels(&whole) != unfiltered, "the filter changes the layer");
    for feather in [0, 8] {
        let mut s = session(false);
        let before = pixels(&s);
        select_left_half(&mut s, feather);
        let selected = selection(&s);
        let steps = s.active().unwrap().history.past_len();
        apply(&mut s);
        assert!(pixels(&s) == pixels(&whole), "feather {feather}: the corner outside the selection is {:?}", pixels(&s).rgba(W - 2, 2));
        assert!(selected.is_some() && selection(&s) == selected, "feather {feather}: the selection stays");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "feather {feather}: one undo step");
        s.undo();
        assert!(pixels(&s) == before, "feather {feather}: undo brings the layer back");
    }
}

/// Edit › Fade of a whole-layer step in a blend mode ignores the selection too: the same pixels
/// as without one, flat areas included, and none of the step's own geometry left along a soft edge.
pub(super) fn check_fade_whole_layer(apply: impl Fn(&mut Session)) {
    let fade = json!({"mode": "multiply", "opacity": 100});
    let mut whole = session(false);
    apply(&mut whole);
    let unfaded = pixels(&whole);
    whole.execute("edit.fade", fade.clone()).unwrap();
    assert!(pixels(&whole) != unfaded, "the Fade changes the whole-layer result");
    for feather in [0, 8] {
        let mut s = session(false);
        select_left_half(&mut s, feather);
        apply(&mut s);
        s.execute("edit.fade", fade.clone()).unwrap();
        assert!(pixels(&s) == pixels(&whole), "feather {feather}: Fade gives the same pixels as without a selection");
    }
}

#[test]
fn fade_in_a_blend_mode_after_the_wide_angle_filter_ignores_the_selection_too() {
    check_fade_whole_layer(wide);
}

/// Edit › Fade after a filter on a named layer, with another one active, fades the named layer as
/// if it were active, and leaves the active one as it was.
pub(super) fn check_fade_named_layer(command: &str, params: Value) {
    let fade = json!({"mode": "multiply", "opacity": 100});
    let mut whole = session(false);
    whole.execute(command, params.clone()).unwrap();
    whole.execute("edit.fade", fade.clone()).unwrap();

    let mut s = session(false);
    let named = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.duplicate", json!({})).unwrap();
    let other = pixels(&s);
    select_left_half(&mut s, 0);
    let mut params = params;
    params["layer"] = json!(named.0);
    s.execute(command, params).unwrap();
    s.execute("edit.fade", fade).unwrap();
    assert!(pixels(&s) == other, "{command}: the active layer is left alone");
    let faded = s.active().unwrap().doc.layer(named).unwrap().surface().unwrap();
    assert!(*faded == pixels(&whole), "{command}: the named layer is faded");
}

#[test]
fn fade_after_the_wide_angle_filter_on_a_named_layer_fades_that_layer() {
    check_fade_named_layer(WIDE, json!({"model": "perspective", "scale": 60}));
}

/// A job that started with a set of colour channels targeted keeps the selection's weight for Fade, though the Channels
/// view shows the composite again when it commits: Fade gives what it gives after the same step run without a job. With
/// `elsewhere`, the same command also runs on another document while the job runs.
pub(super) fn check_fade_of_a_job_follows_the_channels_it_started_with(command: &str, params: Value, elsewhere: bool) {
    let fade = json!({"mode": "multiply", "opacity": 100});
    let run = |as_job: bool| {
        let mut s = session(false);
        select_left_half(&mut s, 0);
        s.execute("channel.target", json!({"colors": [0, 2]})).unwrap();
        if as_job {
            let crate::jobs::Started::Job(id) = s.start(command, params.clone()).unwrap() else { panic!("{command}: expected a background job") };
            // The Channels panel changes its view directly: that is no command a running job refuses.
            s.active_mut().unwrap().channel_view.target = crate::channel_cmds::ChannelTarget::Composite;
            if elsewhere {
                s.execute("file.new", json!({"width": W, "height": H})).unwrap();
                s.execute(command, params.clone()).unwrap();
                assert!(s.set_active(0), "{command}: back to the job's document");
            }
            let t = std::time::Instant::now();
            while !s.poll_jobs().iter().any(|e| e.id == id) {
                assert!(t.elapsed() < std::time::Duration::from_secs(60), "{command}: the job did not finish");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert!(s.is_enabled("edit.fade"), "{command}: Fade is offered after the job");
        } else {
            s.execute(command, params.clone()).unwrap();
        }
        s.execute("edit.fade", fade.clone()).unwrap();
        pixels(&s)
    };
    assert!(run(true) == run(false), "{command}: the job's Fade weighs by the selection, as the step did");
}

/// A layer above the document's Background, both showing the grid, and the id of each.
fn two_gridded_layers() -> (Session, photocraft_doc::LayerId, photocraft_doc::LayerId) {
    let mut s = session(true);
    let background = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let above = s.active().unwrap().active_layer.unwrap();
    s.edit("grid", |doc, _| {
        let grid = doc.layer(background).unwrap().surface().unwrap().clone();
        *doc.layer_mut(above).unwrap().surface_mut().unwrap() = grid;
        Ok(())
    })
    .unwrap();
    (s, background, above)
}

/// One history step (a shared `coalesce` key) that edits another layer, then the Background through
/// `selector` (`{"background": true}` or its stack index), which no longer finds it once it became
/// "Layer 0": Fade still follows the Background's pixels.
pub(super) fn check_fade_background_in_a_shared_step(command: &str, params: Value, selector: Value) {
    let (mut s, background, above) = two_gridded_layers();
    let mut first = params.clone();
    first["layer"] = json!(above.0);
    first["coalesce"] = json!("step");
    s.execute(command, first).unwrap();
    let mut second = params;
    second["layer"] = selector;
    second["coalesce"] = json!("step");
    s.execute(command, second).unwrap();
    let st = s.active().unwrap();
    assert!(st.doc.layer(background).is_some_and(|l| l.name == "Layer 0"), "{command}: the Background became a layer");
    let faded_above = st.doc.layer(above).unwrap().surface().unwrap().clone();
    let unfaded = st.doc.layer(background).unwrap().surface().unwrap().clone();
    assert!(s.is_enabled("edit.fade"), "{command}: Fade is still offered");
    s.execute("edit.fade", json!({"mode": "multiply", "opacity": 100})).unwrap();
    let st = s.active().unwrap();
    assert!(*st.doc.layer(background).unwrap().surface().unwrap() != unfaded, "{command}: the former Background is faded");
    assert!(*st.doc.layer(above).unwrap().surface().unwrap() == faded_above, "{command}: the other layer is left alone");
}

#[test]
fn fade_after_a_shared_step_that_floated_the_background_fades_it() {
    for selector in [json!({"background": true}), json!({"index": 0}), json!("Background")] {
        check_fade_background_in_a_shared_step(WIDE, json!({"model": "perspective", "scale": 60}), selector);
    }
}

/// A smart object named after another layer's edit in the same step takes a smart filter, which
/// Fade refuses, whatever else the step changed.
pub(super) fn check_fade_smart_object_in_a_shared_step(command: &str, params: Value) {
    let (mut s, background, above) = two_gridded_layers();
    let smart = s.execute("layer.smartObjects.convertToSmartObject", json!({"layer": background.0})).unwrap()["layer"].as_u64().unwrap();
    let mut first = params.clone();
    first["layer"] = json!(above.0);
    first["coalesce"] = json!("step");
    s.execute(command, first).unwrap();
    let mut second = params;
    second["layer"] = json!(smart);
    second["coalesce"] = json!("step");
    s.execute(command, second).unwrap();
    assert!(!s.is_enabled("edit.fade"), "{command}: Fade is refused after a smart filter");
}

#[test]
fn fade_of_a_wide_angle_job_follows_the_channels_it_started_with() {
    for elsewhere in [false, true] {
        check_fade_of_a_job_follows_the_channels_it_started_with(WIDE, json!({"model": "perspective", "scale": 60}), elsewhere);
    }
}

#[test]
fn fade_is_refused_after_a_shared_step_that_ended_in_a_smart_filter() {
    check_fade_smart_object_in_a_shared_step(WIDE, json!({"model": "perspective", "scale": 60}));
}

#[test]
fn a_selected_background_still_becomes_layer_0_and_is_warped_whole() {
    let mut s = session(true);
    select_left_half(&mut s, 0);
    wide(&mut s);
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(layer.name, "Layer 0");
    let alpha = |x: i32| layer.surface().unwrap().rgba(x, 2)[3];
    assert_eq!((alpha(2), alpha(W - 3)), (0.0, 0.0), "both corners are exposed");
}

#[test]
fn a_set_of_colour_channels_leaves_the_other_channels_alone() {
    // With a selection it was not measured, so there the selection still limits the change.
    for select in [false, true] {
        let mut s = session(false);
        let before = pixels(&s);
        if select {
            select_left_half(&mut s, 0);
        }
        s.execute("channel.target", json!({"colors": [0, 2]})).unwrap();
        wide(&mut s);
        let now = pixels(&s);
        for (x, y) in (0..W).flat_map(|x| (0..H).map(move |y| (x, y))) {
            let ([_, g0, _, a0], [_, g1, _, a1]) = (before.rgba(x, y), now.rgba(x, y));
            assert_eq!((g1, a1), (g0, a0), "selected: {select}, ({x},{y})");
        }
        let (left, right) = changed(&s, &before);
        assert!(left > 0, "selected: {select}");
        assert_eq!(right > 0, !select, "selected: {select}: {right} pixels changed on the right");
    }
}

#[test]
fn a_smart_object_still_hands_the_selection_to_the_smart_filter() {
    let mut s = session(false);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let before = pixels(&s);
    select_left_half(&mut s, 0);
    wide(&mut s);
    let st = s.active().unwrap();
    let LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    let mask = &smart.filter_mask.as_ref().expect("the selection becomes the filter mask").surface;
    assert_eq!((mask.sample_channel(10, 40, 0), mask.sample_channel(W - 10, 40, 0)), (1.0, 0.0));
    let (left, right) = changed(&s, &before);
    assert!(left > 0 && right == 0, "{left} changed on the left, {right} on the right");
}

#[test]
fn the_raw_develop_filter_stays_inside_the_selection() {
    let mut s = session(false);
    let before = pixels(&s);
    select_left_half(&mut s, 0);
    s.execute(RAW, json!({"exposure": -1.0})).unwrap();
    let (left, right) = changed(&s, &before);
    assert!(left > 0 && right == 0, "{left} changed on the left, {right} on the right");
}
