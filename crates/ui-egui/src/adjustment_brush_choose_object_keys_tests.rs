//! #20043: the modifier keys while the Adjustment Brush's "Choose an object" button is on. Driven
//! the way the #17619 tests drive the same tool: the canvas through `tool_event`, the hover tint
//! through the finder's own `update`, and the pointer through the real canvas harness. Every case
//! the issue marks *not measured* is pinned by a guard test that holds today's behaviour.

use craft::behavior::Cursor;
use egui::Modifiers;
use photocraft_doc::LayerContent;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// Shift held.
const SHIFT: Modifiers = Modifiers { shift: true, alt: false, ctrl: false, command: false, mac_cmd: false };
/// Alt (⌥) held.
const ALT: Modifiers = Modifiers { shift: false, alt: true, ctrl: false, command: false, mac_cmd: false };
/// Ctrl held as a Windows press reports it: its own key, and the ⌘ the Move stand-in answers to.
const CTRL: Modifiers = Modifiers { shift: false, alt: false, ctrl: true, command: true, mac_cmd: false };

/// A 200 x 160 document: a red disc (centre 100, 80, radius 45) on blue, and the Adjustment Brush
/// picked. The same fixture as #17619's tests, our own and drawn in code.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Scene"})).unwrap();
    app.session
        .edit("paint", |d, a| {
            let s = d.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap();
            s.fill_rect(photocraft_geom::Rect::new(0, 0, 200, 160), &[0.2, 0.4, 0.8, 1.0]);
            for y in 0..160 {
                for x in 0..200 {
                    let (dx, dy) = (x as f32 + 0.5 - 100.0, y as f32 + 0.5 - 80.0);
                    if dx * dx + dy * dy <= 45.0 * 45.0 {
                        s.fill_rect(photocraft_geom::Rect::new(x, y, x + 1, y + 1), &[0.9, 0.2, 0.1, 1.0]);
                    }
                }
            }
            Ok(())
        })
        .unwrap();
    pick(&mut app);
    app
}

fn pick(app: &mut PhotocraftApp) {
    app.ui.tool = Tool::AdjustmentBrush;
    crate::paint_mouse::sync_tool_brush(app);
    app.sync_views();
}

/// The button the issue is about, turned on without the bar.
fn choose(app: &mut PhotocraftApp) {
    app.ui.tool_options.adjustment_brush_choose_object = true;
}

fn active(app: &PhotocraftApp) -> &photocraft_doc::Layer {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn mask_at(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    active(app).mask.as_ref().expect("a mask").surface.sample_channel(x, y, 0) * 255.0
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.walk().len()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// A press and release at `at` with `mods` held, the path a click takes.
fn click(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: at[0], y: at[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: at[0], y: at[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: at[0], y: at[1] }, mods);
    app.sync_views();
}

/// A press, a drag and a release: the path a stroke takes.
fn stroke(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, mods);
    app.sync_views();
}

/// Hovers at `at` until the finder settles.
fn hover(app: &mut PhotocraftApp, at: [f64; 2]) -> crate::object_finder::Update {
    let ctx = app.ctx().clone();
    let mut t = 100.0;
    loop {
        let u = crate::object_finder::update(app, Some(at), false, t, &ctx);
        if !u.busy || t > 130.0 {
            return u;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        t += 0.05;
    }
}

/// `hover` with `mods` held on the app's own context, as a real key press leaves them.
fn hover_holding(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) -> crate::object_finder::Update {
    let ctx = app.ctx().clone();
    ctx.input_mut(|i| i.modifiers = mods);
    let u = hover(app, at);
    ctx.input_mut(|i| i.modifiers = Modifiers::NONE);
    u
}

/// The pointer the canvas host was asked for at (100, 150) with `mods` held.
fn pointer(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>, mods: Modifiers) -> Option<Cursor> {
    crate::guide_cursor_tests::hover(h, 100.0, 150.0, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

/// A canvas harness on a 400 x 300 document with `tool`, the seam #6288's tests use.
fn stage(tool: Tool) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    crate::guide_cursor_tests::harness(tool)
}

// --- Shift: the same crosshair, the same tint, and a click exactly like a plain click ---------

#[test]
fn shift_click_applies_the_object_into_the_mask_and_turns_the_button_off() {
    let mut app = app();
    choose(&mut app);
    click(&mut app, [100.0, 80.0], Modifiers::NONE);
    assert!(matches!(active(&app).content, LayerContent::Adjustment(_)), "the plain click made the layer");
    choose(&mut app);
    let (n, past) = (layers(&app), steps(&app));
    click(&mut app, [100.0, 80.0], SHIFT);
    assert_eq!((layers(&app), steps(&app)), (n, past + 1), "no second layer, one state: {}", app.ui.status);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Adjustment Brush"), "one Adjustment Brush state into the active layer's mask");
    let row = [40, 100, 140].map(|x| mask_at(&app, x, 80));
    assert_eq!((row[0], row[1], row[2]), (0.0, 255.0, 255.0), "the object's own edge, not a brush dab: {row:?}");
    assert!(!app.ui.tool_options.adjustment_brush_choose_object, "the one-shot button turned itself off, as a plain click");
}

#[test]
fn shift_keeps_the_crosshair_and_the_hover_tint() {
    let mut h = stage(Tool::AdjustmentBrush);
    h.state_mut().ui.tool_options.adjustment_brush_choose_object = true;
    let plain = pointer(&mut h, Modifiers::NONE);
    assert!(plain.is_some(), "the toggle on gives the tool its pointer");
    assert_eq!(pointer(&mut h, SHIFT), plain, "⇧ shows the same crosshair, no + badge");
    let mut app = app();
    choose(&mut app);
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "the plain hover tints the object");
    assert!(hover_holding(&mut app, [100.0, 80.0], SHIFT).shown.is_some(), "and ⇧ keeps the same tint");
}

// --- Alt: the Eyedropper's pointer, no tint, and a sample into the foreground -----------------

#[test]
fn alt_shows_the_eyedropper_pointer_and_no_hover_tint() {
    let mut brush = stage(Tool::Brush);
    let eyedropper = pointer(&mut brush, ALT);
    assert!(eyedropper.is_some(), "the Brush's ⌥ stand-in names its pointer");
    let mut h = stage(Tool::AdjustmentBrush);
    h.state_mut().ui.tool_options.adjustment_brush_choose_object = true;
    assert_eq!(pointer(&mut h, ALT), eyedropper, "⌥ is the same Eyedropper as the Brush's");
    assert_ne!(pointer(&mut h, ALT), pointer(&mut h, Modifiers::NONE), "and not the crosshair");

    let mut app = app();
    choose(&mut app);
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "without ⌥ the object tints");
    assert!(hover_holding(&mut app, [100.0, 80.0], ALT).shown.is_none(), "⌥ shows no tint");
}

#[test]
fn alt_click_samples_the_composite_and_leaves_the_button_on() {
    let mut app = app();
    choose(&mut app);
    let want = crate::canvas::sampling::eyedropper_color(&mut app, [100.0, 80.0]).expect("the disc under the pointer");
    app.run("tools.setColors", json!({"foreground": "#222222"})).unwrap();
    let (n, past) = (layers(&app), steps(&app));
    click(&mut app, [100.0, 80.0], ALT);
    assert_eq!(app.session.tools.foreground, [want[0], want[1], want[2], 1.0], "the composite colour, not a stroke");
    assert_eq!((layers(&app), steps(&app)), (n, past), "no layer, no history state");
    assert!(app.ui.tool_options.adjustment_brush_choose_object, "and the button stays on");
    // The pointer comes back after ⌥ is released, so a second Alt+click samples again.
    click(&mut app, [6.0, 6.0], ALT);
    let blue = crate::canvas::sampling::eyedropper_color(&mut app, [6.0, 6.0]).expect("the blue square under the pointer");
    assert_eq!(app.session.tools.foreground, [blue[0], blue[1], blue[2], 1.0], "the second sample");
}

#[test]
fn alt_click_with_the_mask_targeted_samples_the_mask_value() {
    let mut app = app();
    choose(&mut app);
    click(&mut app, [100.0, 80.0], Modifiers::NONE);
    assert!(app.ui.mask_target, "applying an object targets its mask");
    assert_eq!((mask_at(&app, 100, 80), mask_at(&app, 6, 6)), (255.0, 0.0), "the object in the mask");
    choose(&mut app);
    let past = steps(&app);
    click(&mut app, [100.0, 80.0], ALT);
    assert_eq!(app.session.tools.foreground, [1.0, 1.0, 1.0, 1.0], "the mask's white under the pointer");
    click(&mut app, [6.0, 6.0], ALT);
    assert_eq!(app.session.tools.foreground, [0.0, 0.0, 0.0, 1.0], "and its black outside the object");
    assert_eq!(steps(&app), past, "neither sample costs a history state");
    assert!(app.ui.tool_options.adjustment_brush_choose_object, "and the button stays on");
    click(&mut app, [100.0, 80.0], ALT);
    click(&mut app, [-20.0, 80.0], ALT);
    assert_eq!(app.session.tools.foreground, [1.0, 1.0, 1.0, 1.0], "off the image the colour stays");
}

// --- Ctrl: the Move pointer and no tint --------------------------------------------------------

#[test]
fn ctrl_shows_the_move_pointer_and_no_hover_tint() {
    let mut brush = stage(Tool::Brush);
    let move_pointer = pointer(&mut brush, CTRL);
    assert!(move_pointer.is_some(), "the Brush hands a ⌃ press to Move and shows its pointer");
    let mut h = stage(Tool::AdjustmentBrush);
    h.state_mut().ui.tool_options.adjustment_brush_choose_object = true;
    assert_eq!(pointer(&mut h, CTRL), move_pointer, "⌃ is the Move stand-in's pointer here too");

    let mut app = app();
    choose(&mut app);
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "without ⌃ the object tints");
    assert!(hover_holding(&mut app, [100.0, 80.0], CTRL).shown.is_none(), "⌃ shows no tint");
}

// --- a tool switch ends the button, a new document does not ------------------------------------

#[test]
fn another_tool_and_back_turns_the_button_off() {
    let mut app = app();
    choose(&mut app);
    crate::tool_memory::select(&mut app, Tool::Move);
    pick(&mut app);
    assert!(!app.ui.tool_options.adjustment_brush_choose_object, "Move and back to the Adjustment Brush turns it off");
    choose(&mut app);
    crate::tool_memory::select(&mut app, Tool::Brush);
    assert!(!app.ui.tool_options.adjustment_brush_choose_object, "and switching away turns it off at once");
}

#[test]
fn a_new_document_and_its_opening_keep_the_button_on() {
    let mut app = app();
    choose(&mut app);
    app.run("file.new", json!({"width": 200, "height": 160})).unwrap();
    pick(&mut app);
    assert!(app.ui.tool_options.adjustment_brush_choose_object, "a new document is no tool switch");
    drop(app.session.close(0));
    app.sync_views();
    assert!(app.ui.tool_options.adjustment_brush_choose_object, "nor is closing one");
}

// --- the button off (#31615), and guards for what the issue does not measure --------------------

#[test]
fn with_the_button_off_an_alt_press_samples_and_paints_nothing() {
    // #31615: as with the Brush, on the image and on a targeted mask, by a click and by a drag.
    let mut app = app();
    let want = crate::canvas::sampling::eyedropper_color(&mut app, [100.0, 80.0]).expect("the disc under the pointer");
    let before = (layers(&app), steps(&app));
    click(&mut app, [100.0, 80.0], ALT);
    assert_eq!(app.session.tools.foreground, [want[0], want[1], want[2], 1.0], "the image's colour with no mask targeted");
    assert_eq!((layers(&app), steps(&app)), before, "and no layer, no history state");

    app.session.tools.brush.size = 20.0;
    stroke(&mut app, [10.0, 140.0], [60.0, 140.0], Modifiers::NONE);
    assert!(app.ui.mask_target, "a stroke targets the new layer's mask");
    assert_eq!((mask_at(&app, 40, 140), mask_at(&app, 40, 20)), (255.0, 0.0), "painted below, untouched above");
    let doc = app.session.active().unwrap().doc.clone();
    let past = steps(&app);
    for (at, value) in [([40.0, 20.0], 0.0), ([40.0, 140.0], 1.0)] {
        app.run("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
        click(&mut app, at, ALT);
        assert_eq!(app.session.tools.foreground, [value, value, value, 1.0], "the mask's value at {at:?}");
    }
    stroke(&mut app, [10.0, 20.0], [60.0, 20.0], ALT);
    assert!(*doc == *app.session.active().unwrap().doc, "no mask pixel changed");
    assert_eq!(steps(&app), past, "no history state");
}

#[test]
fn with_the_button_off_alt_shows_the_eyedropper_and_the_finder_stays_off() {
    let eyedropper = pointer(&mut stage(Tool::Brush), ALT);
    let mut h = stage(Tool::AdjustmentBrush);
    let tip = pointer(&mut h, Modifiers::NONE);
    assert_eq!(pointer(&mut h, ALT), eyedropper, "off: ⌥ is the same Eyedropper as the Brush's (#31615)");
    assert_ne!(tip, eyedropper, "in place of the brush tip");
    assert_eq!(pointer(&mut h, Modifiers::NONE), tip, "which comes back after ⌥");
    let mut app = app();
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_none(), "off: the finder does not run at all");
}

#[test]
fn ctrl_click_with_the_button_on_keeps_todays_handover() {
    // Not measured: a ⌃ press with the button on. It stays the Move stand-in's, so the button holds
    // and no object is applied.
    let mut app = app();
    choose(&mut app);
    let n = layers(&app);
    click(&mut app, [100.0, 80.0], CTRL);
    assert_eq!(layers(&app), n, "no object applied by a ⌃ press");
    assert!(app.ui.tool_options.adjustment_brush_choose_object, "and the button stays on");
}

#[test]
fn object_selection_keeps_its_tint_under_shift_and_alt() {
    // Neighbour guard: the shared finder hides the tint under ⌥ for the Adjustment Brush only;
    // Object Selection's ⇧ (add) and ⌥ (subtract) keep theirs.
    let mut app = app();
    app.ui.tool = Tool::ObjectSelection;
    app.ui.tool_options.object_finder = true;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "its finder still runs");
    assert!(hover_holding(&mut app, [100.0, 80.0], SHIFT).shown.is_some(), "and ⇧ keeps its tint");
    assert!(hover_holding(&mut app, [100.0, 80.0], ALT).shown.is_some(), "as does ⌥");
}
