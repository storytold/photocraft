//! #26608: the Slice tool's pointer is a knife of our own drawing with its hotspot on the blade's tip at the lower
//! left: over the canvas, over a user slice, over an auto slice and over the pasteboard, also with Shift or Alt held.
//! ⌘ (Ctrl off the Mac), Precise Other Cursors, Caps Lock, View › Lock Slices, Lock All on the active layer, a press
//! or drag keep the pointer they had; the Slice Select tool keeps its own (#26587). Driven through real egui input on the real canvas; the assertions read the cursor
//! the window was given.

use craft::behavior::{Cursor, CursorIcon, IconId, PaintedCursor, PointerGlyph};
use craft::ui::primitives::has_icon;
use craft::ui::runtime::windows::WindowHost;
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

/// Inside the user slice the harness below makes, away from the guide at x = 200.
const ON_USER_SLICE: [f32; 2] = [100.0, 100.0];
/// On the canvas outside the user slice: an auto slice.
const ON_AUTO_SLICE: [f32; 2] = [300.0, 250.0];
/// Left of the 400 × 300 document.
const ON_PASTEBOARD: [f32; 2] = [-20.0, 150.0];

/// The Slice tool on the harness's document with one user slice, Caps Lock off.
fn slice_harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(Tool::Slice);
    h.state_mut().run("slice.new", json!({"rect": [20, 20, 160, 120]})).unwrap();
    WindowHost::of(&h.ctx).set_caps_lock(Some(false));
    h.run_steps(2);
    h
}

fn cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, at: [f32; 2], mods: Modifiers) -> Option<Cursor> {
    hover(h, at[0], at[1], mods);
    craft::ui::runtime::cursor::current(&h.ctx)
}

/// Where the knife drawing puts its blade tip: the start of the blade's outline, read from the drawing itself.
fn drawn_tip() -> egui::Vec2 {
    let (_, svg) = crate::icon_data::ICONS.iter().find(|(name, _)| *name == crate::icons::SLICE_KNIFE_CURSOR).expect("the knife is PhotoCraft's own drawing");
    let svg = std::str::from_utf8(svg).expect("an SVG document is text");
    let blade = svg.split_once("d=\"M").expect("the blade is the drawing's first path").1;
    let mut start = blade.split(|c: char| !c.is_ascii_digit() && c != '.').filter(|n| !n.is_empty()).map(|n| n.parse::<f32>().expect("a coordinate"));
    egui::vec2(start.next().expect("the tip's x"), start.next().expect("the tip's y"))
}

/// The knife: our own drawing, held by the tip at its lower left.
fn is_knife(cursor: &Option<Cursor>) -> bool {
    let Some(Cursor::Painted(PaintedCursor::Tool { icon, hotspot, badge, .. })) = cursor else { return false };
    // The icon box is 24 units: the tip lies in its lower-left quarter, and the hotspot is on the tip as drawn.
    let tip = drawn_tip();
    *icon == IconId::new(crate::icons::SLICE_KNIFE_CURSOR) && tip.x < 12.0 && tip.y > 12.0 && *hotspot == tip && badge.is_none()
}

fn is_crosshair(cursor: &Option<Cursor>) -> bool {
    matches!(cursor, Some(Cursor::System(CursorIcon::Crosshair) | Cursor::Painted(PaintedCursor::Crosshair)))
}

#[test]
fn the_slice_tool_shows_the_knife_over_the_canvas_slices_and_the_pasteboard() {
    let mut h = slice_harness();
    assert!(has_icon(&IconId::new(crate::icons::SLICE_KNIFE_CURSOR)), "the knife drawing is registered, so it paints");
    for (at, place) in [(ON_USER_SLICE, "a user slice"), (ON_AUTO_SLICE, "an auto slice"), (ON_PASTEBOARD, "the pasteboard")] {
        let got = cursor(&mut h, at, Modifiers::NONE);
        assert!(is_knife(&got), "over {place}: the knife held by its tip, got {got:?}");
    }
}

#[test]
fn shift_and_alt_keep_the_knife() {
    let mut h = slice_harness();
    let plain = cursor(&mut h, ON_AUTO_SLICE, Modifiers::NONE);
    assert!(is_knife(&plain), "got {plain:?}");
    for mods in [Modifiers::SHIFT, Modifiers::ALT] {
        assert_eq!(cursor(&mut h, ON_AUTO_SLICE, mods), plain, "{mods:?} keeps the knife");
    }
}

#[test]
fn the_command_key_keeps_the_pointer_it_had() {
    let mut h = slice_harness();
    // Left to the temporary Slice Select tool (#26603): until then the crosshair it had.
    let got = cursor(&mut h, ON_AUTO_SLICE, Modifiers::COMMAND);
    assert!(is_crosshair(&got), "got {got:?}");
}

#[test]
fn precise_other_cursors_and_caps_lock_keep_the_crosshair() {
    let mut h = slice_harness();
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": "precise"})).unwrap();
    let precise = cursor(&mut h, ON_AUTO_SLICE, Modifiers::NONE);
    assert!(is_crosshair(&precise), "Precise: the crosshair, got {precise:?}");
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": "standard"})).unwrap();
    WindowHost::of(&h.ctx).set_caps_lock(Some(true));
    let caps = cursor(&mut h, ON_AUTO_SLICE, Modifiers::NONE);
    assert!(is_crosshair(&caps), "Caps Lock: the crosshair, got {caps:?}");
}

#[test]
fn locked_slices_a_drag_and_slice_select_keep_their_pointer() {
    let mut h = slice_harness();

    // A new slice being drawn: not measured, so the crosshair it had.
    let from = screen(&h, 220.0, 160.0);
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    let to = screen(&h, 300.0, 240.0);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(2);
    let dragging = craft::ui::runtime::cursor::current(&h.ctx);
    assert!(is_crosshair(&dragging), "during the drag: {dragging:?}");
    h.event(egui::Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let after = cursor(&mut h, ON_AUTO_SLICE, Modifiers::NONE);
    assert!(is_knife(&after), "the knife is back after the drag: {after:?}");

    h.state_mut().ui.tool = Tool::SliceSelect;
    let select = cursor(&mut h, ON_AUTO_SLICE, Modifiers::NONE);
    assert!(
        matches!(&select, Some(Cursor::Painted(PaintedCursor::PointerTool { pointer: PointerGlyph::Arrow, icon, .. })) if *icon == crate::icons::tool_icon(Tool::Slice)),
        "Slice Select keeps its own arrow with the toolbar's knife, not the Slice tool's knife: {select:?}"
    );
    assert!(!is_knife(&select), "{select:?}");

    h.state_mut().ui.tool = Tool::Slice;
    h.state_mut().run("view.lockSlices", json!({"on": true})).unwrap();
    let locked = cursor(&mut h, ON_AUTO_SLICE, Modifiers::NONE);
    assert_eq!(locked, Some(Cursor::System(CursorIcon::Default)), "Lock Slices keeps the arrow");
}

#[test]
fn a_held_click_and_a_fully_locked_layer_keep_the_crosshair() {
    let mut h = slice_harness();

    // A press that does not move: the tool holds its drag from press to release.
    let at = screen(&h, ON_AUTO_SLICE[0], ON_AUTO_SLICE[1]);
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let held = craft::ui::runtime::cursor::current(&h.ctx);
    assert!(is_crosshair(&held), "while the button is held: {held:?}");
    h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);

    // Lock All on the active layer: not measured, so the crosshair it had; the knife is back when it goes off.
    // Set the lock directly: the Lock Layers dialog preserves the Background's locks (#30758).
    h.state_mut().run("layer.setProps", json!({"locks": {"all": true}})).unwrap();
    {
        let st = h.state().session.active().unwrap();
        assert!(st.doc.layer(st.active_layer.unwrap()).unwrap().locks.all, "the active layer is locked");
    }
    for (at, place) in [(ON_USER_SLICE, "a user slice"), (ON_AUTO_SLICE, "an auto slice"), (ON_PASTEBOARD, "the pasteboard")] {
        let got = cursor(&mut h, at, Modifiers::NONE);
        assert!(is_crosshair(&got), "locked layer, over {place}: {got:?}");
    }
    h.state_mut().run("layer.setProps", json!({"locks": {"all": false}})).unwrap();
    let unlocked = cursor(&mut h, ON_AUTO_SLICE, Modifiers::NONE);
    assert!(is_knife(&unlocked), "unlocked again: {unlocked:?}");

    // Lock All on a group around the active layer locks its contents too.
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    let inner = h.state().session.active().and_then(|s| s.active_layer).expect("the new layer is active").0;
    h.state_mut().run("layer.groupLayers", json!({})).unwrap();
    let group = h.state().session.active().and_then(|s| s.active_layer).expect("the new group is active").0;
    assert_ne!(group, inner, "the new group is active");
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": inner})).unwrap();
    for (at, place) in [(ON_USER_SLICE, "a user slice"), (ON_AUTO_SLICE, "an auto slice"), (ON_PASTEBOARD, "the pasteboard")] {
        let got = cursor(&mut h, at, Modifiers::NONE);
        assert!(is_crosshair(&got), "layer in a locked group, over {place}: {got:?}");
    }
    h.state_mut().run("layer.select", json!({"layer": group})).unwrap();
    h.state_mut().run("layer.lockLayers", json!({"all": false})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": inner})).unwrap();
    let unlocked = cursor(&mut h, ON_AUTO_SLICE, Modifiers::NONE);
    assert!(is_knife(&unlocked), "group unlocked again: {unlocked:?}");
}
