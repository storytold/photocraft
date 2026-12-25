//! #32393: View › Zoom In is greyed at the greatest zoom, 12800 %, and nowhere below it.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};
use crate::shortcut_dispatch::{Outcome, take_log, tests::app_harness};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const MAXIMUM: f32 = 128.0;

fn control(h: &mut AppHarness, method: &str, params: Value) -> Result<Value, String> {
    let (request, _) = ControlRequest::new(method, params);
    let ctx = h.ctx.clone();
    match crate::control::handle(h.state_mut(), &ctx, &request) {
        Reply::Done(reply) => Ok(reply),
        _ => Err(format!("{method} should reply immediately")),
    }
}

fn at_zoom(size: u32, zoom: f32) -> Result<AppHarness, String> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": size, "height": size})).map_err(|error| error.to_string())?;
    let mut h = app_harness(PhotocraftApp::new(session, crate::Services::default()));
    set_zoom(&mut h, zoom)?;
    Ok(h)
}

fn set_zoom(h: &mut AppHarness, zoom: f32) -> Result<(), String> {
    assert_eq!(control(h, "ui.set", json!({"zoom": zoom}))?["ok"], true);
    h.run_steps(4);
    assert_eq!(h.state().current_zoom(), zoom);
    Ok(())
}

/// Zoom In as the menu lists it.
fn zoom_in_enabled(h: &mut AppHarness) -> Result<bool, String> {
    let reply = control(h, "ui.menu.list", json!({}))?;
    let items = reply["result"].as_array().ok_or("missing menu rows")?;
    let row = items.iter().find(|item| item["id"] == "view.zoomIn").ok_or("missing View menu Zoom In row")?;
    row["enabled"].as_bool().ok_or_else(|| "missing Zoom In menu availability".to_string())
}

/// Whether the Zoom In shortcut ran its command.
fn shortcut_runs(h: &mut AppHarness) -> bool {
    take_log(&h.ctx);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Equals);
    h.run_steps(4);
    take_log(&h.ctx).iter().any(|(id, outcome)| id == "view.zoomIn" && *outcome == Outcome::Ran)
}

#[test]
fn zoom_in_is_greyed_at_the_maximum_for_small_and_large_documents() -> Result<(), String> {
    for size in [10, 2000] {
        let mut h = at_zoom(size, MAXIMUM)?;
        assert!(!zoom_in_enabled(&mut h)?, "{size} px");
        assert!(!shortcut_runs(&mut h), "{size} px");
        assert_eq!(h.state().current_zoom(), MAXIMUM);
    }
    Ok(())
}

#[test]
fn zoom_in_is_enabled_below_the_maximum_and_the_menu_follows_the_zoom() -> Result<(), String> {
    let mut h = at_zoom(100, 1.0)?;
    assert!(zoom_in_enabled(&mut h)?);
    set_zoom(&mut h, 127.0)?;
    assert!(zoom_in_enabled(&mut h)?);
    assert!(shortcut_runs(&mut h));
    assert_eq!(h.state().current_zoom(), MAXIMUM, "the last step reaches the maximum");
    assert!(!zoom_in_enabled(&mut h)?);
    set_zoom(&mut h, 64.0)?;
    assert!(zoom_in_enabled(&mut h)?, "zoomed out again");
    Ok(())
}

/// Not measured: the right-click menu of the Zoom and Hand tools keeps offering Zoom In.
#[test]
fn the_zoom_tools_context_menu_still_offers_zoom_in_at_the_maximum() -> Result<(), String> {
    let mut h = at_zoom(100, MAXIMUM)?;
    assert_eq!(control(&mut h, "ui.set", json!({"tool": "zoom"}))?["ok"], true);
    let view = crate::canvas::document_display::active_view(h.state()).ok_or("missing canvas view")?;
    let at = view.rect.center();
    assert!(crate::canvas_tool_menu::open_at(h.state_mut(), crate::state::Tool::Zoom, craft::keymap::Mods::default(), at, [5.0, 5.0], None));
    assert_eq!(control(&mut h, "ui.context.choose", json!({"id": "view.zoomIn"}))?["ok"], true);
    h.run_steps(4);
    assert_eq!(h.state().current_zoom(), MAXIMUM);
    Ok(())
}
