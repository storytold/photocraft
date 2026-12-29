//! Slice Select's pointers (#26587): the arrow with the knife over every slice and the pasteboard, a "+" with Alt over
//! the selected slice, the resize arrows exactly where a press grabs a handle of the selected user slice, and the Slice
//! tool's own crosshair left as it is.
//!
//! The document is the harness's 400 x 300 with its guide at x 200, and one user slice at (60, 60)-(160, 140), well
//! away from the guide; the auto slices fill the rest of the document.

use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor, PointerGlyph};
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The user slice's corners, in document pixels.
const SLICE: [f32; 4] = [60.0, 60.0, 160.0, 140.0];

/// The harness with `tool` and the user slice, selected when `select`.
fn with_slice(tool: Tool, select: bool) -> H {
    let mut h = harness(tool);
    let [x0, y0, x1, y1] = SLICE;
    let rect = [x0 as i64, y0 as i64, (x1 - x0) as i64, (y1 - y0) as i64];
    let made = h.state_mut().run("slice.new", json!({ "rect": rect })).unwrap();
    let number = made.get("number").and_then(Value::as_u64).map(|n| n as usize);
    assert!(number.is_some(), "slice.new names the new slice: {made}");
    h.state_mut().ui.slices.selected = if select { number } else { None };
    h.run_steps(3);
    h
}

fn cursor(h: &mut H, point: [f32; 2], mods: Modifiers) -> Option<Cursor> {
    hover(h, point[0], point[1], mods);
    craft::ui::runtime::cursor::current(&h.ctx)
}

/// Whether `cursor` is the arrow with the Slice tool's knife, with the "+" when `plus`.
fn is_knife(cursor: &Option<Cursor>, plus: bool) -> bool {
    let badge = plus.then_some(CursorBadge::Add);
    matches!(
        cursor,
        Some(Cursor::Painted(PaintedCursor::PointerTool { pointer: PointerGlyph::Arrow, icon, badge: shown, .. }))
            if *icon == crate::icons::tool_icon(Tool::Slice) && *shown == badge
    )
}

/// Whether a press at the document point `point` would grab a handle of the slice overlay.
fn grabs_handle(h: &H, point: [f32; 2]) -> bool {
    let at = screen(h, point[0], point[1]);
    craft::ui::runtime::pointer::press_winner_at(&h.ctx, at).and_then(|(_, part)| part).is_some_and(|part| part.key.name() == "handle")
}

#[test]
fn the_arrow_and_knife_shows_over_user_and_auto_slices_and_the_pasteboard() {
    for select in [false, true] {
        let mut h = with_slice(Tool::SliceSelect, select);
        let cases = [("the user slice", [110.0, 100.0]), ("an auto slice", [300.0, 250.0]), ("the pasteboard", [-60.0, 150.0])];
        for (name, point) in cases {
            let shown = cursor(&mut h, point, Modifiers::NONE);
            assert!(is_knife(&shown, false), "{name} (selected: {select}): {shown:?}");
        }
    }
}

#[test]
fn alt_over_the_selected_slice_adds_a_plus_and_releasing_it_takes_the_plus_away() {
    let mut h = with_slice(Tool::SliceSelect, true);
    let inside = [110.0, 100.0];
    let shown = cursor(&mut h, inside, Modifiers::ALT);
    assert!(is_knife(&shown, true), "Alt over the selected slice: {shown:?}");
    let shown = cursor(&mut h, inside, Modifiers::NONE);
    assert!(is_knife(&shown, false), "Alt released: {shown:?}");
    // Alt over a slice that is not selected keeps the plain arrow and knife.
    let shown = cursor(&mut h, [300.0, 250.0], Modifiers::ALT);
    assert!(is_knife(&shown, false), "Alt over an unselected auto slice: {shown:?}");
}

#[test]
fn each_handle_shows_the_double_arrow_of_its_direction() {
    let mut h = with_slice(Tool::SliceSelect, true);
    let [x0, y0, x1, y1] = SLICE;
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let cases = [
        ("top left", [x0, y0], CursorIcon::ResizeNwSe),
        ("top", [mx, y0], CursorIcon::ResizeVertical),
        ("top right", [x1, y0], CursorIcon::ResizeNeSw),
        ("right", [x1, my], CursorIcon::ResizeHorizontal),
        ("bottom right", [x1, y1], CursorIcon::ResizeNwSe),
        ("bottom", [mx, y1], CursorIcon::ResizeVertical),
        ("bottom left", [x0, y1], CursorIcon::ResizeNeSw),
        ("left", [x0, my], CursorIcon::ResizeHorizontal),
    ];
    for (name, point, icon) in cases {
        assert_eq!(cursor(&mut h, point, Modifiers::NONE), Some(Cursor::System(icon)), "the {name} handle");
    }
}

#[test]
fn a_handle_cursor_shows_exactly_where_a_press_grabs_the_handle() {
    let mut h = with_slice(Tool::SliceSelect, true);
    let [x0, y0, ..] = SLICE;
    let (mut on, mut off) = (0, 0);
    // A walk across the top left corner, from well outside the handle to well inside the slice.
    for step in -8..=8 {
        let d = step as f32 * 2.0;
        let point = [x0 + d, y0 + d];
        let shown = cursor(&mut h, point, Modifiers::NONE);
        if grabs_handle(&h, point) {
            on += 1;
            assert_eq!(shown, Some(Cursor::System(CursorIcon::ResizeNwSe)), "a press at {point:?} grabs the handle");
        } else {
            off += 1;
            assert!(is_knife(&shown, false), "a press at {point:?} grabs no handle: {shown:?}");
        }
    }
    assert!(on > 0 && off > 0, "the walk crosses the handle: {on} points on it, {off} off it");
}

#[test]
fn the_slice_tool_keeps_its_own_pointer() {
    let mut h = with_slice(Tool::Slice, true);
    for point in [[110.0, 100.0], [300.0, 250.0], [-60.0, 150.0]] {
        let shown = cursor(&mut h, point, Modifiers::NONE);
        // The Slice tool's own pointer (#26608) is its knife held by the tip, not Slice Select's arrow with a knife.
        assert!(
            matches!(&shown, Some(Cursor::Painted(PaintedCursor::Tool { icon, .. })) if *icon == craft::behavior::IconId::new(crate::icons::SLICE_KNIFE_CURSOR)),
            "the Slice tool at {point:?}: {shown:?}"
        );
        assert!(!is_knife(&shown, false) && !is_knife(&shown, true), "{shown:?}");
    }
}

#[test]
fn a_handle_drag_keeps_the_resize_arrow_when_the_pointer_runs_ahead_of_the_handle() {
    let mut h = with_slice(Tool::SliceSelect, true);
    let [x0, y0, ..] = SLICE;
    let shown = cursor(&mut h, [x0, y0], Modifiers::NONE);
    assert_eq!(shown, Some(Cursor::System(CursorIcon::ResizeNwSe)), "the top left handle before the press");
    let down = screen(&h, x0, y0);
    h.event(egui::Event::PointerButton { pos: down, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    // One fast move well inside the slice: the pass that takes it still has the handle where it was.
    let to = screen(&h, x0 + 20.0, y0 + 20.0);
    h.event(egui::Event::PointerMoved(to));
    for pass in 0..3 {
        h.run_steps(1);
        let shown = craft::ui::runtime::cursor::current(&h.ctx);
        assert_eq!(shown, Some(Cursor::System(CursorIcon::ResizeNwSe)), "pass {pass} of the drag");
    }
    h.event(egui::Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

#[test]
fn precise_other_cursors_and_caps_lock_keep_todays_pointers_in_every_combination() {
    let mut h = with_slice(Tool::SliceSelect, true);
    let host = craft::ui::runtime::windows::WindowHost::of(&h.ctx);
    for (other, caps) in [("standard", false), ("standard", true), ("precise", false), ("precise", true)] {
        h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": other})).unwrap();
        host.set_caps_lock(Some(caps));
        h.run_steps(2);
        // Caps Lock inverts the preference for the canvas, so with both on the canvas is not precise; the preference
        // alone still keeps today's pointers. Only the plain combination gets the knife.
        let knife_expected = other == "standard" && !caps;
        for point in [[110.0, 100.0], [300.0, 250.0], [-60.0, 150.0]] {
            let shown = cursor(&mut h, point, Modifiers::NONE);
            assert_eq!(is_knife(&shown, false), knife_expected, "Other Cursors {other}, Caps Lock {caps}, at {point:?}: {shown:?}");
        }
    }
}

#[test]
fn the_scroll_bars_keep_their_own_pointer() {
    let mut h = with_slice(Tool::SliceSelect, true);
    let view = crate::canvas::testing::view(h.state()).expect("the canvas shows the document");
    let bar = view.rect.right_center() - egui::vec2(3.0, 0.0);
    h.event(egui::Event::PointerMoved(bar));
    h.run_steps(2);
    let shown = craft::ui::runtime::cursor::current(&h.ctx);
    assert!(!is_knife(&shown, false), "the vertical scroll bar: {shown:?}");
}
