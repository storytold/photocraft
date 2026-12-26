//! #17669: Switching to another tool and back forgets the last point, so the Eraser's ⇧-click marks
//! only its own square instead of a line from the click before the switch.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

// Click inside the named pixels, away from the even-sized Block tip's nearest-corner tie.
const FIRST: [f64; 2] = [100.75, 300.75];
const SECOND: [f64; 2] = [200.75, 300.75];
const START: [f64; 2] = [100.75, 100.75];
const END: [f64; 2] = [200.75, 100.75];

fn document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 16, "hardness": 1.0}})).unwrap();
    app.session.tools.brush.smoothing.amount = 0.0;
    crate::tool_memory::select(&mut app, Tool::Eraser);
    app.ui.tool_options.eraser_mode = "block".into();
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

fn alpha(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3]
}

#[test]
fn tool_switch_then_shift_click_erases_a_separate_square() {
    let mut app = document();
    testing::click(&mut app, START, Modifiers::NONE);
    assert!(alpha(&app, 100, 100) < 0.1, "first click erases its square");
    assert!((120..=180).all(|x| alpha(&app, x, 100) == 1.0), "gap stays opaque after the first click");

    crate::tool_memory::select(&mut app, Tool::Brush);
    crate::tool_memory::select(&mut app, Tool::Eraser);
    assert!(app.last_stroke_end.is_none(), "a tool switch forgets the Shift-click anchor");

    testing::click(&mut app, END, Modifiers::SHIFT);
    assert!(alpha(&app, 200, 100) < 0.1, "Shift-click after a tool switch erases its own square");
    assert!((120..=180).all(|x| alpha(&app, x, 100) == 1.0), "no connecting line between the squares");
}

#[test]
fn shift_click_without_a_tool_switch_still_draws_the_line() {
    let mut app = document();
    testing::click(&mut app, START, Modifiers::NONE);
    testing::click(&mut app, END, Modifiers::SHIFT);
    assert!(alpha(&app, 100, 100) < 0.1);
    assert!(alpha(&app, 200, 100) < 0.1);
    assert!((110..=190).any(|x| alpha(&app, x, 100) < 0.1), "the connecting line is erased");
}

#[test]
fn first_shift_click_on_a_fresh_document_erases_only_the_square() {
    let mut app = document();
    testing::click(&mut app, END, Modifiers::SHIFT);
    assert!(alpha(&app, 200, 100) < 0.1, "the Shift-click square is erased");
    assert!((100..=180).all(|x| alpha(&app, x, 100) == 1.0), "nothing before the square is erased");
}

/// Presses a tool's letter key the way the shortcut runtime fires it.
fn press_tool_letter(app: &mut PhotocraftApp, tool: Tool) {
    use craft::ui::runtime::commands::{CommandRef, FirePhase, FireSource, Fired};
    let ctx = app.ctx().clone();
    let command = CommandRef::new(crate::tool_shortcuts::id(tool));
    crate::shortcut_dispatch::run_fired(app, &ctx, &[Fired::new(command, FireSource::Key, FirePhase::Press, 0.0)]);
    assert_eq!(app.ui.tool, tool, "the letter picked the tool");
}

#[test]
fn tool_letter_switch_then_shift_click_erases_a_separate_square() {
    let mut app = document();
    testing::click(&mut app, START, Modifiers::NONE);
    assert!(alpha(&app, 100, 100) < 0.1, "first click erases its square");

    press_tool_letter(&mut app, Tool::Brush);
    press_tool_letter(&mut app, Tool::Eraser);
    assert!(app.last_stroke_end.is_none(), "a tool letter forgets the Shift-click anchor");

    testing::click(&mut app, END, Modifiers::SHIFT);
    assert!(alpha(&app, 200, 100) < 0.1, "Shift-click after a tool letter erases its own square");
    assert!((120..=180).all(|x| alpha(&app, x, 100) == 1.0), "no connecting line between the squares");
}

/// The columns of row 300 the Eraser cleared within `xs`.
fn erased(app: &PhotocraftApp, xs: std::ops::RangeInclusive<i32>) -> Vec<i32> {
    xs.filter(|&x| alpha(app, x, 300) == 0.0).collect()
}

/// The Brush and then the Eraser again, through the toolbar's and menus' route.
fn toolbar_round_trip(app: &mut PhotocraftApp) {
    crate::tool_memory::select(app, Tool::Brush);
    crate::tool_memory::select(app, Tool::Eraser);
}

/// The Brush and then the Eraser again, by tapping their letters.
fn letter_round_trip(app: &mut PhotocraftApp) {
    testing::key(app, egui::Key::B, Modifiers::NONE);
    assert_eq!(app.ui.tool, Tool::Brush);
    testing::key(app, egui::Key::E, Modifiers::NONE);
    assert_eq!(app.ui.tool, Tool::Eraser);
    assert!(app.ui.spring.is_none(), "a tap is a switch that stands");
}

/// A way to switch to the Brush and back to the Eraser.
type RoundTrip = fn(&mut PhotocraftApp);

#[test]
fn a_shift_click_after_switching_tools_and_back_erases_a_separate_square() {
    let routes: [(&str, RoundTrip); 2] = [("letters", letter_round_trip), ("toolbar", toolbar_round_trip)];
    for (route, round_trip) in routes {
        let mut app = document();
        testing::click(&mut app, FIRST, Modifiers::NONE);
        round_trip(&mut app);
        testing::click(&mut app, SECOND, Modifiers::SHIFT);
        let first = erased(&app, 80..=120);
        let second = erased(&app, 180..=220);
        assert!(first.contains(&100) && second.contains(&200), "{route}: both clicks erase");
        assert_eq!(second.len(), first.len(), "{route}: the second mark is a square as wide as the first");
        let gap = first[first.len() - 1] + 1..=second[0] - 1;
        assert!(erased(&app, gap.clone()).is_empty(), "{route}: nothing erased between the squares ({gap:?})");
    }
}

#[test]
fn a_shift_click_without_a_tool_switch_still_draws_the_line() {
    for reselect_eraser in [false, true] {
        let mut app = document();
        testing::click(&mut app, FIRST, Modifiers::NONE);
        if reselect_eraser {
            // Choosing the tool that is already current is no switch.
            crate::tool_memory::select(&mut app, Tool::Eraser);
        }
        testing::click(&mut app, SECOND, Modifiers::SHIFT);
        assert!((109..=192).all(|x| alpha(&app, x, 300) == 0.0), "the line joins the clicks (reselect: {reselect_eraser})");
    }
}

#[test]
fn the_first_shift_click_on_a_fresh_document_erases_only_its_square() {
    let mut app = document();
    testing::click(&mut app, SECOND, Modifiers::SHIFT);
    let square = erased(&app, 0..=799);
    assert!(square.contains(&200), "the click erases");
    assert!(square.iter().all(|x| (185..=215).contains(x)), "only around the click: {square:?}");
}
