//! Several selected slices and the arrow keys (#26902): an arrow moves every selected user slice 1 px and
//! Shift+arrow 10 px, each press one history step named "Drag Slices", as measured in the reference application on a
//! 600 x 400 document with the user slices A [100,100,250,200] and B [300,50,450,150]. Rectangles are
//! [left, top, right, bottom] in document pixels.
//!
//! Shift+click, which selects several slices, is #26571; until it lands these tests put the second slice into the
//! selection set directly.

use egui::{Key, Modifiers};
use photocraft_doc::slices;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const A: Rect = Rect { x0: 100, y0: 100, x1: 250, y1: 200 };
const B: Rect = Rect { x0: 300, y0: 50, x1: 450, y1: 150 };

fn new_slice(rect: Rect) -> Value {
    json!({"rect": [rect.x0, rect.y0, rect.width(), rect.height()]})
}

/// The measured document with Slice Select on and A selected by a click, which also gives A the keyboard. The ids of
/// A and B.
fn clicked_a() -> (Box<PhotocraftApp>, u32, u32) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    let mut id = |rect| app.run("slice.new", new_slice(rect)).unwrap()["slice"].as_u64().unwrap() as u32;
    let (a, b) = (id(A), id(B));
    app.ui.tool = Tool::SliceSelect;
    testing::frame(&mut app);
    let inside = [175.0, 150.0];
    testing::press(&mut app, inside, Modifiers::NONE);
    testing::release(&mut app, inside, Modifiers::NONE);
    assert_eq!(app.ui.slices.selected, Some(number(&app, a)), "the click selects A");
    assert_eq!((rect(&app, a), rect(&app, b)), (A, B), "and moves nothing");
    (app, a, b)
}

/// Adds the slices `ids` to the selection, as Shift+click does.
fn also_select(app: &mut PhotocraftApp, ids: &[u32]) {
    app.ui.slices.also_selected = ids.iter().map(|&id| number(app, id)).collect();
    testing::frame(app);
}

/// The display number of stored slice `id`.
fn number(app: &PhotocraftApp, id: u32) -> usize {
    slices::resolve(&app.session.active().unwrap().doc).into_iter().find(|r| r.id == Some(id)).expect("the slice shows").number
}

fn rect(app: &PhotocraftApp, id: u32) -> Rect {
    app.session.active().unwrap().doc.slices.get(id).expect("the slice is stored").rect
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn last_step(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.entries().last().map(|entry| entry.as_str().to_owned())
}

/// The selected slices as stored ids, in any order.
fn selected_ids(app: &PhotocraftApp) -> Vec<u32> {
    let resolved = slices::resolve(&app.session.active().unwrap().doc);
    let mut ids: Vec<u32> = super::selected_numbers(app).into_iter().filter_map(|n| resolved.iter().find(|r| r.number == n)?.id).collect();
    ids.sort_unstable();
    ids
}

#[test]
fn arrows_move_both_selected_slices_one_drag_slices_step_a_press_and_one_undo_puts_both_back() {
    let (mut app, a, b) = clicked_a();
    also_select(&mut app, &[b]);
    let n = steps(&app);
    testing::key(&mut app, Key::ArrowRight, Modifiers::NONE);
    assert_eq!((rect(&app, a), rect(&app, b)), (Rect::new(101, 100, 251, 200), Rect::new(301, 50, 451, 150)), "Right moves both 1 px");
    assert_eq!((steps(&app), last_step(&app).as_deref()), (n + 1, Some("Drag Slices")), "as one history step");
    testing::key(&mut app, Key::ArrowRight, Modifiers::NONE);
    let after_two = (rect(&app, a), rect(&app, b));
    testing::key(&mut app, Key::ArrowDown, Modifiers::SHIFT);
    assert_eq!((rect(&app, a), rect(&app, b)), (Rect::new(102, 110, 252, 210), Rect::new(302, 60, 452, 160)), "the measured rectangles");
    assert_eq!((steps(&app), last_step(&app).as_deref()), (n + 3, Some("Drag Slices")), "one history step a key press");
    let mut both = [a, b];
    both.sort_unstable();
    assert_eq!(selected_ids(&app), both, "both slices stay selected");

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((rect(&app, a), rect(&app, b)), after_two, "one undo puts back both slices the last key press moved");
}

#[test]
fn with_one_slice_selected_the_arrows_move_only_it_as_drag_slice() {
    let (mut app, a, b) = clicked_a();
    let n = steps(&app);
    for (key, mods) in [(Key::ArrowRight, Modifiers::NONE), (Key::ArrowRight, Modifiers::NONE), (Key::ArrowDown, Modifiers::SHIFT)] {
        testing::key(&mut app, key, mods);
        assert_eq!(last_step(&app).as_deref(), Some("Drag Slice"), "the step keeps its name for one slice");
    }
    assert_eq!((rect(&app, a), rect(&app, b)), (Rect::new(102, 110, 252, 210), B), "A moves as measured and B stays");
    assert_eq!(steps(&app), n + 3, "one history step a key press");
}

#[test]
fn with_lock_slices_on_no_selected_slice_moves() {
    let (mut app, a, b) = clicked_a();
    also_select(&mut app, &[b]);
    for tool in [Tool::SliceSelect, Tool::Slice] {
        app.ui.tool = tool;
        app.run("view.lockSlices", json!({"on": true})).unwrap();
        testing::frame(&mut app);
        let n = steps(&app);
        for (key, mods) in [(Key::ArrowRight, Modifiers::NONE), (Key::ArrowDown, Modifiers::SHIFT)] {
            testing::key(&mut app, key, mods);
        }
        assert_eq!((rect(&app, a), rect(&app, b), steps(&app)), (A, B, n), "{tool:?}: locked slices stay, with no history step");
        app.run("view.lockSlices", json!({"on": false})).unwrap();
    }
}

/// The Slice tool's own arrow keys (#26605) take the other selected slices along too.
#[test]
fn the_slice_tool_arrows_move_both_selected_slices_in_one_step() {
    let (mut app, a, b) = clicked_a();
    also_select(&mut app, &[b]);
    app.ui.tool = Tool::Slice;
    testing::frame(&mut app);
    let n = steps(&app);
    testing::key(&mut app, Key::ArrowLeft, Modifiers::SHIFT);
    assert_eq!((rect(&app, a), rect(&app, b)), (Rect::new(90, 100, 240, 200), Rect::new(290, 50, 440, 150)), "Shift+Left moves both 10 px");
    assert_eq!((steps(&app), last_step(&app).as_deref()), (n + 1, Some("Drag Slices")), "as one history step");
}

/// Not measured, so as before this change: with an auto slice among the selected ones the arrow moves the slice that
/// has the keyboard, alone.
#[test]
fn with_an_auto_slice_among_the_selected_only_the_focused_slice_moves() {
    let (mut app, a, b) = clicked_a();
    let auto = slices::resolve(&app.session.active().unwrap().doc).into_iter().find(|r| r.id.is_none()).expect("an auto slice").number;
    app.ui.slices.also_selected = vec![number(&app, b), auto];
    testing::frame(&mut app);
    let n = steps(&app);
    testing::key(&mut app, Key::ArrowRight, Modifiers::NONE);
    assert_eq!((rect(&app, a), rect(&app, b)), (Rect::new(101, 100, 251, 200), B), "A moves and B stays");
    assert_eq!((steps(&app), last_step(&app).as_deref()), (n + 1, Some("Drag Slice")), "as the step of one slice");
}

/// A plain click selects one slice again, so the next arrow moves only it.
#[test]
fn a_plain_click_ends_the_selection_of_several() {
    let (mut app, a, b) = clicked_a();
    also_select(&mut app, &[b]);
    let inside_b = [375.0, 100.0];
    testing::press(&mut app, inside_b, Modifiers::NONE);
    testing::release(&mut app, inside_b, Modifiers::NONE);
    assert_eq!(selected_ids(&app), [b], "the click selects B alone");
    testing::key(&mut app, Key::ArrowRight, Modifiers::NONE);
    assert_eq!((rect(&app, a), rect(&app, b)), (A, Rect::new(301, 50, 451, 150)), "and the arrow moves only B");
}

/// A right-click on another slice selects it alone, so the slices selected before it stay where they are.
#[test]
fn a_right_click_on_another_slice_ends_the_selection_of_several() {
    let (mut app, a, b) = clicked_a();
    // Below A and B, so their numbers stay.
    let third = Rect::new(100, 250, 200, 350);
    let c = app.run("slice.new", new_slice(third)).unwrap()["slice"].as_u64().unwrap() as u32;
    also_select(&mut app, &[b]);
    assert_eq!(selected_ids(&app), [a, b], "A and B are selected");
    let on_c = number(&app, c) as u32;
    assert!(super::select_for_menu(&mut app, on_c), "the right-click selects C");
    app.ui.tool = Tool::Slice;
    testing::frame(&mut app);
    testing::key(&mut app, Key::ArrowRight, Modifiers::NONE);
    assert_eq!((rect(&app, a), rect(&app, b), rect(&app, c)), (A, B, Rect::new(101, 250, 201, 350)), "only C moves");
}

/// The same move without the GUI: `slice.set` with `"slices"` and `"offset"` on a session of its own.
#[test]
fn slice_set_moves_several_slices_in_one_step_or_none_of_them() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    let mut id = |rect| s.execute("slice.new", new_slice(rect)).unwrap()["slice"].as_u64().unwrap() as u32;
    let (a, b) = (id(A), id(B));
    let rects = |s: &photocraft_engine::Session| {
        let doc = &s.active().unwrap().doc;
        (doc.slices.get(a).unwrap().rect, doc.slices.get(b).unwrap().rect)
    };
    let past = |s: &photocraft_engine::Session| s.active().unwrap().history.past_len();
    let n = past(&s);

    s.execute("slice.set", json!({"slices": [a, b], "offset": [2, 10]})).unwrap();
    assert_eq!(rects(&s), (Rect::new(102, 110, 252, 210), Rect::new(302, 60, 452, 160)), "both slices move by the offset");
    let name = s.active().unwrap().history.entries().last().map(|entry| entry.as_str().to_owned());
    assert_eq!((past(&s), name.as_deref()), (n + 1, Some("Drag Slices")), "in one history step");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(rects(&s), (A, B), "one undo puts both back");
    s.execute("edit.redo", json!({})).unwrap();

    // A request one slice cannot follow moves none: B would leave the canvas, an id names no slice or an edge would
    // pass the last representable pixel. A rectangle or a link target beside the offset is two requests in one.
    let before = (rects(&s), past(&s));
    for params in [
        json!({"slices": [a, b], "offset": [0, -400]}),
        json!({"slices": [a, 9999], "offset": [1, 0]}),
        json!({"slices": [a, b], "offset": [i32::MAX, 0]}),
        json!({"slices": [a, b], "offset": [1, 0], "rect": [0, 0, 10, 10]}),
        json!({"slices": [a, b], "offset": [1, 0], "target": "_blank"}),
        json!({"slices": [a, b]}),
        json!({"slices": [], "offset": [1, 0]}),
    ] {
        assert!(s.execute("slice.set", params.clone()).is_err(), "{params} is refused");
        assert_eq!((rects(&s), past(&s)), before, "{params} changes no slice and adds no step");
    }

    // The history-coalescing key every command takes is no slice option: moves that share one are one step.
    for _ in 0..2 {
        s.execute("slice.set", json!({"slices": [a, b], "offset": [1, 0], "coalesce": "nudge"})).unwrap();
    }
    assert_eq!(rects(&s).0, Rect::new(before.0.0.x0 + 2, before.0.0.y0, before.0.0.x1 + 2, before.0.0.y1), "both moves with a coalescing key land");
    assert_eq!(past(&s), before.1 + 1, "as one history step");
    let before = (rects(&s), past(&s));

    s.execute("view.lockSlices", json!({"on": true})).unwrap();
    assert!(s.execute("slice.set", json!({"slices": [a, b], "offset": [1, 0]})).is_err(), "Lock Slices refuses the move");
    assert_eq!(rects(&s), before.0, "and nothing moves");
}
