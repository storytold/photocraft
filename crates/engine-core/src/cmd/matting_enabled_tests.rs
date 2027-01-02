//! Layer › Matting is greyed and refused with a selection, on a hidden layer, with the layer mask targeted and in a
//! 32 bit document (#30537).

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::channel_cmds::ChannelTarget;

const MATTING: [&str; 4] = ["layer.matting.colorDecontaminate", "layer.matting.defringe", "layer.matting.removeBlackMatte", "layer.matting.removeWhiteMatte"];
const MASK_COMMANDS: [&str; 2] = ["layer.layerMask.apply", "layer.layerMask.fromTransparency"];

fn session(depth: u64) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "depth": depth, "background": "transparent"})).unwrap();
    s
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

fn select(s: &mut Session) {
    s.edit("sel", |doc, _| {
        let mut sel = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
        sel.write_region(Rect::new(0, 0, 8, 16), &vec![1.0; 128]);
        doc.selection = Some(sel);
        Ok(())
    })
    .unwrap();
}

fn set_visible(s: &mut Session, visible: bool) {
    s.edit("visibility", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().visible = visible;
        Ok(())
    })
    .unwrap();
}

/// All four entries enabled, or all four greyed and refused without a history state. Color Decontaminate also needs an
/// enabled layer mask (#27198), so on a layer without one it stays greyed either way.
fn assert_matting(s: &mut Session, available: bool, what: &str) {
    let enabled_mask = s.active().and_then(|d| d.doc.layer(d.active_layer?)).and_then(|l| l.mask.as_ref()).is_some_and(|m| m.enabled);
    for id in MATTING {
        let expected = available && (enabled_mask || id != "layer.matting.colorDecontaminate");
        assert_eq!(s.is_enabled(id), expected, "{what}: {id} enabled");
        if !available {
            let before = steps(s);
            let params = if id.ends_with("defringe") { json!({"width": 1}) } else { json!({}) };
            assert!(s.execute(id, params).is_err(), "{what}: {id} refused");
            assert_eq!(steps(s), before, "{what}: {id} adds no history state");
        }
    }
}

#[test]
fn matting_is_available_on_a_visible_pixel_layer_at_8_and_16_bit() {
    for depth in [8, 16] {
        let mut s = session(depth);
        assert_matting(&mut s, true, &format!("{depth} bit"));
    }
}

#[test]
fn matting_is_greyed_and_back_with_a_selection() {
    // With an enabled layer mask too, so that Color Decontaminate's own refusal shows.
    for with_mask in [false, true] {
        let mut s = session(8);
        if with_mask {
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        }
        select(&mut s);
        assert_matting(&mut s, false, &format!("selection (mask: {with_mask})"));
        s.execute("select.deselect", json!({})).unwrap();
        assert_matting(&mut s, true, &format!("after Deselect (mask: {with_mask})"));
    }
}

#[test]
fn matting_is_greyed_and_back_on_a_hidden_layer() {
    for with_mask in [false, true] {
        let mut s = session(8);
        if with_mask {
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        }
        set_visible(&mut s, false);
        assert_matting(&mut s, false, &format!("hidden layer (mask: {with_mask})"));
        set_visible(&mut s, true);
        assert_matting(&mut s, true, &format!("after showing it (mask: {with_mask})"));
    }
}

#[test]
fn matting_is_greyed_with_the_mask_targeted_and_back_with_the_colour_channels() {
    let mut s = session(8);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    assert_matting(&mut s, true, "a mask, colour channels targeted");
    s.active_mut().unwrap().channel_view.target = ChannelTarget::LayerMask;
    assert_matting(&mut s, false, "mask targeted in the Channels panel");
    s.active_mut().unwrap().channel_view.target = ChannelTarget::Composite;
    s.tools.mask_targeted = true;
    assert_matting(&mut s, false, "mask targeted on the layer");
    s.tools.mask_targeted = false;
    assert_matting(&mut s, true, "after targeting the colour channels");
}

/// On a layer with an enabled mask Color Decontaminate is enabled too, so its refusals here come from `can_matte`, not
/// from the missing mask.
#[test]
fn all_four_are_greyed_on_a_masked_layer_with_a_selection_hidden_or_at_32_bit() {
    let mut s = session(8);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    assert_matting(&mut s, true, "a mask, colour channels targeted");
    select(&mut s);
    assert_matting(&mut s, false, "masked layer, selection");
    s.execute("select.deselect", json!({})).unwrap();
    set_visible(&mut s, false);
    assert_matting(&mut s, false, "masked layer, hidden");
    set_visible(&mut s, true);
    assert_matting(&mut s, true, "masked layer, after showing it");

    let mut s = session(32);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    assert_matting(&mut s, false, "masked layer, 32 bit");
}

/// A layer with a mask, which the Channels panel then targets.
fn target_a_mask(s: &mut Session) {
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert_matting(s, false, "mask targeted");
}

#[test]
fn the_mask_target_does_not_follow_to_another_layer() {
    for by_command in [true, false] {
        let mut s = session(8);
        let unmasked = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        target_a_mask(&mut s);
        if by_command {
            s.execute("layer.select", json!({"layer": unmasked.0})).unwrap();
        } else {
            s.select_layer(unmasked).unwrap();
        }
        assert_matting(&mut s, true, &format!("a layer without a mask (by command: {by_command})"));
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        assert_matting(&mut s, true, &format!("its new mask, colour channels targeted (by command: {by_command})"));
        s.execute("channel.target", json!({"channel": "mask"})).unwrap();
        assert_matting(&mut s, false, &format!("that mask targeted (by command: {by_command})"));
    }
}

#[test]
fn the_mask_target_goes_with_a_deleted_or_applied_mask() {
    for id in ["layer.layerMask.delete", "layer.layerMask.apply"] {
        // `start` is the headless automation's entry point, `execute` everyone else's.
        for background in [false, true] {
            let mut s = session(8);
            target_a_mask(&mut s);
            if background {
                s.start(id, json!({})).unwrap();
            } else {
                s.execute(id, json!({})).unwrap();
            }
            assert_matting(&mut s, true, &format!("after {id} (start: {background})"));
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            assert_matting(&mut s, true, &format!("a new mask after {id} (start: {background})"));
        }
    }
}

/// `Session::set_active_layer`, which the desktop uses after placing a file or picking a path's layer, drops the mask
/// target of the layer before as `select_layer` does.
#[test]
fn the_mask_target_does_not_follow_through_set_active_layer() {
    let mut s = session(8);
    let unmasked = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    target_a_mask(&mut s);
    s.set_active_layer(Some(unmasked));
    assert_matting(&mut s, true, "a layer without a mask");
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    assert_matting(&mut s, true, "its new mask, colour channels targeted");
}

/// A background job that replaces the masked layer by one without a mask (Merge Down) leaves no mask target behind.
#[test]
fn the_mask_target_goes_with_a_layer_a_background_job_replaces() {
    let mut s = session(8);
    s.execute("layer.new.layer", json!({})).unwrap();
    target_a_mask(&mut s);
    if let crate::jobs::Started::Job(job) = s.start("layer.mergeDown", json!({})).unwrap() {
        s.wait_job(job).unwrap();
    }
    assert!(s.active().unwrap().active_layer.and_then(|id| s.active().unwrap().doc.layer(id)).unwrap().mask.is_none());
    assert_matting(&mut s, true, "the merged layer, without a mask");
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    assert_matting(&mut s, true, "its new mask, colour channels targeted");
}

/// Targeting a mask again through the tools' own setter makes a left-over mask target count again.
#[test]
fn targeting_the_mask_through_the_tools_again_counts() {
    let mut s = session(8);
    let unmasked = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    target_a_mask(&mut s);
    s.select_layer(unmasked).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    assert_matting(&mut s, true, "a left-over mask target");
    s.tools.target_mask(false);
    s.tools.target_mask(true);
    assert_matting(&mut s, false, "the mask targeted again");
}

#[test]
fn a_tool_flag_left_on_a_layer_without_a_mask_is_ignored() {
    let mut s = session(8);
    s.tools.mask_targeted = true;
    assert_matting(&mut s, true, "no mask to target");
}

#[test]
fn matting_is_greyed_at_32_bit() {
    for with_mask in [false, true] {
        let mut s = session(32);
        if with_mask {
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        }
        assert_matting(&mut s, false, &format!("32 bit (mask: {with_mask})"));
    }
}

#[test]
fn the_layer_mask_commands_keep_their_state() {
    let mut s = session(8);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let states = |s: &Session| MASK_COMMANDS.map(|id| s.is_enabled(id));
    let plain = states(&s);
    select(&mut s);
    assert_eq!(states(&s), plain, "selection");
    s.execute("select.deselect", json!({})).unwrap();
    set_visible(&mut s, false);
    assert_eq!(states(&s), plain, "hidden layer");
    set_visible(&mut s, true);
    s.active_mut().unwrap().channel_view.target = ChannelTarget::LayerMask;
    assert_eq!(states(&s), plain, "mask targeted");
}
