//! Slice tool: an arrow key moves the selected user slice 1 px and Shift+arrow 10 px, each press one history step
//! named "Drag Slice", as measured in the reference application (#26605). A held arrow moves it once. Rectangles are
//! [left, top, right, bottom] in document pixels.

use egui::{Key, Modifiers};
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// A 600 x 400 document with the Slice tool and the slice [0,0,200,150] drawn by a drag, which leaves it selected.
fn drawn() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    app.ui.tool = Tool::Slice;
    testing::press(&mut app, [0.0, 0.0], Modifiers::NONE);
    testing::move_to(&mut app, [200.0, 150.0], Modifiers::NONE);
    testing::release(&mut app, [200.0, 150.0], Modifiers::NONE);
    assert_eq!(rects(&app), [Rect::new(0, 0, 200, 150)], "the drag draws the measured slice");
    assert!(app.ui.slices.selected.is_some(), "the drawn slice is selected");
    app
}

fn rects(app: &PhotocraftApp) -> Vec<Rect> {
    app.session.active().unwrap().doc.slices.list.iter().map(|slice| slice.rect).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn last_step(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.entries().last().map(|entry| entry.as_str().to_owned())
}

/// What an arrow key could change: the slices, the layers' pixels and the history.
fn state(app: &PhotocraftApp) -> (Vec<Rect>, usize, u64) {
    let st = app.session.active().unwrap();
    (rects(app), steps(app), st.revision)
}

#[test]
fn arrows_move_the_selected_slice_one_pixel_and_shift_ten_as_drag_slice_steps() {
    let mut app = drawn();
    let n = steps(&app);
    testing::key(&mut app, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(rects(&app), [Rect::new(1, 0, 201, 150)], "ArrowRight moves the slice 1 px");
    assert_eq!((steps(&app), last_step(&app).as_deref()), (n + 1, Some("Drag Slice")), "one history step");
    testing::key(&mut app, Key::ArrowRight, Modifiers::SHIFT);
    assert_eq!(rects(&app), [Rect::new(11, 0, 211, 150)], "Shift+ArrowRight moves it 10 px");
    assert_eq!((steps(&app), last_step(&app).as_deref()), (n + 2, Some("Drag Slice")), "one more history step");
    assert!(app.ui.slices.selected.is_some(), "the slice stays selected");
    testing::key(&mut app, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rects(&app), [Rect::new(11, 1, 211, 151)], "ArrowDown moves it down");

    // The same move without the GUI: `slice.set` on a session of its own ends at the same rectangle and step name.
    let mut headless = photocraft_engine::Session::new();
    headless.execute("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    let id = headless.execute("slice.new", json!({"rect": [0, 0, 200, 150]})).unwrap()["slice"].clone();
    headless.execute("slice.set", json!({"slice": id, "rect": [1, 0, 200, 150]})).unwrap();
    let st = headless.active().unwrap();
    assert_eq!(st.doc.slices.list.iter().map(|slice| slice.rect).collect::<Vec<_>>(), [Rect::new(1, 0, 201, 150)]);
    assert_eq!(st.history.entries().last().map(|entry| entry.as_str()), Some("Drag Slice"));
}

#[test]
fn with_no_slice_selected_the_arrows_change_nothing() {
    let mut app = drawn();
    app.ui.slices.selected = None;
    let before = state(&app);
    for (key, mods) in [(Key::ArrowRight, Modifiers::NONE), (Key::ArrowDown, Modifiers::SHIFT)] {
        testing::key(&mut app, key, mods);
    }
    assert_eq!(state(&app), before, "no slice and no layer moves, and no history step is added");
}

#[test]
fn with_lock_slices_on_the_arrows_move_nothing() {
    let mut app = drawn();
    app.run("view.lockSlices", json!({"on": true})).unwrap();
    let before = state(&app);
    for (key, mods) in [(Key::ArrowRight, Modifiers::NONE), (Key::ArrowLeft, Modifiers::SHIFT)] {
        testing::key(&mut app, key, mods);
    }
    assert_eq!(state(&app), before, "a locked slice stays where it is");
    assert!(app.ui.slices.selected.is_some(), "and stays selected");
}

#[test]
fn arrows_held_with_alt_ctrl_or_cmd_move_nothing() {
    let mut app = drawn();
    let before = state(&app);
    for mods in [Modifiers::ALT, Modifiers::CTRL, Modifiers::COMMAND, Modifiers::CTRL | Modifiers::SHIFT] {
        testing::key(&mut app, Key::ArrowRight, mods);
        assert_eq!(state(&app), before, "{mods:?}+ArrowRight leaves the slice and the history alone");
    }
    testing::key(&mut app, Key::ArrowRight, Modifiers::NONE);
    assert_ne!(state(&app), before, "the plain arrow still moves the slice afterwards");
}

/// Holding an arrow sends further presses with no release between them, which the window reports with `repeat` unset:
/// only the first press moves the slice, also when what refused it (here Lock Slices) ends while the key is held.
#[test]
fn a_held_arrow_moves_the_slice_at_most_once() {
    let mut app = drawn();
    let arrow = |pressed| egui::Event::Key { key: Key::ArrowRight, physical_key: Some(Key::ArrowRight), pressed, repeat: false, modifiers: Modifiers::NONE };
    let send = |app: &mut PhotocraftApp, events: Vec<egui::Event>| {
        testing::raw_frame(app, events);
        testing::frame(app);
    };
    let [start] = rects(&app)[..] else { panic!("one slice") };
    send(&mut app, vec![arrow(true)]);
    let pressed = state(&app);
    assert_ne!(pressed.0, [start], "the press moves the slice");
    for _ in 0..3 {
        send(&mut app, vec![arrow(true)]);
    }
    // The last repeat and the release arrive in one frame.
    send(&mut app, vec![arrow(true), arrow(false)]);
    assert_eq!(state(&app), pressed, "the repeats change neither the slice nor the history");
    send(&mut app, vec![arrow(true), arrow(false)]);
    assert_ne!(state(&app), pressed, "a fresh press moves it again");

    app.run("view.lockSlices", json!({"on": true})).unwrap();
    let locked = state(&app);
    send(&mut app, vec![arrow(true)]);
    app.run("view.lockSlices", json!({"on": false})).unwrap();
    send(&mut app, vec![arrow(true)]);
    assert_eq!(state(&app), locked, "a key held since the slices were locked does not move them");
}

/// A slice that ends at the last representable pixel cannot move further: the arrow leaves its size and the history
/// alone instead of moving only the edges that can.
#[test]
fn an_arrow_past_the_last_representable_pixel_leaves_the_slice_as_it_is() {
    let mut app = drawn();
    let id = app.session.active().unwrap().doc.slices.list[0].id;
    app.run("slice.set", json!({"slice": id, "rect": [0, 0, i32::MAX, 150]})).unwrap();
    assert_eq!(rects(&app), [Rect::new(0, 0, i32::MAX, 150)], "the slice reaches the last pixel");
    assert!(app.ui.slices.selected.is_some(), "and is still selected");
    let before = state(&app);
    for mods in [Modifiers::NONE, Modifiers::SHIFT] {
        testing::key(&mut app, Key::ArrowRight, mods);
        assert_eq!(state(&app), before, "{mods:?}+ArrowRight changes neither the slice nor the history");
    }
    testing::key(&mut app, Key::ArrowLeft, Modifiers::NONE);
    let [moved] = rects(&app)[..] else { panic!("one slice") };
    assert_eq!(moved.x1 - moved.x0, i32::MAX, "ArrowLeft, which fits, moves the slice whole: {moved:?}");
    assert!(moved.x0 < 0, "to the left: {moved:?}");
}

/// Two views of the document side by side (Window > Arrange > New Window, then 2-up), the one behind rotated a
/// quarter turn: with nothing focused both canvases are offered the arrow, and it moves the slice by the front view,
/// whichever of the two that is.
#[test]
fn with_two_views_of_the_document_the_arrow_goes_by_the_front_view() {
    for front in [0, 1] {
        let mut app = drawn();
        let ctx = app.ctx().clone();
        let doc = app.session.active().unwrap().doc.id;
        crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
        crate::menus::invoke(&mut app, &ctx, "window.arrange.twoUpVertical", json!({})).unwrap();
        testing::shown(&mut app);
        let views = crate::canvas::document_windows::views_of(&app, doc);
        assert_eq!(views.len(), 2, "two views of the document");
        crate::canvas::document_windows::activate_view(&mut app, views[front]);
        crate::canvas::document_windows::view_mut(&mut app, views[1 - front]).expect("the view behind").rotation = 90.0;
        testing::shown(&mut app);
        // The drag that drew the slice left the keyboard focus on the first view's canvas.
        craft::ui::runtime::focus::release_keyboard(&ctx);
        testing::frame(&mut app);
        assert!(!craft::ui::runtime::focus::has_any(&ctx), "nothing has the focus");
        let [before] = rects(&app)[..] else { panic!("one slice") };
        testing::key(&mut app, Key::ArrowRight, Modifiers::NONE);
        let [after] = rects(&app)[..] else { panic!("one slice") };
        assert_eq!(
            after,
            Rect::new(before.x0 + 1, before.y0, before.x1 + 1, before.y1),
            "view {front} in front: ArrowRight moves the slice exactly 1 px right and not along the rotated view's axis"
        );
    }
}
