//! #12508: the modifiers held when a Type Mask starts decide how its commit combines with the
//! selection that is already there - ⇧ at the click adds its glyphs, ⌥ at the start of a drag
//! subtracts them. A mask started without modifiers still replaces the selection (#12073), and ⇧ or
//! ⌥ held only at the commit keeps replacing. The cases the issue marks *not measured* keep today's
//! behaviour and are pinned here: ⌥ at a click without a drag, ⇧⌥ at the start, ⇧ at the start of a
//! box drag, and ⌥ at the start of a drag with no selection to subtract from.
//!
//! The expected selection is the engine's own `type.createSelection` with that `operation`, run on
//! the working layer of the same session in the same document: the combining is our own state's
//! arithmetic, not a measured output geometry. Its box is drawn with the same modifiers, because
//! the Paragraph Text Size dialog keeps the drawn decimals a plain drag rounds away.

use egui::Modifiers;
use photocraft_algo::selection::mask_from_surface;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::state::Tool;

use super::mask_replace_selection_tests::{bounds, click, new_app, selection};

/// Replace today's selection by one over the whole document, the state the Alt+drag case is measured
/// with.
fn select_all(app: &mut PhotocraftApp, w: f64, h: f64) {
    app.run("select.rect", json!({"x": 0.0, "y": 0.0, "width": w, "height": h})).unwrap();
    app.sync_views();
}

/// `new_app` with nothing selected: the state a ⌥+drag has no measured rule for.
fn no_selection_app() -> Box<PhotocraftApp> {
    let mut app = new_app();
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    assert!(selection(&app).is_none(), "no selection to combine with");
    app
}

/// Start a mask with a click at `at` holding `mods`, and type `s` into it.
fn point_mask(app: &mut PhotocraftApp, at: (f64, f64), s: &str, mods: Modifiers) {
    click(app, at.0, at.1, mods);
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "the click starts a Type Mask session");
    super::host::type_text(app, s);
}

/// OK the Paragraph Text Size dialog a Type Mask's ⌥+drag opened (#12090, #29448).
fn confirm_size(app: &mut PhotocraftApp) {
    let open = app.framework.dialogs.open_dialogs();
    assert_eq!(open.len(), 1, "the ⌥+drag opens the Paragraph Text Size dialog");
    let id = open[0].id;
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// Start a mask with a drag from `from` to `to` holding `mods` at press and release, and type `s`.
/// With ⌥ the box goes through the Paragraph Text Size dialog, confirmed as it opens.
fn box_mask(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], s: &str, mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, mods);
    if mods.alt {
        confirm_size(app);
    }
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "the drag starts a Type Mask session");
    super::host::type_text(app, s);
}

/// A click at `at` with `press` held at the press and `release` at the release, then `s` typed: the
/// modifiers can change between the two, as a key let go or pressed mid-click does.
fn point_mask_changing(app: &mut PhotocraftApp, at: (f64, f64), s: &str, press: Modifiers, release: Modifiers) {
    tool_event(app, ToolEvent::Down { x: at.0, y: at.1, pressure: 1.0 }, press);
    tool_event(app, ToolEvent::Up { x: at.0, y: at.1 }, release);
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "the click starts a Type Mask session");
    super::host::type_text(app, s);
}

/// A drag from `from` to `to` with `press` held at the press and `release` through the move and the
/// release.
fn drag_changing(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], press: Modifiers, release: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, press);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, release);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, release);
}

/// Commit the open mask through the tool's own commit.
fn commit(app: &mut PhotocraftApp, mods: Modifiers) {
    super::commit_with(app, mods);
    assert!(app.ui.text_edit.is_none(), "the commit ended the session");
}

/// What the commit of `app`'s open mask does in the engine when it is told `operation` on the very
/// same working layer: the combining the tool's commit is expected to reach by itself.
fn combine_with(app: &mut PhotocraftApp, operation: &str) -> Option<Surface> {
    let ed = app.ui.text_edit.take().expect("an open mask session");
    app.run("type.createSelection", json!({"layer": ed.layer, "removeLayer": true, "operation": operation})).unwrap();
    selection(app)
}

/// The selection's coverage over `area`, as a float mask.
fn coverage(app: &PhotocraftApp, area: Rect) -> Vec<f32> {
    let st = app.session.active().unwrap();
    mask_from_surface(st.doc.selection.as_ref(), area)
}

// ---------------------------------------------------------------- the two measured start modifiers

/// The mode is the press's: ⇧ or ⌥ let go before the release still adds or subtracts, through
/// the Paragraph Text Size dialog of both Type Mask tools too (the issue measures "⇧ down, click, ⇧ up").
#[test]
fn a_start_modifier_let_go_before_the_release_still_counts() {
    let mut oracle_app = new_app();
    point_mask(&mut oracle_app, (100.0, 200.0), "AB", Modifiers::NONE);
    let added = combine_with(&mut oracle_app, "add");
    let mut app = new_app();
    point_mask_changing(&mut app, (100.0, 200.0), "AB", Modifiers::SHIFT, Modifiers::NONE);
    commit(&mut app, Modifiers::NONE);
    assert_eq!(selection(&app), added, "⇧ at the press adds though it was up at the release");

    let mut oracle_app = new_app();
    select_all(&mut oracle_app, 800.0, 400.0);
    box_mask(&mut oracle_app, [100.0, 100.0], [400.0, 300.0], "ABCD", Modifiers::ALT);
    let subtracted = combine_with(&mut oracle_app, "subtract");
    let mut app = new_app();
    select_all(&mut app, 800.0, 400.0);
    drag_changing(&mut app, [100.0, 100.0], [400.0, 300.0], Modifiers::ALT, Modifiers::NONE);
    confirm_size(&mut app);
    super::host::type_text(&mut app, "ABCD");
    commit(&mut app, Modifiers::NONE);
    assert_eq!(selection(&app), subtracted, "⌥ at the press subtracts though it was up at the release");

    let mut app = new_app();
    app.ui.tool = Tool::VerticalTypeMask;
    select_all(&mut app, 800.0, 400.0);
    let whole = bounds(&selection(&app)).expect("the whole-canvas selection");
    let before: f64 = coverage(&app, whole).iter().map(|v| f64::from(*v)).sum();
    drag_changing(&mut app, [100.0, 100.0], [400.0, 300.0], Modifiers::ALT, Modifiers::NONE);
    confirm_size(&mut app);
    super::host::type_text(&mut app, "ABCD");
    commit(&mut app, Modifiers::NONE);
    let after: f64 = coverage(&app, whole).iter().map(|v| f64::from(*v)).sum();
    assert_eq!(bounds(&selection(&app)), Some(whole), "the bounds stay the whole canvas");
    assert!(after < before - 100.0, "the dialog's mask subtracts: {before} selected, {after} after the commit");
}

/// ⇧ or ⌥ pressed only after the press, by the release, is not the start's: the mask replaces.
#[test]
fn a_modifier_pressed_only_by_the_release_still_replaces() {
    let mut oracle_app = new_app();
    point_mask(&mut oracle_app, (100.0, 200.0), "AB", Modifiers::NONE);
    let replaced = combine_with(&mut oracle_app, "new");
    let mut app = new_app();
    point_mask_changing(&mut app, (100.0, 200.0), "AB", Modifiers::NONE, Modifiers::SHIFT);
    commit(&mut app, Modifiers::NONE);
    assert_eq!(selection(&app), replaced, "⇧ at the release only: replace");

    let mut oracle_app = new_app();
    select_all(&mut oracle_app, 800.0, 400.0);
    box_mask(&mut oracle_app, [100.0, 100.0], [400.0, 300.0], "ABCD", Modifiers::NONE);
    let replaced = combine_with(&mut oracle_app, "new");
    let mut app = new_app();
    select_all(&mut app, 800.0, 400.0);
    drag_changing(&mut app, [100.0, 100.0], [400.0, 300.0], Modifiers::NONE, Modifiers::ALT);
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "the drag starts a Type Mask session");
    super::host::type_text(&mut app, "ABCD");
    commit(&mut app, Modifiers::NONE);
    assert_eq!(selection(&app), replaced, "⌥ at the release only: replace");
}

// ---------------------------------------------------------------- the guards the issue names

/// Not measured: ⌥ at a click without a drag (one run replaced, a second committed nothing) keeps
/// today's replace.
#[test]
fn alt_at_a_click_without_a_drag_still_replaces_the_selection() {
    let mut oracle_app = new_app();
    point_mask(&mut oracle_app, (100.0, 200.0), "AB", Modifiers::NONE);
    let replaced = combine_with(&mut oracle_app, "new");

    let mut app = new_app();
    point_mask(&mut app, (100.0, 200.0), "AB", Modifiers::ALT);
    commit(&mut app, Modifiers::NONE);
    assert_eq!(selection(&app), replaced, "⌥ at a click is not the measured ⌥+drag");
}

/// Not measured: ⇧ or ⇧⌥ held at the start of a drag (box) keeps today's replace. The measured add is the
/// ⇧ click, and the ⌥ in ⇧⌥ is not the measured ⌥+drag subtract.
#[test]
fn shift_with_or_without_alt_at_the_start_of_a_drag_still_replaces_the_selection() {
    for mods in [Modifiers::SHIFT, Modifiers { shift: true, alt: true, ..Modifiers::NONE }] {
        let mut oracle_app = new_app();
        select_all(&mut oracle_app, 800.0, 400.0);
        box_mask(&mut oracle_app, [100.0, 100.0], [400.0, 300.0], "ABCD", mods);
        let replaced = combine_with(&mut oracle_app, "new");

        let mut app = new_app();
        select_all(&mut app, 800.0, 400.0);
        box_mask(&mut app, [100.0, 100.0], [400.0, 300.0], "ABCD", mods);
        commit(&mut app, Modifiers::NONE);
        assert_eq!(selection(&app), replaced, "{mods:?} at a drag's start neither adds, subtracts nor intersects");
    }
}

/// The measured ⌥+drag case is "(with a selection)". With no selection to subtract from, the commit
/// keeps today's replace.
#[test]
fn alt_at_the_start_of_a_drag_without_a_selection_still_replaces_the_selection() {
    let mut oracle_app = no_selection_app();
    box_mask(&mut oracle_app, [100.0, 100.0], [400.0, 300.0], "ABCD", Modifiers::ALT);
    let replaced = combine_with(&mut oracle_app, "new");

    let mut app = no_selection_app();
    box_mask(&mut app, [100.0, 100.0], [400.0, 300.0], "ABCD", Modifiers::ALT);
    commit(&mut app, Modifiers::NONE);
    assert_eq!(selection(&app), replaced, "nothing to subtract from: the glyphs are selected as today");
}
