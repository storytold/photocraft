//! #28494: In Block mode a change of Erase to History, by the checkbox or by Alt, forgets the previous Shift-click
//! endpoint.

use egui::accesskit::Role;
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::canvas::testing;
use crate::state::Tool;

// Click inside the named pixels, away from the even-sized Block tip's nearest-corner tie.
const START: [f64; 2] = [100.75, 300.75];
const END: [f64; 2] = [300.75, 300.75];
const ALT_SHIFT: Modifiers = Modifiers { alt: true, ..Modifiers::SHIFT };

/// What a click left at a pixel of the blue layer whose history source is red.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pixel {
    Untouched,
    Erased,
    Restored,
}
use Pixel::{Erased, Restored, Untouched};

fn document(mode: &str, erase_to_history: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let snapshot = app.run("history.newSnapshot", json!({"name": "Red"})).unwrap()["snapshot"].clone();
    app.run("history.setSource", json!({"snapshot": snapshot})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.ui.tool = Tool::Eraser;
    app.ui.tool_options.eraser_mode = mode.into();
    app.ui.tool_options.erase_to_history = erase_to_history;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": 16, "hardness": 1.0, "opacity": 1.0, "flow": 1.0, "smoothing": {"amount": 0}}})).unwrap();
    app.sync_views();
    testing::shown(&mut app);
    let scale = app.canvas_ppp();
    let view = &mut app.ui.views[0];
    view.zoom = scale;
    view.clear_pending();
    testing::shown(&mut app);
    assert_eq!(app.point_zoom(), 1.0, "one canvas point per image pixel");
    app
}

fn pixel(app: &PhotocraftApp, x: i32) -> Pixel {
    let st = app.session.active().unwrap();
    let [r, _, b, a] = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, 300);
    match (r > 0.5, b > 0.5, a > 0.5) {
        (_, _, false) => Erased,
        (true, false, true) => Restored,
        (false, true, true) => Untouched,
        _ => panic!("unexpected pixel at {x}: {:?}", [r, b, a]),
    }
}

/// Two marks, `first` and `second`, with nothing changed between them.
fn assert_marks(app: &PhotocraftApp, first: Pixel, second: Pixel, case: &str) {
    assert_eq!((pixel(app, 100), pixel(app, 300)), (first, second), "{case}: each click marks as set at its own press");
    assert!((110..=290).all(|x| pixel(app, x) == Untouched), "{case}: nothing between the marks");
}

/// One line of `kind` over both clicks.
fn assert_line(app: &PhotocraftApp, kind: Pixel, case: &str) {
    assert!((100..=300).all(|x| pixel(app, x) == kind), "{case}: one {kind:?} line");
}

fn kind(restores: bool) -> Pixel {
    if restores { Restored } else { Erased }
}

/// A click that leaves its modifiers held, as a key that stays down does; `testing::click` lets them go.
fn click_holding(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    testing::press(app, at, mods);
    testing::release(app, at, mods);
}

fn options_bar(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1800.0, 300.0)).with_step_dt(1.0 / 60.0).build_app(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// Clicks, turns the checkbox `toggles` times, then Shift-clicks.
fn toggled_between_clicks(mode: &str, before: bool, toggles: usize) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = options_bar(document(mode, before));
    testing::click(h.state_mut(), START, Modifiers::NONE);
    // The canvas frames drew no options bar: it takes a press once it is laid out again.
    h.run_steps(4);
    for _ in 0..toggles {
        h.get_by_role_and_label(Role::CheckBox, "Erase to History").click_accesskit();
        h.run_steps(3);
    }
    assert_eq!(h.state().ui.tool_options.erase_to_history, before ^ (toggles % 2 == 1));
    testing::click(h.state_mut(), END, Modifiers::SHIFT);
    h
}

#[test]
fn turning_the_checkbox_once_or_twice_starts_a_separate_block() {
    for before in [false, true] {
        for toggles in [1, 2] {
            let h = toggled_between_clicks("block", before, toggles);
            assert_marks(h.state(), kind(before), kind(before ^ (toggles == 1)), &format!("checkbox {before}, {toggles} toggles"));
        }
    }
}

#[test]
fn an_unchanged_option_keeps_the_line_also_after_zooming_in_and_back() {
    for option in [false, true] {
        for zoom in [false, true] {
            let mut app = document("block", option);
            testing::click(&mut app, START, Modifiers::NONE);
            if zoom {
                let shown = app.ui.views[0].zoom;
                for zoom in [shown * 2.0, shown] {
                    app.ui.views[0].zoom = zoom;
                    testing::shown(&mut app);
                }
            }
            testing::click(&mut app, END, Modifiers::SHIFT);
            assert_line(&app, kind(option), &format!("checkbox {option}, zoom {zoom}"));
        }
    }
}

#[test]
fn alt_pressed_and_released_between_the_clicks_starts_a_separate_block() {
    let mut app = document("block", false);
    testing::click(&mut app, START, Modifiers::NONE);
    testing::modifiers(&mut app, Modifiers::ALT);
    testing::modifiers(&mut app, Modifiers::NONE);
    testing::click(&mut app, END, Modifiers::SHIFT);
    assert_marks(&app, Erased, Erased, "Alt tapped");
}

fn alt_tap() -> [egui::Event; 2] {
    [egui::Event::ModifiersChanged(Modifiers::ALT), egui::Event::ModifiersChanged(Modifiers::NONE)]
}

fn button(app: &PhotocraftApp, at: [f64; 2], pressed: bool, modifiers: Modifiers) -> egui::Event {
    egui::Event::PointerButton { pos: testing::to_screen(app, at), button: egui::PointerButton::Primary, pressed, modifiers }
}

/// Alt goes down and up in one frame's batch of events: the frame's sampled Alt is as it was, the events are not.
#[test]
fn alt_tapped_inside_one_frame_starts_a_separate_block() {
    for option in [false, true] {
        let mut app = document("block", option);
        testing::click(&mut app, START, Modifiers::NONE);
        testing::raw_frame(&mut app, alt_tap().into());
        testing::click(&mut app, END, Modifiers::SHIFT);
        assert_marks(&app, kind(option), kind(option), &format!("checkbox {option}, Alt tapped inside one frame"));
    }
}

/// A slow frame's batch holds a press, an Alt tap and the release: the tap comes after the press, so it does not undo
/// that press's own line, but no later line starts from the stroke.
#[test]
fn alt_tapped_after_a_press_in_the_same_batch_counts_after_that_press() {
    let batch = |app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers| {
        testing::raw_frame(app, vec![egui::Event::PointerMoved(testing::to_screen(app, at))]);
        let [down, up] = alt_tap();
        let events = vec![egui::Event::ModifiersChanged(mods), button(app, at, true, mods), down, up, button(app, at, false, Modifiers::NONE)];
        testing::raw_frame(app, events);
        testing::shown(app);
    };
    let mut app = document("block", false);
    batch(&mut app, START, Modifiers::NONE);
    testing::click(&mut app, END, Modifiers::SHIFT);
    assert_marks(&app, Erased, Erased, "Alt tapped after the first press");

    let mut app = document("block", false);
    testing::click(&mut app, START, Modifiers::NONE);
    batch(&mut app, END, Modifiers::SHIFT);
    assert_line(&app, Erased, "Alt tapped after the Shift press");
}

#[test]
fn alt_held_for_only_one_of_the_clicks_starts_a_separate_block() {
    for option in [false, true] {
        let mut app = document("block", option);
        testing::click(&mut app, START, Modifiers::NONE);
        testing::click(&mut app, END, ALT_SHIFT);
        assert_marks(&app, kind(option), kind(!option), &format!("checkbox {option}, Alt at the second click"));
    }
    for (mods, second) in [(Modifiers::SHIFT, Erased), (ALT_SHIFT, Restored)] {
        let mut app = document("block", false);
        click_holding(&mut app, START, Modifiers::ALT);
        testing::modifiers(&mut app, Modifiers::NONE);
        testing::click(&mut app, END, mods);
        assert_marks(&app, Restored, second, &format!("Alt at the first click, then {mods:?}"));
    }
}

/// Alt goes up while the button is still down: the mark keeps the kind of its press, and no line starts from it.
#[test]
fn alt_released_before_the_button_starts_a_separate_block() {
    let mut app = document("block", false);
    testing::press(&mut app, START, Modifiers::ALT);
    testing::release(&mut app, START, Modifiers::NONE);
    testing::click(&mut app, END, Modifiers::SHIFT);
    assert_marks(&app, Restored, Erased, "Alt released first");
}

/// The option is back at its first value when the button goes up, but it did change after the press.
#[test]
fn alt_tapped_while_the_button_is_down_starts_a_separate_block() {
    let mut app = document("block", false);
    testing::press(&mut app, START, Modifiers::NONE);
    testing::modifiers(&mut app, Modifiers::ALT);
    testing::modifiers(&mut app, Modifiers::NONE);
    testing::release(&mut app, START, Modifiers::NONE);
    testing::click(&mut app, END, Modifiers::SHIFT);
    assert_marks(&app, Erased, Erased, "Alt tapped during the first click");
}

#[test]
fn alt_held_through_both_clicks_keeps_the_line() {
    for option in [false, true] {
        let mut app = document("block", option);
        click_holding(&mut app, START, Modifiers::ALT);
        click_holding(&mut app, END, ALT_SHIFT);
        assert_line(&app, kind(!option), &format!("checkbox {option}, Alt held"));
    }
}

/// ⌥ latched in the Modifier Keys panel is a held ⌥: kept on it keeps the line, a change of it is a change.
#[test]
fn alt_latched_in_the_modifier_keys_panel_counts_as_held() {
    let latch = |app: &mut PhotocraftApp, alt: bool| {
        app.ui.shell.latched = craft::keymap::Mods { alt, ..craft::keymap::Mods::NONE };
        testing::shown(app);
    };
    for option in [false, true] {
        let mut app = document("block", option);
        latch(&mut app, true);
        testing::click(&mut app, START, Modifiers::NONE);
        testing::shown(&mut app);
        testing::click(&mut app, END, Modifiers::SHIFT);
        assert_line(&app, kind(!option), &format!("checkbox {option}, Alt latched"));
    }
    let mut app = document("block", false);
    latch(&mut app, true);
    testing::click(&mut app, START, Modifiers::NONE);
    latch(&mut app, false);
    testing::click(&mut app, END, Modifiers::SHIFT);
    assert_marks(&app, Restored, Erased, "Alt unlatched between the clicks");
}

/// Not measured, so unchanged: the line has the second click's kind.
#[test]
fn brush_and_pencil_modes_still_draw_the_line_after_a_change() {
    for mode in ["brush", "pencil"] {
        let h = toggled_between_clicks(mode, false, 1);
        assert_line(h.state(), Restored, &format!("{mode}, checkbox"));

        let mut app = document(mode, false);
        testing::click(&mut app, START, Modifiers::NONE);
        testing::click(&mut app, END, ALT_SHIFT);
        assert_line(&app, Restored, &format!("{mode}, Alt"));
    }
}
