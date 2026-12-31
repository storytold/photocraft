//! Slice and Slice Select: a right-click on a slice selects it and opens the slice menu, with the
//! rows, order and enabled states measured in the reference application (#26582, #26583). Rectangles in
//! the comments are [left, top, right, bottom] in document pixels.

use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{self, control};
use crate::canvas_tool_menu::{MenuKind, SLICE_BRING_FORWARD, SLICE_BRING_TO_FRONT, SLICE_SEND_BACKWARD, SLICE_SEND_TO_BACK};
use crate::state::Tool;

/// The measured document: 600 x 400 with user slices A [100,100,250,200], B [300,50,450,150] and
/// C [350,250,500,350], drawn in that order. Returns the app and the three ids.
fn measured(tool: Tool) -> (Box<PhotocraftApp>, [u32; 3]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    let mut new = |rect: [i32; 4]| app.run("slice.new", json!({"rect": rect})).unwrap()["slice"].as_u64().unwrap() as u32;
    let ids = [new([100, 100, 150, 100]), new([300, 50, 150, 100]), new([350, 250, 150, 100])];
    app.ui.slices.selected = None;
    app.ui.tool = tool;
    (app, ids)
}

const IN_A: [f64; 2] = [150.0, 150.0];
const IN_B: [f64; 2] = [400.0, 100.0];
const IN_C: [f64; 2] = [420.0, 300.0];
const ARRANGE: [&str; 4] = [SLICE_BRING_TO_FRONT, SLICE_BRING_FORWARD, SLICE_SEND_BACKWARD, SLICE_SEND_TO_BACK];

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn ids(app: &PhotocraftApp) -> Vec<u32> {
    app.session.active().unwrap().doc.slices.list.iter().map(|s| s.id).collect()
}

fn number_of(app: &PhotocraftApp, id: u32) -> usize {
    let doc = &app.session.active().unwrap().doc;
    photocraft_doc::slices::resolve(doc).into_iter().find(|r| r.id == Some(id)).expect("the slice resolves").number
}

fn right_click(app: &mut PhotocraftApp, at: [f64; 2]) {
    testing::secondary_click(app, at, Modifiers::NONE);
}

fn rows(app: &mut PhotocraftApp) -> Vec<Value> {
    let inspected = control(app, "ui.inspect", json!({}));
    inspected.pointer("/result/canvasToolMenu/entries").and_then(Value::as_array).cloned().unwrap_or_default()
}

fn choose(app: &mut PhotocraftApp, id: &str) -> Value {
    control(app, "ui.context.choose", json!({"id": id}))
}

fn row<'a>(rows: &'a [Value], id: &str) -> &'a Value {
    rows.iter().find(|row| row["id"] == id).unwrap_or_else(|| panic!("{id} is listed"))
}

fn enabled(rows: &[Value], id: &str) -> bool {
    row(rows, id)["enabled"] == true
}

#[test]
fn a_right_click_on_a_slice_selects_it_and_lists_the_measured_rows() {
    for tool in [Tool::Slice, Tool::SliceSelect] {
        let (mut app, [a, ..]) = measured(tool);
        let before = (steps(&app), ids(&app));
        right_click(&mut app, IN_A);
        assert_eq!(app.ui.slices.selected, Some(number_of(&app, a)), "{tool:?}: the click selects the slice under the pointer");
        assert_eq!((steps(&app), ids(&app)), before, "{tool:?}: the click itself edits nothing");
        let rows = rows(&mut app);
        let shape: Vec<Option<&str>> = rows.iter().map(|r| if r["separator"] == true { None } else { r["label"].as_str() }).collect();
        assert_eq!(
            shape,
            [
                Some("Delete Slice"),
                Some("Edit Slice Options…"),
                None,
                Some("Promote to User Slice"),
                Some("Combine Slices"),
                Some("Divide Slice…"),
                None,
                Some("Bring to Front"),
                Some("Bring Forward"),
                Some("Send Backward"),
                Some("Send to Back"),
            ],
            "{tool:?}"
        );
        // On A alone, as measured: Delete, Options and Divide live; Promote and Combine greyed.
        for id in ["slice.delete", "slice.set", "slice.divide"] {
            assert!(enabled(&rows, id), "{tool:?}: {id} is live on a user slice");
        }
        assert!(!enabled(&rows, "slice.promote"), "{tool:?}: a user slice is already one");
        // A is the bottommost of the three, so it only goes up. One slice alone combines with nothing.
        assert!(!enabled(&rows, "slice.combine"), "{tool:?}: Combine needs two slices");
        assert_eq!(ARRANGE.map(|id| enabled(&rows, id)), [true, true, false, false], "{tool:?}: the bottommost slice");
        right_click(&mut app, IN_C);
        assert_eq!(ARRANGE.map(|id| enabled(&self::rows(&mut app), id)), [false, false, true, true], "{tool:?}: the topmost slice");
    }
}

#[test]
fn delete_removes_only_the_slice_under_the_pointer_in_one_step() {
    let (mut app, [a, b, c]) = measured(Tool::SliceSelect);
    let before = steps(&app);
    right_click(&mut app, IN_B);
    assert_eq!(choose(&mut app, "slice.delete")["ok"], true);
    assert!(app.ui.canvas_tool_menu.is_none(), "choosing closes the menu");
    assert_eq!(ids(&app), vec![a, c], "only B goes");
    assert_eq!(steps(&app), before + 1, "one history step");
    assert_eq!(app.ui.slices.selected, None, "the deleted slice is no longer selected");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(ids(&app), vec![a, b, c], "undo restores it");
}

#[test]
fn context_options_edit_only_the_slice_under_the_pointer() {
    let (mut app, [a, b, c]) = measured(Tool::SliceSelect);
    let (na, nb) = (number_of(&app, a), number_of(&app, b));
    super::select(&mut app, Some(na), false);
    super::select(&mut app, Some(nb), true);
    right_click(&mut app, IN_C);
    assert_eq!(choose(&mut app, "slice.set")["ok"], true);
    assert_eq!(super::selected_numbers(&app), [number_of(&app, c)]);
    let id = app.ui.slices.options.as_ref().unwrap().0;
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "url", json!("c.html")).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let slices = &app.session.active().unwrap().doc.slices;
    assert_eq!(slices.get(c).unwrap().url, "c.html");
    assert!(slices.get(a).unwrap().url.is_empty());
    assert!(slices.get(b).unwrap().url.is_empty());
}

#[test]
fn context_options_on_a_selected_member_keep_the_group() {
    let (mut app, [a, b, _]) = measured(Tool::SliceSelect);
    let (na, nb) = (number_of(&app, a), number_of(&app, b));
    super::select(&mut app, Some(na), false);
    super::select(&mut app, Some(nb), true);
    assert!(!super::select_for_menu(&mut app, u32::MAX));
    assert_eq!(super::selected_numbers(&app), [na, nb]);
    right_click(&mut app, IN_B);
    assert_eq!(choose(&mut app, "slice.set")["ok"], true);
    assert_eq!(super::selected_numbers(&app), [nb, na]);
    assert_eq!(app.ui.slices.options_many.as_ref().unwrap().0, [b, a]);
}

#[test]
fn the_dialog_rows_open_their_dialogs_for_the_slice_under_the_pointer() {
    let (mut app, [a, b, _]) = measured(Tool::SliceSelect);
    let before = steps(&app);
    right_click(&mut app, IN_B);
    assert_eq!(choose(&mut app, "slice.set")["ok"], true);
    assert_eq!(app.ui.slices.options.as_ref().map(|(_, target, _)| *target), Some(super::SliceTarget::Stored(b)), "Slice Options opens for B");
    assert_eq!(steps(&app), before, "opening Slice Options adds no history step");
    app.framework.dialogs = craft::ui::dialog::DialogHost::new();
    app.ui.slices.options = None;
    right_click(&mut app, IN_A);
    assert_eq!(choose(&mut app, "slice.divide")["ok"], true);
    assert_eq!(app.ui.slices.divide.map(|(_, target)| target), Some(super::SliceTarget::Stored(a)), "Divide Slice opens for A");
    assert_eq!(steps(&app), before, "opening Divide Slice adds no history step");
}

#[test]
fn on_an_auto_slice_the_menu_offers_options_promote_and_divide() {
    let (mut app, stored) = measured(Tool::SliceSelect);
    // Top left of the canvas: no user slice there, only an auto slice.
    right_click(&mut app, [20.0, 20.0]);
    assert!(app.ui.slices.selected.is_some(), "the click selects the auto slice");
    assert_eq!(ids(&app), stored, "and stores nothing");
    let rows = rows(&mut app);
    let live: Vec<&str> = rows.iter().filter(|r| r["enabled"] == true).filter_map(|r| r["id"].as_str()).collect();
    assert_eq!(live, ["slice.set", "slice.promote", "slice.divide"]);
    let before = steps(&app);
    assert_eq!(choose(&mut app, "slice.promote")["ok"], true);
    assert_eq!((steps(&app), ids(&app).len()), (before + 1, stored.len() + 1), "Promote stores it as one step");
}

#[test]
fn on_a_layer_based_slice_no_menu_opens_and_the_selection_stays() {
    // Not measured, so the right-click keeps doing nothing.
    let (mut app, _) = measured(Tool::SliceSelect);
    app.run("view.clearSlices", json!({})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    app.run("layer.newLayerBasedSlice", json!({})).unwrap();
    right_click(&mut app, IN_A);
    assert!(app.ui.canvas_tool_menu.is_none(), "no menu opens");
    assert_eq!(app.ui.slices.selected, None);
}

#[test]
fn a_stacking_row_moves_the_slice_in_one_step_and_keeps_it_selected() {
    let (mut app, [a, b, c]) = measured(Tool::SliceSelect);
    // D covers the left of A, so bringing A to the front changes what shows of D and the numbers.
    let d = app.run("slice.new", json!({"rect": [80, 80, 60, 140]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let before = steps(&app);
    right_click(&mut app, [200.0, 150.0]);
    assert_eq!(choose(&mut app, SLICE_BRING_TO_FRONT)["ok"], true);
    assert_eq!(ids(&app), [b, c, d, a]);
    assert_eq!(steps(&app), before + 1);
    let doc = &app.session.active().unwrap().doc;
    let selected = photocraft_doc::slices::resolve(doc).into_iter().find(|r| Some(r.number) == app.ui.slices.selected);
    assert_eq!(selected.and_then(|r| r.id), Some(a), "A stays selected under its new number");
}

#[test]
fn an_edit_while_the_menu_is_open_stops_its_rows_acting_on_another_slice() {
    let (mut app, [a, b, c]) = measured(Tool::SliceSelect);
    right_click(&mut app, IN_B);
    assert!(app.ui.canvas_tool_menu.is_some(), "the slice menu is open on B");
    let b_number = number_of(&app, b);
    // A new slice above and left of B sorts before it, so B's display number now names another slice.
    app.run("slice.new", json!({"rect": [10, 10, 40, 30]})).unwrap();
    assert_ne!(number_of(&app, b), b_number, "B was renumbered");
    // Before any frame closes the menu, its rows already grey and refuse.
    let menu = app.ui.canvas_tool_menu.as_ref().unwrap();
    for command in ["slice.delete", "slice.set", "slice.divide"] {
        assert!(!crate::canvas_tool_menu::entry_enabled(&app, menu, command), "the stale {command} row is greyed");
    }
    assert!(!crate::canvas_tool_menu::available(&app, menu, "slice.delete"), "and refused at the guard");
    assert_ne!(choose(&mut app, "slice.delete")["ok"], true, "the stale row is refused");
    for id in [a, b, c] {
        assert!(ids(&app).contains(&id), "slice {id} is still there");
    }
    crate::canvas_tool_menu::close_stale(&mut app);
    assert!(app.ui.canvas_tool_menu.is_none(), "the stale menu closes");
}

#[test]
fn off_the_canvas_and_with_slices_locked_no_slice_menu_opens() {
    let (mut app, _) = measured(Tool::SliceSelect);
    right_click(&mut app, [-8.0, 20.0]);
    let kind = app.ui.canvas_tool_menu.as_ref().map(|m| m.kind.clone());
    assert!(matches!(kind, Some(MenuKind::Pasteboard)), "off the image the pasteboard menu stays: {kind:?}");
    app.ui.canvas_tool_menu = None;
    // Not measured: with Lock Slices on the right-click keeps doing nothing.
    app.run("view.lockSlices", json!({"on": true})).unwrap();
    let selected = app.ui.slices.selected;
    right_click(&mut app, IN_A);
    assert!(app.ui.canvas_tool_menu.is_none(), "a locked document opens no slice menu");
    assert_eq!(app.ui.slices.selected, selected, "and selects nothing");
}

#[test]
fn the_menu_key_opens_the_menu_on_the_selected_slice_not_the_one_under_the_view_centre() {
    use craft::host::target::Os;
    use craft::keymap::{Key, Mods};
    use craft::ui::runtime::windows::WindowHost;

    // The Slice tool: Slice Select lets its slices take the Menu key as parts, so the canvas never gets it there.
    let (mut app, [a, ..]) = measured(Tool::Slice);
    craft::ui::testing::windows::set_os(app.ctx(), Os::Windows);
    testing::shown(&mut app);
    // Slice D sits under the centre of the view, clear of A, B and C.
    let view = testing::view(&app).expect("the canvas shows a view");
    let centre = view.to_doc(view.rect.center());
    let d = app.run("slice.new", json!({"rect": [centre.x as i32 - 20, centre.y as i32 - 20, 40, 40]})).unwrap()["slice"].as_u64().unwrap() as u32;
    // A left click on A selects it and gives the canvas the keyboard focus.
    testing::click(&mut app, IN_A, Modifiers::NONE);
    let (a_number, d_number) = (number_of(&app, a), number_of(&app, d));
    assert_eq!(app.ui.slices.selected, Some(a_number), "A is selected");
    assert!(crate::slice_ui::slice_at(&app, [centre.x, centre.y]) == u32::try_from(d_number).ok(), "D is under the view centre");
    let before = (steps(&app), ids(&app));

    WindowHost::of(app.ctx()).inject_key(egui::ViewportId::ROOT, Key::Menu, Mods::NONE, false);
    testing::frame(&mut app);
    testing::frame(&mut app);
    let menu = app.ui.canvas_tool_menu.as_ref().expect("the Menu key opens the slice menu");
    assert_eq!(menu.in_slice, u32::try_from(a_number).ok(), "the menu is on A, not on D");
    assert_eq!(app.ui.slices.selected, Some(a_number), "A stays selected");
    assert_eq!((steps(&app), ids(&app)), before, "the key edits nothing");
}

#[test]
fn a_right_click_on_another_documents_tile_opens_no_slice_menu_and_selects_nothing() {
    use craft::behavior::{PointerButton, kurbo::Point};
    use craft::keymap::Mods;
    use craft::ui::canvas::ToolHost;
    use craft::ui::runtime::windows::WindowHost;

    use crate::canvas::document_display::CanvasHost;

    for tool in [Tool::Slice, Tool::SliceSelect] {
        let (mut app, [a, ..]) = measured(tool);
        app.background_jobs = false;
        app.run("file.new", json!({"width": 600, "height": 400, "name": "B", "background": "white"})).unwrap();
        app.run("document.activate", json!({"document": 0})).unwrap();
        app.sync_views();
        app.ui.extras.rulers = false;
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "window.arrange.tileAllVertically", json!({})).unwrap();
        testing::shown(&mut app);
        let click = |app: &mut PhotocraftApp, at: egui::Pos2| {
            let host = WindowHost::of(app.ctx());
            host.inject_click(egui::ViewportId::ROOT, at, PointerButton::Secondary, 1, Mods::NONE, false);
            for _ in 0..8 {
                testing::frame(app);
                if host.injected_idle() {
                    return;
                }
            }
            panic!("the tile click was not delivered");
        };
        let tile = |i| ToolHost::shown_space(&ctx, CanvasHost::main(i).canvas_id()).expect("the tile is shown").view;
        // A's slice A is at [100,100,250,200] in A; the same document point in B's tile lies in no slice of B.
        let in_b = tile(1).to_screen(Point::new(IN_A[0], IN_A[1]));
        assert!(tile(1).rect.contains(in_b) && !tile(0).rect.contains(in_b));
        let active = app.session.active().unwrap().doc.id;
        let before = (steps(&app), ids(&app), app.ui.slices.selected);

        click(&mut app, in_b);
        assert!(app.ui.canvas_tool_menu.is_none(), "{tool:?}: B's tile opens no slice menu for A");
        assert_eq!(app.session.active().unwrap().doc.id, active, "{tool:?}: the active document stays");
        assert_eq!((steps(&app), ids(&app), app.ui.slices.selected), before, "{tool:?}: nothing is selected or edited");

        // The active tile's own click on A still opens the menu.
        let in_a = tile(0).to_screen(Point::new(IN_A[0], IN_A[1]));
        click(&mut app, in_a);
        assert_eq!(app.ui.canvas_tool_menu.as_ref().and_then(|m| m.in_slice), u32::try_from(number_of(&app, a)).ok(), "{tool:?}: A's tile opens it");
    }
}
