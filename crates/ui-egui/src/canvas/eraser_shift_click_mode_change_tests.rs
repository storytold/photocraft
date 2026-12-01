//! #18630: Changing Eraser mode forgets the previous Shift-click endpoint.

use egui::accesskit::Role;
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::brush_mode_menu::{self, Item};
use crate::canvas::testing;
use crate::state::Tool;

// Click inside the named pixels, away from the even-sized Block tip's nearest-corner tie.
const START: [f64; 2] = [100.75, 300.75];
const END: [f64; 2] = [300.75, 300.75];

fn document(mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 16, "hardness": 1.0}})).unwrap();
    app.session.tools.brush.smoothing.amount = 0.0;
    app.ui.tool = Tool::Eraser;
    app.ui.tool_options.eraser_mode = mode.into();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app
}

fn alpha(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3]
}

fn mode_dropdown(mode: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h =
        Harness::builder().with_size(vec2(1800.0, 300.0)).with_step_dt(1.0 / 60.0).build_app(|ui, app| crate::panels::options_bar(app, ui), document(mode));
    h.run_steps(4);
    h
}

fn choose_mode(h: &mut Harness<'_, Box<PhotocraftApp>>, label: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Mode").click();
    h.run_steps(2);
    h.get_by_label(label).click();
    h.run_steps(3);
}

#[test]
fn changing_eraser_mode_in_the_dropdown_starts_a_separate_mark() {
    let modes = [("brush", "Brush"), ("pencil", "Pencil"), ("block", "Block")];
    for (from, _) in modes {
        for (to, label) in modes.into_iter().filter(|(to, _)| *to != from) {
            let mut h = mode_dropdown(from);
            testing::click(h.state_mut(), START, Modifiers::NONE);
            assert!(alpha(h.state(), 100, 300) < 0.1, "{from} marks the first click");
            let history = h.state().session.active().unwrap().history.past_len();
            choose_mode(&mut h, label);
            assert_eq!(h.state().ui.tool_options.eraser_mode, to);
            assert_eq!(h.state().session.active().unwrap().history.past_len(), history);

            testing::click(h.state_mut(), END, Modifiers::SHIFT);
            assert!(alpha(h.state(), 300, 300) < 0.1, "{from} to {to} marks the second click");
            assert!((110..=290).all(|x| alpha(h.state(), x, 300) == 1.0), "{from} to {to} leaves the gap opaque");
            if to == "block" {
                for y in 292..=309 {
                    for x in 292..=309 {
                        let want = if (293..=308).contains(&x) && (293..=308).contains(&y) { 0.0 } else { 1.0 };
                        assert_eq!(alpha(h.state(), x, y), want, "the Block dab at ({x}, {y})");
                    }
                }
            }
        }
    }
}

#[test]
fn picking_the_current_eraser_mode_or_leaving_it_alone_keeps_the_line() {
    for pick_current_mode in [false, true] {
        let mut h = mode_dropdown("block");
        testing::click(h.state_mut(), START, Modifiers::NONE);
        if pick_current_mode {
            choose_mode(&mut h, "Block");
        }
        testing::click(h.state_mut(), END, Modifiers::SHIFT);
        assert!((93..=308).all(|x| alpha(h.state(), x, 300) == 0.0), "the same Block mode keeps the whole horizontal line");
        assert_eq!(alpha(h.state(), 200, 292), 1.0);
        assert_eq!(alpha(h.state(), 200, 309), 1.0);
    }
}

#[test]
fn choosing_a_different_eraser_mode_from_the_canvas_menu_also_forgets_the_endpoint() {
    let mut app = document("brush");
    testing::click(&mut app, START, Modifiers::NONE);
    testing::secondary_click(&mut app, START, Modifiers::SHIFT);
    assert!(app.ui.canvas_tool_menu.is_some(), "Shift-right-click opens the canvas menu");
    brush_mode_menu::choose(&mut app, Item::Eraser("block"));
    assert_eq!(app.ui.tool_options.eraser_mode, "block");
    testing::click(&mut app, END, Modifiers::SHIFT);
    assert_eq!(alpha(&app, 300, 300), 0.0);
    assert_eq!(alpha(&app, 200, 300), 1.0);
}
