//! The Brush press guard follows the selected alpha channel's own eye.

use serde_json::json;

use super::hidden_channel_target;
use crate::channel_cmds::ChannelTarget;
use crate::{EngineError, Result, Session};

fn scene() -> Result<Session> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32}))?;
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "black"}))?;
    s.execute("channel.target", json!({"channel": "Alpha 1"}))?;
    Ok(s)
}

#[test]
fn hiding_the_targeted_alpha_refuses_the_brush_even_while_composite_is_visible() -> Result<()> {
    let mut s = scene()?;
    s.execute("channel.setVisible", json!({"channel": "Alpha 1", "visible": false}))?;
    s.execute("channel.setVisible", json!({"channel": "composite", "visible": true}))?;

    let state = s.active().ok_or(EngineError::NoDocument)?;
    assert_eq!(state.channel_view.target, ChannelTarget::Alpha(0));
    assert_eq!(state.channel_view.visible_colors(3), 3);
    assert!(hidden_channel_target(&s), "the alpha channel's eye controls the refusal while the composite is visible");

    s.execute("channel.setVisible", json!({"channel": "Alpha 1", "visible": true}))?;
    assert!(!hidden_channel_target(&s), "a visible alpha channel remains paintable");
    Ok(())
}

#[test]
fn a_hidden_spot_channel_refuses_only_while_it_is_the_target() -> Result<()> {
    let mut s = scene()?;
    s.execute("channel.setVisible", json!({"channel": "Alpha 1", "visible": false}))?;
    s.execute("channel.target", json!({"channel": "composite"}))?;
    assert!(!hidden_channel_target(&s));

    s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": "spot"}))?;
    s.execute("channel.target", json!({"channel": "Alpha 1"}))?;
    s.execute("channel.setVisible", json!({"channel": "Alpha 1", "visible": false}))?;
    let state = s.active().ok_or(EngineError::NoDocument)?;
    assert_eq!(state.channel_view.target, ChannelTarget::Alpha(0));
    assert!(!state.channel_view.alpha_shown(0));
    assert!(hidden_channel_target(&s), "#28468");
    Ok(())
}
