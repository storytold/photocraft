//! #29031: a click on another layer's row makes the composite channel active again, so the next edit reaches the whole
//! layer and not the one colour or alpha channel that was being edited.

use craft::layers::ui::tree::LayerPart;
use egui::Modifiers;
use photocraft_engine::Session;
use photocraft_engine::channel_cmds::ChannelTarget;
use serde_json::json;

use crate::layers_panel_nodes::{H, click, harness, layer_id, name_point, thumb};

/// A Background, "Masked" with a layer mask, "Top" (active) and an alpha channel, with `channel` targeted.
fn targeting(channel: &str) -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 60, "height": 40, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Masked"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.target", json!({"channel": channel})).unwrap();
    harness(s)
}

/// The composite is active and the canvas shows the picture: every colour channel, no alpha.
fn shows_composite(h: &H) -> bool {
    let st = h.state().session.active().unwrap();
    st.channel_view.target == ChannelTarget::Composite && st.channel_view.is_plain(&st.doc)
}

#[test]
fn a_click_on_another_layer_makes_the_composite_active() {
    for channel in ["red", "blue", "Alpha 1"] {
        for mods in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::COMMAND] {
            let mut h = targeting(channel);
            assert!(!shows_composite(&h), "{channel} is targeted first");
            let steps = h.state().session.active().unwrap().history.past_len();
            let at = name_point(&h, "Masked");
            click(&mut h, at, mods);
            assert_eq!(h.state().session.active().unwrap().active_layer, Some(layer_id(h.state(), "Masked")));
            assert!(shows_composite(&h), "{channel}, {mods:?}");
            assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "a view change, no history step");
        }
    }
}

#[test]
fn a_click_on_the_active_layers_thumbnail_leaves_an_alpha_but_keeps_a_colour_channel() {
    for (channel, composite) in [("red", false), ("Alpha 1", true)] {
        let mut h = targeting(channel);
        let at = thumb(&h, "Top", LayerPart::Pixels).center();
        click(&mut h, at, Modifiers::NONE);
        assert_eq!(shows_composite(&h), composite, "{channel}");
    }
}

#[test]
fn a_click_on_a_mask_thumbnail_still_targets_the_mask() {
    for channel in ["red", "Alpha 1"] {
        let mut h = targeting(channel);
        let at = thumb(&h, "Masked", LayerPart::LayerMask).center();
        click(&mut h, at, Modifiers::NONE);
        assert_eq!(crate::canvas::paint_target(h.state()), json!("mask"), "{channel}");
    }
}

/// Alt-click on a vector mask thumbnail clicks it plainly (#19600): the same click as without Alt, channel included.
#[test]
fn an_alt_click_on_a_vector_mask_thumbnail_makes_the_composite_active() {
    for channel in ["red", "Alpha 1"] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 60, "height": 40, "depth": 8})).unwrap();
        let masked = s.execute("layer.new.layer", json!({"name": "Masked"})).unwrap()["layer"].as_u64().unwrap();
        s.execute("layer.vectorMask.revealAll", json!({"layer": masked})).unwrap();
        s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
        s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
        s.execute("channel.target", json!({"channel": channel})).unwrap();
        let mut h = harness(s);
        assert!(!shows_composite(&h), "{channel} is targeted first");
        let at = thumb(&h, "Masked", LayerPart::VectorMask).center();
        click(&mut h, at, Modifiers::ALT);
        assert_eq!(h.state().session.active().unwrap().active_layer, Some(layer_id(h.state(), "Masked")), "{channel}");
        assert!(shows_composite(&h), "{channel}");
    }
}

/// Quick Mask has its own target rules; a layer click there leaves the channel as it is.
#[test]
fn a_click_in_quick_mask_keeps_the_channel() {
    let mut h = targeting("red");
    h.state_mut().run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    h.state_mut().run("channel.target", json!({"channel": "red"})).unwrap();
    h.run_steps(4);
    let at = name_point(&h, "Masked");
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(h.state().session.active().unwrap().channel_view.target, ChannelTarget::Color(0));
}
