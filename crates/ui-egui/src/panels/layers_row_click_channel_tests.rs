//! #29031: a click on another layer's row makes the composite channel active again, so the next edit reaches the whole
//! layer and not the one colour or alpha channel that was being edited.

use craft::layers::ui::tree::LayerPart;
use egui::Modifiers;
use photocraft_engine::Session;
use photocraft_engine::channel_cmds::ChannelTarget;
use serde_json::json;

use crate::layers_panel_nodes::{H, click, layer_id, name_point, panel_harness, thumb};

/// A Background, "Masked" with a layer mask, "Top" (active) and an alpha channel, with `channel` targeted.
fn targeting(channel: &str) -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 60, "height": 40, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Masked"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.target", json!({"channel": channel})).unwrap();
    panel_harness(s)
}

/// The composite is active and the canvas shows the picture: every colour channel, no alpha.
fn shows_composite(h: &H) -> bool {
    let st = h.state().session.active().unwrap();
    st.channel_view.target == ChannelTarget::Composite && st.channel_view.is_plain(&st.doc)
}

/// Frames after which a click is a new one, not the second half of a double-click (a third of a second).
const PAST_DOUBLE_CLICK: usize = 20;

/// Makes the layer named `name` the only selected one and targets `channel`, as before a click.
fn retarget(h: &mut H, name: &str, channel: &str) {
    let layer = layer_id(h.state(), name);
    h.state_mut().run("layer.select", json!({"layer": layer.0, "mode": "replace"})).unwrap();
    h.state_mut().run("channel.target", json!({"channel": channel})).unwrap();
    h.run_steps(PAST_DOUBLE_CLICK);
    assert!(!shows_composite(h), "{channel} is targeted first");
}

#[test]
fn a_click_on_another_layer_makes_the_composite_active() {
    let mut h = targeting("red");
    for (channel, mods) in [("red", Modifiers::NONE), ("red", Modifiers::SHIFT), ("blue", Modifiers::COMMAND), ("Alpha 1", Modifiers::NONE)] {
        retarget(&mut h, "Top", channel);
        let steps = h.state().session.active().unwrap().history.past_len();
        let at = name_point(&h, "Masked");
        click(&mut h, at, mods);
        assert_eq!(h.state().session.active().unwrap().active_layer, Some(layer_id(h.state(), "Masked")));
        assert!(shows_composite(&h), "{channel}, {mods:?}");
        assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "a view change, no history step");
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
    let mut h = targeting("red");
    let at = thumb(&h, "Masked", LayerPart::LayerMask).center();
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(crate::canvas::paint_target(h.state()), json!("mask"));
}

/// Alt-click on a vector mask thumbnail clicks it plainly (#19600): the same click as without Alt, channel included.
#[test]
fn an_alt_click_on_a_vector_mask_thumbnail_makes_the_composite_active() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 60, "height": 40, "depth": 8})).unwrap();
    let masked = s.execute("layer.new.layer", json!({"name": "Masked"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.vectorMask.revealAll", json!({"layer": masked})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    let mut h = panel_harness(s);
    assert!(!shows_composite(&h), "red is targeted first");
    let at = thumb(&h, "Masked", LayerPart::VectorMask).center();
    click(&mut h, at, Modifiers::ALT);
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(layer_id(h.state(), "Masked")));
    assert!(shows_composite(&h));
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

/// The thumbnail clicks that change the selected layers without a row select: Ctrl on an artboard's tile, Alt on a
/// layer's thumbnail, Ctrl on a frame's content.
#[test]
fn a_thumbnail_click_that_selects_by_itself_makes_the_composite_active() {
    for (name, part, mods) in
        [("Board", LayerPart::Pixels, Modifiers::COMMAND), ("Plain", LayerPart::Pixels, Modifiers::ALT), ("Frame", LayerPart::FrameContent, Modifiers::COMMAND)]
    {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 160, "height": 120, "depth": 8})).unwrap();
        match name {
            "Board" => {
                let board = s.execute("layer.new.artboard", json!({"rect": [0, 0, 80, 80]})).unwrap()["layer"].as_u64().unwrap();
                s.execute("layer.setProps", json!({"layer": board, "name": name})).unwrap();
                // With a mask the artboard's row has a tile.
                s.execute("layer.layerMask.revealAll", json!({"layer": board})).unwrap();
            }
            "Frame" => {
                let content = s.execute("layer.new.layer", json!({"name": "Content"})).unwrap()["layer"].as_u64().unwrap();
                s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
                let frame = s.execute("layer.new.frame", json!({"x": 20, "y": 18, "width": 90, "height": 68})).unwrap()["layer"].as_u64().unwrap();
                s.execute("layer.setProps", json!({"layer": frame, "name": name})).unwrap();
                s.execute("layer.frame.setContent", json!({"layer": frame, "content": content})).unwrap();
            }
            _ => {
                s.execute("layer.new.layer", json!({"name": name})).unwrap();
            }
        }
        s.execute("layer.select", json!({"layer": "Background", "mode": "replace"})).unwrap();
        s.execute("channel.target", json!({"channel": "red"})).unwrap();
        let mut h = panel_harness(s);
        assert!(!shows_composite(&h), "red is targeted first");
        let at = thumb(&h, name, part).center();
        click(&mut h, at, mods);
        let id = layer_id(h.state(), name);
        assert!(h.state().session.active().unwrap().selected_layers().contains(&id), "{name} is selected");
        assert!(shows_composite(&h), "{name}");
    }
}

/// A plain click on a frame's content selects the frame's child: a new selection from the frame, the same one from the
/// child.
#[test]
fn a_click_on_a_frames_content_compares_with_the_child_it_selects() {
    for (from_child, composite) in [(false, true), (true, false)] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 160, "height": 120, "depth": 8})).unwrap();
        let content = s.execute("layer.new.layer", json!({"name": "Content"})).unwrap()["layer"].as_u64().unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        let frame = s.execute("layer.new.frame", json!({"x": 20, "y": 18, "width": 90, "height": 68})).unwrap()["layer"].as_u64().unwrap();
        s.execute("layer.setProps", json!({"layer": frame, "name": "Frame"})).unwrap();
        s.execute("layer.frame.setContent", json!({"layer": frame, "content": content})).unwrap();
        let child = s.active().unwrap().doc.layer(photocraft_doc::LayerId(frame)).unwrap().children().unwrap()[0].id;
        s.execute("layer.select", json!({"layer": if from_child { child.0 } else { frame }, "mode": "replace"})).unwrap();
        s.execute("channel.target", json!({"channel": "red"})).unwrap();
        let mut h = panel_harness(s);
        assert!(!shows_composite(&h), "red is targeted first");
        let at = thumb(&h, "Frame", LayerPart::FrameContent).center();
        click(&mut h, at, Modifiers::NONE);
        assert_eq!(h.state().session.active().unwrap().selected_layers(), &[child]);
        assert_eq!(shows_composite(&h), composite, "from the child: {from_child}");
    }
}
