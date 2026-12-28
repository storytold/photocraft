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

/// All four entries enabled, or all four greyed and refused without a history state.
fn assert_matting(s: &mut Session, available: bool, what: &str) {
    for id in MATTING {
        assert_eq!(s.is_enabled(id), available, "{what}: {id} enabled");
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
    let mut s = session(8);
    select(&mut s);
    assert_matting(&mut s, false, "selection");
    s.execute("select.deselect", json!({})).unwrap();
    assert_matting(&mut s, true, "after Deselect");
}

#[test]
fn matting_is_greyed_and_back_on_a_hidden_layer() {
    let mut s = session(8);
    set_visible(&mut s, false);
    assert_matting(&mut s, false, "hidden layer");
    set_visible(&mut s, true);
    assert_matting(&mut s, true, "after showing it");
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

#[test]
fn matting_is_greyed_at_32_bit() {
    let mut s = session(32);
    assert_matting(&mut s, false, "32 bit");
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
