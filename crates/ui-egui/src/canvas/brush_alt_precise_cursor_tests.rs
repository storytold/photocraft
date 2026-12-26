//! #28263: with Other Cursors on Precise, a painting tool's Alt eyedropper shows the Eyedropper tool's own target.

use craft::behavior::{Cursor, IconId, PaintedCursor};
use craft::ui::primitives::painted_image;
use craft::ui::runtime::{env::Env, windows::WindowHost};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// The cursor `tool` shows over the canvas with `mods` held.
fn cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, tool: Tool, mods: Modifiers) -> Cursor {
    h.state_mut().ui.tool = tool;
    hover(h, 100.0, 150.0, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()).expect("the tool cursor over the canvas")
}

fn prefs(h: &mut Harness<'static, Box<PhotocraftApp>>, painting: &str, other: &str, caps: bool) {
    h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": painting})).unwrap();
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": other})).unwrap();
    WindowHost::of(&h.ctx).set_caps_lock(Some(caps));
}

fn is_pipette(cursor: &Cursor) -> bool {
    matches!(cursor, Cursor::Painted(PaintedCursor::Tool { icon, .. }) if *icon == IconId::new("eyedropper"))
}

#[test]
fn precise_alt_shows_the_eyedropper_tools_target() {
    let mut h = harness(Tool::Brush);
    prefs(&mut h, "normalTip", "precise", false);
    let eyedropper = cursor(&mut h, Tool::Eyedropper, Modifiers::NONE);
    for tool in [Tool::Brush, Tool::Pencil, Tool::PaintBucket] {
        assert_eq!(cursor(&mut h, tool, Modifiers::ALT), eyedropper, "{tool:?} with Alt");
    }
    let Cursor::Painted(painted) = &eyedropper else { panic!("a painted target, got {eyedropper:?}") };
    let bitmap = painted_image(&Env::of_root(&h.ctx), painted, 2.0).expect("the target has a cursor bitmap");
    assert_eq!(bitmap.hotspot, bitmap.size.map(|side| side / 2), "the hotspot is the target's centre");
}

/// Precise Painting Cursors change the brush tip only, and Caps Lock (not measured) keeps swapping the cursor.
#[test]
fn standard_other_cursors_and_caps_lock_keep_the_alt_cursor() {
    let mut h = harness(Tool::Brush);
    for painting in ["normalTip", "precise"] {
        prefs(&mut h, painting, "standard", false);
        let standard = cursor(&mut h, Tool::Brush, Modifiers::ALT);
        assert!(is_pipette(&standard), "Standard, painting {painting}: got {standard:?}");
    }
    prefs(&mut h, "normalTip", "standard", true);
    assert_eq!(cursor(&mut h, Tool::Brush, Modifiers::ALT), Cursor::Painted(PaintedCursor::Crosshair), "Standard with Caps Lock");
    prefs(&mut h, "normalTip", "precise", true);
    let swapped = cursor(&mut h, Tool::Brush, Modifiers::ALT);
    assert!(is_pipette(&swapped), "Precise with Caps Lock: got {swapped:?}");
}

/// The target must not hide what a Shift+Alt click over a colour sampler does: delete it.
#[test]
fn precise_keeps_the_delete_cursor_over_a_sampler() {
    let mut h = harness(Tool::Brush);
    let shift_alt = Modifiers::SHIFT | Modifiers::ALT;
    h.state_mut().run("view.colorSamplers.add", json!({"x": 100, "y": 150})).unwrap();
    prefs(&mut h, "normalTip", "standard", false);
    let standard = cursor(&mut h, Tool::Brush, shift_alt);
    assert_ne!(standard, cursor(&mut h, Tool::Brush, Modifiers::ALT), "over a sampler Shift+Alt has its own cursor");
    prefs(&mut h, "normalTip", "precise", false);
    assert_eq!(cursor(&mut h, Tool::Brush, shift_alt), standard, "Precise keeps it");
}
