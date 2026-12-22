//! A new tool starts with Build-up off even when its tip comes from an airbrush (#25422).

use super::*;
use serde_json::{Value, json};

fn pick(app: &mut PhotocraftApp, tool: Tool) -> Value {
    crate::tool_memory::select(app, tool);
    sync_tool_brush(app);
    app.run("brush.get", json!({})).unwrap()
}

#[test]
fn build_up_starts_off_then_follows_each_tools_own_setting() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    pick(&mut app, Tool::Brush);
    app.run("tools.setBrush", json!({"brush": {"buildUp": true, "size": 42, "opacity": 0.65}})).unwrap();
    let brush = app.run("brush.get", json!({})).unwrap();
    assert_eq!(brush["buildUp"], true);

    let mixer = pick(&mut app, Tool::MixerBrush);
    assert_eq!(mixer["buildUp"], false, "the Mixer Brush starts with Build-up off");
    assert_eq!(mixer["size"], brush["size"]);
    assert_eq!(mixer["opacity"], brush["opacity"]);
    assert_eq!(pick(&mut app, Tool::Brush)["buildUp"], true);
    assert_eq!(pick(&mut app, Tool::PatternStamp)["buildUp"], false, "the Pattern Stamp starts independently too");

    pick(&mut app, Tool::MixerBrush);
    app.run("tools.setBrush", json!({"brush": {"buildUp": true}})).unwrap();
    assert_eq!(pick(&mut app, Tool::PatternStamp)["buildUp"], false);
    assert_eq!(pick(&mut app, Tool::MixerBrush)["buildUp"], true, "a later pick restores the edited Mixer Brush");
}
