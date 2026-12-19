//! #21965: in a window narrower than the Pen's bar, the Pen's hint wrapped onto several lines. The bar's line grew
//! taller than the shell's options slot, so the bar's controls (Home, the tool icon, the fields) were pushed down under
//! the document tabs and the hint ran up into the menu bar. The hint stays one line and every member of the bar lies
//! inside it.

use egui::accesskit::Role;
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole app in a window too narrow for the Pen's bar, a document open and `tool` active.
fn narrow_app_with(tool: Tool) -> H {
    app_with(tool, 1100.0)
}

/// The whole app in a window `width` wide, a document open and `tool` active.
fn app_with(tool: Tool, width: f32) -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    let mut h = Harness::builder().with_size(vec2(width, 800.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        app.ui.tool = tool;
        app
    });
    h.run_steps(8);
    h
}

/// The options bar's rect: the widest group named Options.
fn options_bar(h: &H) -> Rect {
    h.query_all_by_role(Role::Group)
        .filter(|node| node.accesskit_node().label().is_some_and(|label| label == "Options"))
        .map(|node| node.rect())
        .max_by(|a, b| a.width().total_cmp(&b.width()))
        .expect("the options bar")
}

/// The rect of the first node whose label starts with `start`.
fn labelled(h: &H, start: &str) -> Rect {
    h.query_all_by_label_contains(start).next().unwrap_or_else(|| panic!("no node labelled {start:?}")).rect()
}

#[test]
fn the_pen_hint_keeps_the_options_bar_one_line_in_a_narrow_window() {
    for (tool, start) in [(Tool::Pen, "Click: corner"), (Tool::FreeformPen, "Drag: draw freehand"), (Tool::CurvaturePen, "Click: smooth point")] {
        let h = narrow_app_with(tool);
        let bar = options_bar(&h);
        let home = labelled(&h, "Home");
        let hint = labelled(&h, start);
        assert!(hint.height() < bar.height(), "{tool:?}: the hint {hint:?} is taller than the options bar {bar:?}, so it wrapped");
        assert!(bar.contains_rect(home), "{tool:?}: the Home button {home:?} runs out of the options bar {bar:?}");
    }
}

/// A click at the document's centre: the Magnetic Lasso's first fastening point, which opens its outline.
fn open_outline(h: &mut H) {
    let pos = crate::canvas::testing::to_screen(h.state(), [32.0, 24.0]);
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

#[test]
fn the_lasso_hint_keeps_the_options_bar_one_line_in_a_narrow_window() {
    // Each width leaves the hint some room but not enough for one line; the Magnetic Lasso's bar is wider, and in a
    // narrower window its hint is scrolled out of the bar.
    for (tool, start, width) in [(Tool::Lasso, "Hold Alt while drawing", 900.0), (Tool::MagneticLasso, "Click the first point", 1300.0)] {
        let mut h = app_with(tool, width);
        if tool == Tool::MagneticLasso {
            open_outline(&mut h);
            assert!(h.state().canvas_tools.selection.outline_open(), "the click opens the Magnetic Lasso's outline");
        }
        let bar = options_bar(&h);
        let home = labelled(&h, "Home");
        let hint = labelled(&h, start);
        assert!(hint.height() < bar.height(), "{tool:?}: the hint {hint:?} is taller than the options bar {bar:?}, so it wrapped");
        assert!(bar.contains_rect(home), "{tool:?}: the Home button {home:?} runs out of the options bar {bar:?}");
    }
}
