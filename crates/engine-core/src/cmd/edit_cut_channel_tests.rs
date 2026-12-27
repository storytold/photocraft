//! #31169: Edit › Cut in Quick Mask, or with an alpha channel targeted, cuts that channel and leaves every layer alone.

use photocraft_doc::Document;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

/// A white Background below a layer with a red square from 4,4 to 12,12, in `mode` and `depth`.
fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "mode": mode, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(4, 4, 12, 12)), "#c81e28");
    s
}

fn select(s: &mut Session, at: i32, size: i32) {
    s.execute("select.rect", json!({"x": at, "y": at, "width": size, "height": size})).unwrap();
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn quick(s: &Session, at: i32) -> f32 {
    doc(s).quick_mask.as_ref().unwrap().surface.sample_channel(at, at, 0)
}

fn clip(s: &Session, at: i32) -> Vec<f32> {
    s.clipboard.as_ref().unwrap().surface.pixel(at, at)
}

#[test]
fn cut_in_quick_mask_cuts_the_mask_and_keeps_the_layers() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("cmyk", 8), ("grayscale", 8)] {
        let mut s = session(mode, depth);
        // The mask is white from 0,0 to 8,8. The cut area overlaps it and lies on the red square.
        select(&mut s, 0, 8);
        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        select(&mut s, 4, 8);
        s.tools.background = [0.0, 0.0, 0.0, 1.0];
        let layers = doc(&s).layers.clone();
        let steps = s.active().unwrap().history.past_len();
        assert_eq!((quick(&s, 5), quick(&s, 10)), (1.0, 0.0), "{mode}/{depth}");
        assert!(s.is_enabled("edit.cut"), "{mode}/{depth}");

        s.execute("edit.cut", json!({})).unwrap();
        assert_eq!(quick(&s, 5), 0.0, "{mode}/{depth}: the selected part takes the background colour");
        assert_eq!(quick(&s, 1), 1.0, "{mode}/{depth}: the rest of the mask stays");
        assert!(doc(&s).layers == layers, "{mode}/{depth}: no layer changes");
        assert_eq!((clip(&s, 5), clip(&s, 10)), (vec![1.0, 1.0], vec![0.0, 1.0]), "{mode}/{depth}: the old grey values");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{mode}/{depth}: one step");

        assert!(s.undo());
        assert_eq!(quick(&s, 5), 1.0, "{mode}/{depth}: one undo restores the mask");
    }
}

#[test]
fn cut_in_quick_mask_without_a_selection_is_greyed_and_changes_nothing() {
    let mut s = session("rgb", 8);
    s.execute("edit.copy", json!({})).unwrap();
    let copied = s.clipboard.as_ref().unwrap().surface.clone();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let before = doc(&s).clone();
    let steps = s.active().unwrap().history.past_len();
    assert!(!s.is_enabled("edit.cut"));
    assert!(s.is_enabled("edit.copy"), "Copy takes the whole mask");
    assert!(s.execute("edit.cut", json!({})).is_err());
    assert!(*doc(&s) == before);
    assert!(s.clipboard.as_ref().unwrap().surface == copied);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

#[test]
fn cut_with_an_alpha_channel_as_the_target_cuts_only_that_channel() {
    // The channel targeted in the Channels panel, then one named in the call.
    for (panel, params) in [(json!({"alpha": 0}), json!({})), (json!("composite"), json!({"target": {"channel": 0}}))] {
        let mut s = session("rgb", 8);
        for _ in 0..2 {
            s.execute("channel.new", json!({"fill": "white"})).unwrap();
        }
        s.execute("channel.target", json!({"channel": panel})).unwrap();
        select(&mut s, 4, 8);
        s.tools.background = [0.0, 0.0, 0.0, 1.0];
        let layers = doc(&s).layers.clone();
        s.execute("edit.cut", params.clone()).unwrap();
        let channel = |i: usize, at: i32| doc(&s).channels[i].surface.sample_channel(at, at, 0);
        assert_eq!((channel(0, 5), channel(0, 20), channel(1, 5)), (0.0, 1.0, 1.0), "{panel} {params}");
        assert!(doc(&s).layers == layers, "{panel} {params}: no layer changes");
        assert_eq!(clip(&s, 5), vec![1.0, 1.0], "{panel} {params}");
    }
}

#[test]
fn cut_on_a_missing_channel_is_refused() {
    let mut s = session("rgb", 8);
    select(&mut s, 4, 8);
    let before = doc(&s).clone();
    for target in [json!("quickMask"), json!({"channel": 3})] {
        let params = json!({"target": target});
        assert!(!s.is_enabled_with("edit.cut", &params), "{params}");
        assert!(s.execute("edit.cut", params.clone()).is_err(), "{params}");
        assert!(*doc(&s) == before, "{params}");
    }
}

/// Adds a spot channel and converts the 16-bit document to 32 bits if asked: New Spot Channel is not available there
/// (#32128), but the document can hold the channel.
fn spot_channel(s: &mut Session, params: serde_json::Value, depth: u32) {
    s.execute("channel.newSpot", params).unwrap();
    if depth == 32 {
        s.execute("image.mode.bits32", json!({})).unwrap();
    }
    assert_eq!(doc(s).channels[0].surface.format().sample.bits(), depth);
}

#[test]
fn cut_with_a_white_background_leaves_no_ink_in_a_spot_channel() {
    for depth in [8, 16, 32] {
        let mut s = session("rgb", depth.min(16));
        select(&mut s, 0, 16);
        spot_channel(&mut s, json!({}), depth);
        s.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
        select(&mut s, 4, 8);
        s.tools.background = [1.0, 1.0, 1.0, 1.0];
        let ink = |s: &Session, at: i32| doc(s).channels[0].surface.sample_channel(at, at, 0);
        assert_eq!((ink(&s, 5), ink(&s, 14)), (1.0, 1.0), "{depth}");
        s.execute("edit.cut", json!({})).unwrap();
        assert_eq!((ink(&s, 5), ink(&s, 14), ink(&s, 20)), (0.0, 1.0, 0.0), "{depth}: only the cut area loses its ink");
        assert_eq!(clip(&s, 5), vec![0.0, 1.0], "{depth}: the clip holds the ink's tone");
    }
}

#[test]
fn cut_in_a_spot_channel_keeps_the_ink_between_two_selected_areas_exactly() {
    let mut s = session("rgb", 16);
    spot_channel(&mut s, json!({"fromSelection": false}), 32);
    s.edit("Ink", |doc, _| {
        let bounds = doc.bounds();
        doc.channels[0].surface.fill_rect(bounds, &[0.1]);
        Ok(())
    })
    .unwrap();
    s.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    select(&mut s, 2, 4);
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 4, "height": 4, "mode": "add"})).unwrap();
    s.tools.background = [1.0, 1.0, 1.0, 1.0];
    s.execute("edit.cut", json!({})).unwrap();
    let ink = |at: i32| doc(&s).channels[0].surface.sample_channel(at, at, 0);
    assert_eq!((ink(3), ink(21), ink(12)), (0.0, 0.0, 0.1));
}

#[test]
fn cut_and_clear_leave_the_same_level_in_a_multichannel_ink_with_a_coloured_background() {
    let level = |command: &str| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        s.execute("image.mode.multichannel", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": "Cyan"})).unwrap();
        select(&mut s, 4, 8);
        s.tools.background = [200.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0];
        s.execute(command, json!({})).unwrap();
        doc(&s).channels[0].surface.sample_channel(5, 5, 0)
    };
    let (cut, clear) = (level("edit.cut"), level("edit.clear"));
    assert!(cut > 0.0 && cut < 1.0, "a coloured background leaves a middle level: {cut}");
    assert_eq!(cut, clear, "Cut and Clear take the same working grey");
}

#[test]
fn a_cut_that_runs_out_of_memory_keeps_the_clipboard_and_the_mask() {
    let mut s = session("rgb", 8);
    s.execute("edit.copy", json!({})).unwrap();
    let held = s.clipboard.as_ref().unwrap().surface.clone();
    let revision = s.clipboard.revision();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    select(&mut s, 4, 8);
    let before = doc(&s).clone();
    // Fail each allocation of the cut in turn, until none is left to fail.
    let mut failures = 0;
    loop {
        crate::allocation::fail_after_for_test(failures);
        if s.execute("edit.cut", json!({})).is_ok() {
            break;
        }
        assert!(s.clipboard.as_ref().unwrap().surface == held, "allocation {failures}: the clipboard");
        assert!(s.clipboard.revision() == revision, "allocation {failures}: the clipboard is no newer copy");
        assert!(*doc(&s) == before, "allocation {failures}: the document");
        failures += 1;
    }
    assert!(failures > 0);
    assert!(s.clipboard.as_ref().unwrap().surface != held);
}
