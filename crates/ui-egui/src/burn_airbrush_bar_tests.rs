//! #12665: the Burn options bar's Airbrush toggle, and what a pointer held still does with it on.
//!
//! The toggle sits between Exposure and Angle, is off by default and off again after Reset Tool, and
//! it writes the Burn tool's own brush's Build-up, as Dodge's does (#12682). The reference
//! application's measured greys are not asserted here (the epic's Burn tone curves are not in
//! `main` yet); the engine's `burn_airbrush_tests` pin the limit the held build-up stops at.

use egui::accesskit::{Role, Toggled};
use egui::{Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

const AIRBRUSH: &str = "Enable airbrush-style build-up effects";

/// The options bar over a grey 128 document, with the Burn tool picked and its own brush swapped in.
fn bar() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120, "depth": 8})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.state_mut().ui.tool = Tool::Burn;
    h.run_steps(4);
    h
}

fn on(h: &H) -> bool {
    h.get_by_role_and_label(Role::Button, AIRBRUSH).accesskit_node().toggled() == Some(Toggled::True)
}

fn click_airbrush(h: &mut H) {
    h.get_by_role_and_label(Role::Button, AIRBRUSH).click();
    h.run_steps(2);
}

#[test]
fn the_burn_bar_shows_airbrush_between_exposure_and_angle_off_by_default() {
    let h = bar();
    let exposure = h.get_by_role_and_label(Role::SpinButton, "Exposure").rect();
    let button = h.get_by_role_and_label(Role::Button, AIRBRUSH);
    let angle = h.get_by_role_and_label(Role::SpinButton, "Angle").rect();
    assert!(exposure.right() <= button.rect().left() && button.rect().right() <= angle.left(), "Range, Exposure, Airbrush, Angle");
    assert!(!on(&h), "default off");
    assert!(!h.state().session.tools.brush.build_up, "and the tool's brush says so");
}

#[test]
fn the_toggle_is_burn_s_own_and_reset_tool_turns_it_off() {
    let mut h = bar();
    click_airbrush(&mut h);
    assert!(on(&h) && h.state().session.tools.brush.build_up, "the button reads on and Burn's brush holds it");
    // Every painting tool keeps its own brush: Dodge does not pick up Burn's Airbrush.
    h.state_mut().ui.tool = Tool::Dodge;
    h.run_steps(3);
    assert!(!on(&h) && !h.state().session.tools.brush.build_up, "Dodge's own brush did not take it");
    h.state_mut().ui.tool = Tool::Burn;
    h.run_steps(3);
    assert!(on(&h), "and Burn still has it");

    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "tool.reset", json!({})).unwrap();
    h.run_steps(3);
    assert!(!on(&h) && !h.state().session.tools.brush.build_up, "Reset Tool turns Airbrush off");
}

/// #33244: Dodge neither follows Burn's Range, Exposure and Protect Tones nor resets them.
#[test]
fn burn_and_dodge_keep_their_own_toning_options() {
    let mut h = bar();
    let pick = |h: &mut H, tool: Tool| {
        h.state_mut().ui.tool = tool;
        h.run_steps(3);
    };
    // Range, Exposure and Protect Tones as the bar shows them.
    let shown = |h: &H| {
        let protect = h.get_by_role_and_label(Role::CheckBox, "Protect Tones").accesskit_node().toggled() == Some(Toggled::True);
        let value = |role, label| h.get_by_role_and_label(role, label).accesskit_node().value();
        (value(Role::ComboBox, "Range"), value(Role::SpinButton, "Exposure"), protect)
    };
    pick(&mut h, Tool::Dodge);
    let dodge = shown(&h);
    pick(&mut h, Tool::Burn);
    h.get_by_role_and_label(Role::CheckBox, "Protect Tones").click();
    h.run_steps(2);
    h.state_mut().ui.tool_options.burn.exposure = 20.0;
    crate::brush_mode_menu::choose(h.state_mut(), crate::brush_mode_menu::Item::Range("highlights"));
    h.run_steps(3);
    let burn = shown(&h);
    assert!(burn.0 != dodge.0 && burn.1 != dodge.1 && !burn.2 && dodge.2, "{burn:?} {dodge:?}");
    pick(&mut h, Tool::Dodge);
    assert_eq!(shown(&h), dodge, "Dodge shows its own");
    crate::brush_mode_menu::choose(h.state_mut(), crate::brush_mode_menu::Item::Range("shadows"));
    h.run_steps(3);
    assert_ne!(shown(&h).0, dodge.0, "the menu sets Dodge's Range");
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "tool.reset", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(shown(&h), dodge, "Reset Tool restores Dodge");
    pick(&mut h, Tool::Burn);
    assert_eq!(shown(&h), burn, "and leaves Burn alone");
}

/// The canvas at 1:1 over a grey 128 document with the Burn tool, its brush a 40 px hard round with
/// Airbrush `build_up`, Exposure 10 %.
fn canvas(build_up: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120, "depth": 8})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    app.ui.tool = Tool::Burn;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": 40.0, "hardness": 1.0, "buildUp": build_up}})).unwrap();
    app.ui.tool_options.burn.exposure = 10.0;
    app.sync_views();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 600.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let ctx = ui.ctx().clone();
            if !ctx.fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [100.0, 60.0];
    v.clear_pending();
    h.run_steps(2);
    h
}

fn button(h: &mut H, p: Pos2, down: bool) {
    h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: down, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// The grey under the press after a pointer pressed at the document centre and held still for
/// `frames` frames before it was released.
fn held(h: &mut H, frames: usize) -> i32 {
    let p = crate::canvas::testing::to_screen(h.state(), [100.0, 60.0]);
    h.event(egui::Event::PointerMoved(p));
    h.run_steps(1);
    button(h, p, true);
    h.run_steps(frames);
    button(h, p, false);
    h.run_steps(3);
    let st = h.state().session.active().unwrap();
    let c = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(100, 60);
    (c[0] * 255.0).round() as i32
}

#[test]
fn a_held_burn_darkens_with_airbrush_on_and_not_with_it_off() {
    let on: Vec<i32> = [0usize, 12, 36].map(|frames| held(&mut canvas(true), frames)).to_vec();
    assert!(on[0] < 128, "the press itself burns: {on:?}");
    assert!(on[1] < on[0] && on[2] < on[1], "held longer darkens more: {on:?}");
    let off: Vec<i32> = [0usize, 36].map(|frames| held(&mut canvas(false), frames)).to_vec();
    assert_eq!(off[0], off[1], "off: a held pointer adds nothing after the first dab: {off:?}");
}

#[test]
fn a_held_burn_is_one_history_state_taken_from_its_preview() {
    for build_up in [true, false] {
        let mut h = canvas(build_up);
        let before = h.state().session.active().unwrap().history.past_len();
        let _ = held(&mut h, 20);
        let app = h.state();
        assert_eq!(app.session.active().unwrap().history.past_len(), before + 1, "one Burn Tool state, Airbrush {build_up}");
        assert_eq!(app.session.journal.iter().next_back().unwrap().0, "paint.burn", "Airbrush {build_up}");
        assert!(app.retouch_from_live, "the commit took the preview's pixels, Airbrush {build_up}");
    }
}
