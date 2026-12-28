//! The options bar's grip floats the bar, the band under the menu bar docks it again, and each workspace keeps where it
//! is (#19792).

use craft::ui::shell::OptionsBarPlace;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;
use crate::theme::AppTheme;

const GRIP: &str = "Move bar";

fn app(document: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    if document {
        app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
        app.ui.tool = Tool::Move;
    }
    app
}

fn run(h: &mut Harness<'static, Box<PhotocraftApp>>, id: &str, params: Value) -> Result<Value, String> {
    let ctx = h.ctx.clone();
    let out = crate::menus::invoke(h.state_mut(), &ctx, id, params);
    h.run_steps(4);
    out
}

fn place(h: &Harness<'static, Box<PhotocraftApp>>) -> OptionsBarPlace {
    h.state().workspaces.options_place
}

/// The options bar's grip: the one inside the bar's region (a task bar has a grip of the same name).
fn grip(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<Rect> {
    let bar = h.query_all_by_role_and_label(Role::Group, "Options").next()?.rect();
    h.query_all_by_role_and_label(Role::Button, GRIP).map(|node| node.rect()).find(|grip| bar.contains_rect(*grip))
}

/// The options bar's shell region: the docked slot or the floating bar's layer.
fn options(h: &Harness<'static, Box<PhotocraftApp>>) -> Rect {
    h.query_all_by_role_and_label(Role::Group, "Options").next().expect("the shell options region").rect()
}

/// The document area: the shell's body, the largest region of that name.
fn body(h: &Harness<'static, Box<PhotocraftApp>>) -> Rect {
    h.query_all_by_label("Document").map(|node| node.rect()).max_by(|a, b| a.area().total_cmp(&b.area())).expect("the document area")
}

/// Presses the grip, drags it past the slop and on to `to`, and releases there.
fn drag_grip(h: &mut Harness<'static, Box<PhotocraftApp>>, to: Pos2) {
    let from = grip(h).expect("the grip shows").center();
    drag_from(h, from, to);
}

fn drag_from(h: &mut Harness<'static, Box<PhotocraftApp>>, from: Pos2, to: Pos2) {
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(button(from, true));
    h.run_steps(1);
    h.event(Event::PointerMoved(from + vec2(0.0, 24.0)));
    h.run_steps(2);
    for step in 1..=4 {
        h.event(Event::PointerMoved((from + vec2(0.0, 24.0)).lerp(to, step as f32 / 4.0)));
        h.run_steps(2);
    }
    h.event(button(to, false));
    h.run_steps(6);
}

#[test]
fn a_grip_drag_floats_the_bar_and_only_the_band_under_the_menu_bar_docks_it() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app(true));
    let docked = options(&h);
    let docked_body = body(&h);
    let docked_grip = grip(&h).expect("the docked bar starts with its grip");
    assert!(docked_grip.right() <= docked.left() + docked.width() / 4.0, "the grip sits at the bar's left end");
    assert!(docked.bottom() <= docked_body.top() + 0.5, "docked, the bar is above the document area");

    // A release in the bottom band floats the bar: without the bottom dock only the top band docks it.
    let to = Pos2::new(docked_body.center().x, docked_body.bottom() - 4.0);
    drag_grip(&mut h, to);
    let floating = place(&h);
    assert!(floating.floating && !floating.bottom, "a release in the bottom band floats the bar");
    assert!(body(&h).top() < docked_body.top(), "the band under the menu bar closes: the document area moves up");
    let floated = grip(&h).expect("the floating bar keeps its grip");
    // #32017: the bar landed its own height above the pointer.
    assert!(floated.y_range().contains(to.y), "the grip is at the height it was released: {floated:?}, {to:?}");

    // Half a bar below the menu bar it still floats (#31319).
    drag_grip(&mut h, Pos2::new(docked.center().x, docked.center().y));
    let floating = place(&h);
    assert!(floating.floating, "only the edge under the menu bar docks the bar");

    // A release in the band under the menu bar docks it again.
    drag_grip(&mut h, Pos2::new(docked.center().x, docked.top() + docked.height() / 4.0));
    assert!(!place(&h).floating, "the band under the menu bar docks the bar");
    assert!(options(&h).bottom() <= body(&h).top() + 0.5, "docked again, the bar is above the document area");
    assert_eq!(place(&h).at, floating.at, "docking keeps the floating place for the next float");
}

#[test]
fn lock_workspace_keeps_a_docked_bar_docked_but_a_floating_bar_still_moves_and_docks() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app(true));
    run(&mut h, "workspace.lock", json!({})).unwrap();
    assert!(h.state().workspaces.set.locked);
    let node_disabled = |h: &Harness<'static, Box<PhotocraftApp>>| {
        let at = grip(h).expect("the options bar's grip");
        h.query_all_by_role_and_label(Role::Button, GRIP).find(|node| node.rect() == at).expect("the grip's node").accesskit_node().is_disabled()
    };
    assert!(node_disabled(&h), "the docked bar's grip is disabled under the lock");

    let middle = body(&h).center();
    drag_grip(&mut h, middle);
    assert!(!place(&h).floating, "a grip drag under the lock leaves the bar docked");
    assert!(run(&mut h, "window.optionsBar.float", json!({"x": 200, "y": 150})).is_err(), "the float command is refused under the lock");
    assert!(!place(&h).floating);

    run(&mut h, "workspace.lock", json!({})).unwrap();
    run(&mut h, "window.optionsBar.float", json!({"x": 200, "y": 150})).unwrap();
    run(&mut h, "workspace.lock", json!({})).unwrap();
    assert!(h.state().workspaces.set.locked && place(&h).floating);
    assert!(!node_disabled(&h), "a floating bar's grip still takes a drag under the lock");

    let before = grip(&h).expect("the floating bar's grip");
    let moved = run(&mut h, "window.optionsBar.float", json!({"x": 260, "y": 220})).expect("a floating bar moves under the lock");
    assert_eq!(moved["floating"], json!(true));
    let after = grip(&h).expect("the floating bar's grip");
    assert!(after.left() > before.left() && after.top() > before.top(), "the bar moved right and down");

    let to = Pos2::new(body(&h).center().x, body(&h).top() + 4.0);
    drag_grip(&mut h, to);
    assert!(!place(&h).floating, "the band under the menu bar docks a floating bar under the lock");
    run(&mut h, "workspace.lock", json!({})).unwrap();
    run(&mut h, "window.optionsBar.float", json!({})).unwrap();
    run(&mut h, "workspace.lock", json!({})).unwrap();
    run(&mut h, "window.optionsBar.dock", json!({})).expect("the dock command works under the lock");
    assert!(!place(&h).floating);
}

#[test]
fn reset_workspace_docks_a_floating_bar() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app(true));
    let docked = options(&h);
    run(&mut h, "window.optionsBar.float", json!({"x": 300, "y": 200})).unwrap();
    assert!(place(&h).floating);
    run(&mut h, "workspace.reset", json!({})).unwrap();
    assert!(!place(&h).floating, "Reset Workspace docks the bar");
    let after = options(&h);
    assert!((after.top() - docked.top()).abs() < 0.5 && after.width() >= docked.width() - 0.5, "the bar is back in its band");
}

#[test]
fn each_workspace_keeps_its_place_across_restarts_and_inspect_reports_it() {
    let (mut app, ctx) = {
        let app = app(true);
        let ctx = app.ctx().clone();
        (app, ctx)
    };
    let invoke = |app: &mut PhotocraftApp, id: &str, params: Value| crate::menus::invoke(app, &ctx, id, params);
    let floated = invoke(&mut app, "window.optionsBar.float", json!({"x": 320, "y": 240})).unwrap();
    assert_eq!(floated, json!({"floating": true, "at": [320.0, 240.0]}));
    let bar = crate::control::inspect(&app, &ctx)["optionsBar"].clone();
    assert_eq!((bar["floating"].clone(), bar["at"].clone(), bar["gripEnabled"].clone()), (json!(true), json!([320.0, 240.0]), json!(true)));

    invoke(&mut app, "window.workspace.painting", json!({})).unwrap();
    assert!(!app.workspaces.options_place.floating, "another workspace has its own docked bar");
    invoke(&mut app, "window.workspace.essentials", json!({})).unwrap();
    let back = app.workspaces.options_place;
    assert!(back.floating && back.at == Some([320.0, 240.0]), "back in the first workspace the bar floats where it was");

    // A tool change keeps the place.
    app.ui.tool = Tool::Brush;
    assert_eq!(app.workspaces.options_place, back);

    // A restart reads the place back from the preferences.
    let prefs = app.session.prefs().clone();
    let mut restarted = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    restarted.session.prefs.edit(|p| *p = prefs);
    crate::workspace_ui::load(&mut restarted);
    assert_eq!(restarted.workspaces.options_place, back, "the place lasts across restarts");

    for bad in [json!({"x": "left", "y": 2}), json!({"x": 4})] {
        assert!(invoke(&mut app, "window.optionsBar.float", bad).is_err());
    }
    assert_eq!(app.workspaces.options_place, back, "a refused float leaves the bar");
}

#[test]
fn a_floating_bar_shows_over_home_and_comes_back_where_it_was() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app(false));
    assert!(h.state_mut().home_screen_up(), "no document open: the Home screen shows");
    assert!(grip(&h).is_none(), "Home hides the docked bar");

    run(&mut h, "window.optionsBar.float", json!({"x": 240, "y": 180})).unwrap();
    let shown = grip(&h).expect("a floating bar stays over the Home screen");

    // Window › Options hides the floating bar and brings it back at the same place.
    run(&mut h, "window.panel.options", json!({})).unwrap();
    assert!(!h.state().ui.panels.options_bar && grip(&h).is_none(), "Window › Options hides the floating bar");
    run(&mut h, "window.panel.options", json!({})).unwrap();
    assert!(h.state().ui.panels.options_bar);
    let again = grip(&h).expect("the floating bar is back");
    assert!((again.min - shown.min).length() < 0.5, "at the same place");
}

#[test]
fn floating_options_keep_their_fixed_width_and_a_reachable_grip() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app(true));
    run(&mut h, "window.optionsBar.float", json!({"x": 200, "y": 150})).unwrap();
    let floating = options(&h);
    let floating_height = floating.height();
    assert!((floating.width() - floating_height * (1100.0 / 34.0)).abs() < 4.0, "the SDK uses the fixed width at the options height");
    assert!(grip(&h).is_some(), "the floating bar has a grip");

    // A saved corner beyond the right edge still leaves the drag strip reachable.
    run(&mut h, "window.optionsBar.float", json!({"x": 10000, "y": 150})).unwrap();
    // The accessible region can be clipped at the window edge. Check the visible grip there.
    let visible_grip = grip(&h).expect("the grip remains reachable at the window edge");
    assert!(visible_grip.intersect(h.ctx.content_rect()).is_positive(), "the grip intersects the window");
    let before = place(&h).at;
    let from = visible_grip.intersect(h.ctx.content_rect()).center();
    drag_from(&mut h, from, Pos2::new(200.0, 80.0));
    assert!(place(&h).floating, "the bar remains floating");
    assert_ne!(place(&h).at, before, "the grip moved the partially visible bar");
    run(&mut h, "window.optionsBar.float", json!({"x": 200, "y": 150})).unwrap();
    let returned = options(&h);
    assert!((returned.width() - returned.height() * (1100.0 / 34.0)).abs() < 4.0, "the returned bar uses the fixed width");
}

/// The rects of the controls inside the options bar's region, by role.
fn bar_controls(h: &Harness<'static, Box<PhotocraftApp>>, role: Role) -> Vec<Rect> {
    let bar = options(h);
    h.query_all_by_role(role).map(|node| node.rect()).filter(|rect| bar.intersects(*rect)).collect()
}

/// The app with a document and `tool` in `theme`.
fn themed(theme: AppTheme, tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        app.ui.theme = theme;
        app.ui.tool = tool;
        app
    });
    h.run_steps(8);
    h
}

/// Floats the bar and checks that its dropdowns and grip lie whole inside it, at their docked height and on its middle
/// as docked (#26186).
fn floats_whole(mut h: Harness<'static, Box<PhotocraftApp>>, case: &str) {
    let docked_bar = options(&h);
    let docked = bar_controls(&h, Role::ComboBox);
    assert!(!docked.is_empty(), "{case}: the docked bar has a dropdown");

    run(&mut h, "window.optionsBar.float", json!({"x": 200, "y": 150})).unwrap();
    let bar = options(&h);
    assert!(bar.top() > docked_bar.bottom(), "{case}: the bar floats");
    let floating = bar_controls(&h, Role::ComboBox);
    assert_eq!(floating.len(), docked.len(), "{case}: the floating bar shows the docked bar's dropdowns");
    for (float, dock) in floating.iter().zip(&docked) {
        assert!((float.height() - dock.height()).abs() < 0.5, "{case}: a dropdown keeps its docked height ({float:?} vs {dock:?})");
        assert!(float.top() >= bar.top() - 0.5 && float.bottom() <= bar.bottom() + 0.5, "{case}: a dropdown lies inside the bar");
        let (offset, docked_offset) = (float.center().y - bar.center().y, dock.center().y - docked_bar.center().y);
        assert!((offset - docked_offset).abs() < 1.0, "{case}: a dropdown sits on the bar's middle as docked");
    }
    let grip = grip(&h).expect("the floating bar keeps its grip");
    assert!(grip.top() >= bar.top() - 0.5 && grip.bottom() <= bar.bottom() + 0.5, "{case}: the grip lies inside the bar");
}

#[test]
fn a_floating_bar_shows_its_controls_whole_on_its_middle_as_docked() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for tool in [Tool::Brush, Tool::Eraser, Tool::RectMarquee, Tool::Move] {
        floats_whole(themed(AppTheme::pro(), tool), &format!("{tool:?}"));
    }
    for theme in AppTheme::all() {
        let case = format!("{:?}", theme.id());
        floats_whole(themed(theme, Tool::Brush), &case);
    }
}
