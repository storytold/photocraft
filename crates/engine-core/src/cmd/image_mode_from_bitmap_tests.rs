//! Image > Mode in a Bitmap document: only Grayscale is enabled; RGB, CMYK, Lab and the depth entries are greyed (#30415).

use super::*;

fn bitmap() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "grayscale", "depth": 8, "background": "white"})).unwrap();
    s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Bitmap);
    s
}

const GREYED: [&str; 6] = ["image.mode.rgb", "image.mode.cmyk", "image.mode.lab", "image.mode.bits8", "image.mode.bits16", "image.mode.bits32"];

#[test]
fn bitmap_greys_everything_but_grayscale() {
    let s = bitmap();
    assert!(s.is_enabled("image.mode.grayscale"));
    for id in GREYED {
        assert!(!s.is_enabled(id), "{id} should be greyed");
    }
}

#[test]
fn a_greyed_entry_changes_nothing_and_adds_no_history_state() {
    for id in GREYED {
        let mut s = bitmap();
        let past = s.active().unwrap().history.past_len();
        let e = s.execute(id, json!({})).unwrap_err();
        assert!(matches!(e, EngineError::Disabled(..)), "{id}: {e}");
        let st = s.active().unwrap();
        assert_eq!(st.history.past_len(), past, "{id}: no history state");
        assert_eq!(st.doc.mode, ColorMode::Bitmap, "{id}: mode unchanged");
        assert_eq!(st.doc.depth, SampleType::U8, "{id}: depth unchanged");
    }
}

#[test]
fn grayscale_still_leads_out_of_bitmap_and_back_to_rgb() {
    let mut s = bitmap();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Grayscale);
    assert!(s.is_enabled("image.mode.rgb"));
    s.execute("image.mode.rgb", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Rgb);
}

/// Pins unchanged behaviour: other modes keep these entries enabled.
#[test]
fn rgb_and_gray_documents_keep_their_mode_entries() {
    for mode in ["rgb", "grayscale"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": 8, "background": "white"})).unwrap();
        for id in GREYED {
            assert!(s.is_enabled(id), "{mode}: {id}");
        }
    }
}

/// Conditional Mode Change still takes a Bitmap document to RGB, through Grayscale as the menu does.
#[test]
fn conditional_mode_change_takes_bitmap_to_rgb() {
    let mut s = bitmap();
    let r = s.execute("file.automate.conditionalModeChange", json!({"from": "bitmap", "to": "rgb"})).unwrap();
    assert_eq!(r["changed"], json!(true), "{r}");
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Rgb);
}

/// The two steps through Grayscale are one history state: one Undo brings the Bitmap document back.
#[test]
fn conditional_mode_change_from_bitmap_is_one_history_state() {
    let mut s = bitmap();
    let past = s.active().unwrap().history.past_len();
    s.execute("file.automate.conditionalModeChange", json!({"from": "bitmap", "to": "rgb"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), past + 1);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Bitmap);
    assert_eq!(s.active().unwrap().history.past_len(), past);
}

/// The channel views the two steps kept belong to the one state: a later edit that takes the id of a step's state finds no
/// stale view, so Undo of it leaves the channel the user targeted, and Undo of the conversion brings the Bitmap view back.
#[test]
fn a_later_edit_does_not_inherit_the_channel_view_of_a_folded_step() {
    use crate::channel_cmds::ChannelTarget;
    let mut s = bitmap();
    s.execute("file.automate.conditionalModeChange", json!({"from": "bitmap", "to": "rgb"})).unwrap();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Color(0));
    s.execute("image.canvasSize", json!({"width": 12, "height": 12, "anchor": "topLeft"})).unwrap();
    assert_eq!(s.active().unwrap().doc.size, Size { width: 12, height: 12 });
    s.execute("edit.undo", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.size, Size { width: 8, height: 8 });
    assert_eq!(st.channel_view.target, ChannelTarget::Color(0), "Undo of Canvas Size leaves Red targeted");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Bitmap);
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Composite);
}

/// The same after a target that was refused once Grayscale ran: the steps it took back leave no view for a later state.
#[test]
fn a_refused_target_leaves_no_channel_view_for_a_later_edit() {
    use crate::channel_cmds::ChannelTarget;
    let mut s = bitmap();
    s.authorize = Some(|id, _| if id == "image.mode.rgb" { Err(EngineError::Other("refused".into())) } else { Ok(()) });
    assert!(s.execute("file.automate.conditionalModeChange", json!({"from": "bitmap", "to": "rgb"})).is_err());
    s.authorize = None;
    s.execute("image.mode.grayscale", json!({})).unwrap();
    s.execute("image.mode.rgb", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    s.execute("image.canvasSize", json!({"width": 12, "height": 12, "anchor": "topLeft"})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Color(0));
}

/// A target that is refused after Grayscale ran leaves the Bitmap document and its history as they were.
#[test]
fn conditional_mode_change_refused_after_grayscale_leaves_the_bitmap_document() {
    let mut s = bitmap();
    let past = s.active().unwrap().history.past_len();
    s.authorize = Some(|id, _| if id == "image.mode.rgb" { Err(EngineError::Other("refused".into())) } else { Ok(()) });
    assert!(s.execute("file.automate.conditionalModeChange", json!({"from": "bitmap", "to": "rgb"})).is_err());
    s.authorize = None;
    let st = s.active().unwrap();
    assert_eq!(st.doc.mode, ColorMode::Bitmap);
    assert_eq!(st.history.past_len(), past);
    let r = s.execute("file.automate.conditionalModeChange", json!({"from": "bitmap", "to": "rgb"})).unwrap();
    assert_eq!(r["changed"], json!(true), "a retry still converts: {r}");
}
