//! #28276: with a shape tool, ⌥ (Alt) shows the eyedropper before the press wherever the press would pick a colour,
//! and the tool's own pointer everywhere else.

use craft::behavior::Cursor;
use craft::draw::ui::VectorMode;
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// The pointer over (`x`, 150) of the 400 × 300 white document with `mods` held.
fn pointer(h: &mut Harness<'static, Box<PhotocraftApp>>, x: f32, mods: Modifiers) -> Option<Cursor> {
    hover(h, x, 150.0, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

#[test]
fn alt_shows_the_eyedropper_before_the_press() {
    let mut h = harness(Tool::Brush);
    let eyedropper = pointer(&mut h, 100.0, Modifiers::ALT);
    assert!(eyedropper.is_some(), "the Brush's Alt stand-in names its pointer");
    let foreground = h.state().session.tools.foreground;
    for tool in [Tool::Rectangle, Tool::EllipseShape, Tool::Triangle, Tool::Polygon, Tool::Star, Tool::Line, Tool::CustomShape] {
        h.state_mut().ui.tool = tool;
        let plain = pointer(&mut h, 100.0, Modifiers::NONE);
        assert_ne!(plain, eyedropper, "{tool:?}: its own pointer without Alt");
        assert_eq!(pointer(&mut h, 100.0, Modifiers::ALT), eyedropper, "{tool:?}: Alt");
        assert_eq!(pointer(&mut h, 100.0, Modifiers::NONE), plain, "{tool:?}: Alt released");
    }
    assert_eq!(h.state().session.tools.foreground, foreground, "hovering samples nothing");
}

#[test]
fn alt_keeps_the_shape_tools_pointer_where_the_press_does_not_sample() {
    let mut h = harness(Tool::Rectangle);
    let own = pointer(&mut h, 100.0, Modifiers::NONE);
    assert_eq!(pointer(&mut h, -20.0, Modifiers::ALT), pointer(&mut h, -20.0, Modifiers::NONE), "off the image");
    h.state_mut().ui.tool_options.shape_mode = VectorMode::Pixels;
    assert_eq!(pointer(&mut h, 100.0, Modifiers::ALT), own, "Pixels mode draws");
    h.state_mut().ui.tool_options.shape_mode = VectorMode::Shape;
    h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [50, 50, 100, 80], "fill": "#ff0000"})).unwrap();
    assert!(crate::vector_ui::active_shape_path(h.state()).is_some(), "a shape layer is active");
    let own = pointer(&mut h, 350.0, Modifiers::NONE);
    assert_eq!(pointer(&mut h, 350.0, Modifiers::ALT), own, "a shape layer active: Alt subtracts");
}
