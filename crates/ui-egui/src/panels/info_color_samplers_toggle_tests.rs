use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::{Role, Toggled};
use egui::{Event, Modifiers, PointerButton, Pos2, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::sampler_rows;
use crate::canvas::testing::to_screen;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::{panel_docking, region_versions, registry};
use crate::{PhotocraftApp, Services};

const MENU_LABEL: &str = "Color Samplers";
const POINT: [f64; 2] = [25.5, 18.5];
type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Services::default())
}

fn add_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
}

fn add_sampler(app: &mut PhotocraftApp) {
    app.run("view.colorSamplers.add", json!({"x": POINT[0], "y": POINT[1]})).unwrap();
}

fn command(app: &PhotocraftApp) -> CommandRef {
    let info = registry::entry("info").unwrap();
    let rows = (info.rows)(app);
    let [PanelRow::Command(command)] = rows.as_slice() else { panic!("one Info command") };
    command.clone()
}

fn menu_state(app: &PhotocraftApp) -> CommandState {
    let info = registry::entry("info").unwrap();
    let command = command(app);
    (info.states)(app, info.id).iter().find(|(cmd, _)| cmd == &command).unwrap().1.clone()
}

fn fire(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let command = command(app);
    assert!(registry::run_fired(app, &ctx, &command));
}

#[test]
fn color_samplers_toggle_is_session_wide_and_requires_points_in_the_active_document() {
    let mut app = app();
    let state = |enabled, checked| CommandState::new().enabled(enabled).checked(checked);
    assert_eq!(menu_state(&app), state(false, true));
    fire(&mut app);
    add_document(&mut app);
    assert_eq!(menu_state(&app), state(false, true));

    add_sampler(&mut app);
    assert_eq!(menu_state(&app), state(true, true));
    assert_eq!(sampler_rows(&mut app).len(), 1);
    let info_version = region_versions::panel(&app, "info");
    let canvas_version = region_versions::canvas(&app);
    let active = app.session.active().unwrap();
    let (revision, history) = (active.revision, active.history.past_len());
    fire(&mut app);
    assert_ne!(region_versions::panel(&app, "info"), info_version, "the Info body is invalidated");
    assert_ne!(region_versions::canvas(&app), canvas_version, "the canvas body is invalidated");
    let active = app.session.active().unwrap();
    assert_eq!((active.revision, active.history.past_len()), (revision, history));
    assert_eq!(menu_state(&app), state(true, false));
    assert!(sampler_rows(&mut app).is_empty());
    assert_eq!(crate::analysis::sampler_at(&app, POINT), Some(0), "the sampler tools can still find the stored point");

    add_document(&mut app);
    assert_eq!(menu_state(&app), state(false, true), "empty documents show the disabled item checked");
    fire(&mut app);
    add_sampler(&mut app);
    assert_eq!(menu_state(&app), state(true, false));
    assert!(sampler_rows(&mut app).is_empty());
    fire(&mut app);
    assert_eq!(sampler_rows(&mut app).len(), 1);
    assert!(app.session.set_active(0));
    assert_eq!(menu_state(&app), state(true, true));
    assert_eq!(sampler_rows(&mut app).len(), 1);
}

fn click(h: &mut AppHarness, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

fn open_menu(h: &mut AppHarness) {
    let info = h.get_by_role_and_label(Role::TabPanel, "Info");
    let at = info.get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click(h, at);
}

fn sampler_mark(shape: &Shape, at: Pos2) -> bool {
    match shape {
        Shape::Circle(circle) => circle.center.distance(at) < 0.5 && circle.stroke.width > 0.0,
        Shape::Vec(shapes) => shapes.iter().any(|shape| sampler_mark(shape, at)),
        Shape::PaintChunk(shapes) => shapes.iter().any(|shape| sampler_mark(&shape.shape, at)),
        _ => false,
    }
}

fn shows_marker(h: &AppHarness) -> bool {
    shows_marker_at(h, POINT)
}

fn shows_marker_at(h: &AppHarness, point: [f64; 2]) -> bool {
    // The engine stores the pixel centre, but the shared ColorSamplers collection uses the pixel index to paint.
    let at = to_screen(h.state(), point.map(f64::floor));
    h.output().shapes.iter().any(|clipped| clipped.clip_rect.contains(at) && sampler_mark(&clipped.shape, at))
}

#[test]
fn the_info_flyout_hides_and_restores_the_readout_and_canvas_marker_without_history() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app();
    add_document(&mut app);
    add_sampler(&mut app);
    for panel in ["navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    let mut h = app_harness(app);

    assert!(shows_marker(&h));
    assert_eq!(sampler_rows(h.state_mut()).len(), 1);
    let stored = h.state_mut().run("view.colorSamplers.list", json!({})).unwrap();
    let active = h.state().session.active().unwrap();
    let (revision, history) = (active.revision, active.history.past_len());

    open_menu(&mut h);
    let row = h.get_by_role_and_label(Role::MenuItemCheckBox, MENU_LABEL);
    assert_eq!(row.accesskit_node().toggled(), Some(Toggled::True));
    assert!(!row.accesskit_node().is_disabled());
    let at = row.rect().center();
    click(&mut h, at);

    assert!(!shows_marker(&h));
    assert!(sampler_rows(h.state_mut()).is_empty());
    assert_eq!(h.state_mut().run("view.colorSamplers.list", json!({})).unwrap(), stored);
    let active = h.state().session.active().unwrap();
    assert_eq!((active.revision, active.history.past_len()), (revision, history));

    open_menu(&mut h);
    let row = h.get_by_role_and_label(Role::MenuItemCheckBox, MENU_LABEL);
    assert_eq!(row.accesskit_node().toggled(), Some(Toggled::False));
    let at = row.rect().center();
    click(&mut h, at);
    assert!(shows_marker(&h));
    assert_eq!(sampler_rows(h.state_mut()).len(), 1);

    h.state_mut().ui.view.extras = false;
    h.run_steps(4);
    assert!(!shows_marker(&h));
    assert_eq!(sampler_rows(h.state_mut()).len(), 1, "View > Extras only hides the canvas marker");
}

#[test]
fn a_color_sampler_click_while_hidden_shows_the_samplers_again() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app();
    add_document(&mut app);
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    app.ui.analysis.hide_color_samplers = true;
    app.ui.tool = crate::state::Tool::ColorSampler;
    let mut h = app_harness(app);

    let at = to_screen(h.state(), POINT);
    click(&mut h, at);

    assert_eq!(h.state().session.active().unwrap().color_samplers, vec![POINT]);
    assert!(!h.state().ui.analysis.hide_color_samplers, "a successful add shows Color Samplers again");
    assert!(shows_marker(&h));
    assert_eq!(sampler_rows(h.state_mut()).len(), 1);
}

/// #33281: with View › Extras off a placed sampler shows the marks again, in its document only and without the other
/// extras, until Extras is next turned off.
#[test]
fn a_color_sampler_click_with_extras_off_shows_only_the_markers() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app();
    add_document(&mut app);
    add_sampler(&mut app);
    add_document(&mut app);
    let earlier = [50.5, 40.5];
    app.run("view.colorSamplers.add", json!({"x": earlier[0], "y": earlier[1]})).unwrap();
    app.ui.tool = crate::state::Tool::ColorSampler;
    let mut h = app_harness(app);
    let extras = |h: &mut AppHarness| {
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "view.extras", json!({})).unwrap();
        h.run_steps(4);
    };
    extras(&mut h);
    assert!(!shows_marker_at(&h, earlier));

    let at = to_screen(h.state(), POINT);
    click(&mut h, at);
    assert_eq!(h.state().session.active().unwrap().color_samplers, vec![earlier, POINT]);
    assert!(shows_marker(&h) && shows_marker_at(&h, earlier), "the placed sampler and the earlier one show");
    assert!(!h.state().ui.view.extras, "Extras and what else it hides stay off");

    assert!(h.state_mut().session.set_active(0));
    h.run_steps(4);
    assert!(!shows_marker(&h), "the other document's marks stay hidden");
    assert!(h.state_mut().session.set_active(1));
    h.run_steps(4);
    assert!(shows_marker(&h));

    extras(&mut h);
    extras(&mut h);
    assert!(!shows_marker(&h), "the next Extras off hides them again");
}

#[test]
fn the_over_extras_marks_do_not_pass_to_a_later_opening_with_the_same_document_id() {
    let mut app = app();
    add_document(&mut app);
    app.ui.view.extras = false;
    add_sampler(&mut app);
    crate::analysis::canvas::reveal_samplers(&mut app);
    assert!(crate::analysis::canvas::sampler_marks_visible(&app));

    // A saved file keeps its document id, so closing and opening it again gives the same id.
    let doc = (*app.session.active().unwrap().doc).clone();
    let id = doc.id;
    app.run("file.close", json!({"save": false})).unwrap();
    assert!(app.session.documents().is_empty());
    app.session.add_document(doc, None);
    assert_eq!(app.session.active().unwrap().doc.id, id);
    assert!(!crate::analysis::canvas::sampler_marks_visible(&app));
}

#[test]
fn a_color_sampler_click_that_adds_nothing_keeps_the_samplers_hidden() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app();
    add_document(&mut app);
    for _ in 0..photocraft_engine::sampler_cmds::MAX_SAMPLERS {
        add_sampler(&mut app);
    }
    app.ui.analysis.hide_color_samplers = true;
    app.ui.tool = crate::state::Tool::ColorSampler;
    let mut h = app_harness(app);

    // Away from the stored points, so the press adds rather than drags.
    let at = to_screen(h.state(), [50.5, 40.5]);
    click(&mut h, at);

    assert_eq!(h.state().session.active().unwrap().color_samplers.len(), photocraft_engine::sampler_cmds::MAX_SAMPLERS);
    assert!(h.state().ui.analysis.hide_color_samplers, "the max-samplers refusal is not a successful add");
}
