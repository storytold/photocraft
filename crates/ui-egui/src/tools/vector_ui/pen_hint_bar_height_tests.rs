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
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    let mut h = Harness::builder().with_size(vec2(1100.0, 800.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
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
