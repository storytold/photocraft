//! The canvas Brush refusal follows the targeted alpha channel's eye.

use photocraft_engine::channel_cmds::ChannelTarget;
use serde_json::json;

use super::Tool;
use super::brush_refusal_alert_tests::{alerts, app, refused, steps, stroke};

#[test]
fn brush_press_on_a_hidden_alpha_alerts_without_painting_or_adding_history() {
    let mut app = app(Tool::Brush);
    app.run("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    app.run("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    app.run("channel.setVisible", json!({"channel": "Alpha 1", "visible": false})).unwrap();
    app.run("channel.setVisible", json!({"channel": "composite", "visible": true})).unwrap();
    app.sync_views();

    let st = app.session.active().unwrap();
    assert_eq!(st.channel_view.target, ChannelTarget::Alpha(0));
    assert!(!st.channel_view.alpha_shown(0));
    assert_eq!(st.channel_view.visible_colors(3), 3);
    let before = st.doc.channels[0].surface.read_region(st.doc.bounds());

    refused(&mut app, "Could not use the brush tool because the target channel is hidden.");
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.channels[0].surface.read_region(doc.bounds()), before, "the hidden channel stays unchanged");

    app.run("channel.setVisible", json!({"channel": "Alpha 1", "visible": true})).unwrap();
    app.sync_views();
    let history = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty());
    let st = app.session.active().unwrap();
    assert_eq!(st.channel_view.target, ChannelTarget::Alpha(0));
    assert_eq!(steps(&app), history + 1, "the visible target gets one Brush History step");
    assert_ne!(st.doc.channels[0].surface.read_region(st.doc.bounds()), before, "the visible channel is painted");
}

/// #28468: on a hidden spot channel the Brush, the Eraser and Fill alert; the Pencil, which was not measured, paints.
#[test]
fn a_hidden_spot_channel_alerts_for_the_brush_eraser_and_fill_only() {
    let mut app = app(Tool::Brush);
    app.run("channel.new", json!({"name": "Ink", "fill": "white"})).unwrap();
    app.run("channel.options", json!({"channel": "Ink", "indicates": "spot"})).unwrap();
    app.run("channel.target", json!({"channel": "Ink"})).unwrap();
    app.run("channel.setVisible", json!({"channel": "Ink", "visible": false})).unwrap();
    app.sync_views();

    refused(&mut app, "Could not use the brush tool because the target channel is hidden.");
    app.ui.tool = Tool::Eraser;
    refused(&mut app, "Could not use the eraser because the target channel is hidden.");

    let ctx = app.ctx().clone();
    let history = steps(&app);
    crate::shortcut_dispatch::dispatch(&mut app, &ctx, "edit.fillForeground");
    assert_eq!(alerts(&app), ["Could not fill because the target channel is hidden."]);
    assert_eq!(steps(&app), history);
    let id = app.framework.dialogs.open_dialogs().first().map(|d| d.id).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();

    app.ui.tool = Tool::Pencil;
    stroke(&mut app);
    assert!(alerts(&app).is_empty());
    assert_eq!(steps(&app), history + 1);
}
