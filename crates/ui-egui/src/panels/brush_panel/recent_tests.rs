//! Window › Recent Brushes: which brushes the lists hold, the star that pins one, and what a restart keeps.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    app
}

fn names(app: &PhotocraftApp) -> Vec<String> {
    app.session.tools.presets.iter().map(|preset| preset.name.clone()).collect()
}

/// Picks preset `name` as any route does, then runs the frame's note.
fn pick(app: &mut PhotocraftApp, name: &str) {
    app.run("tools.setBrush", json!({ "preset": name })).unwrap();
    let ctx = app.ctx().clone();
    note(app, &ctx);
}

fn lists(app: &PhotocraftApp) -> (Vec<String>, Vec<String>) {
    let prefs = app.session.prefs();
    (prefs.pinned_brushes.clone(), prefs.recent_brushes.clone())
}

#[test]
fn a_pinned_brush_keeps_its_place_and_leaves_the_recent_ones() {
    let mut app = app();
    let n = names(&app);
    for name in &n[..3] {
        pick(&mut app, name);
    }
    set_pinned(&mut app, &n[1], true);
    set_pinned(&mut app, &n[0], true);
    assert_eq!(lists(&app), (vec![n[1].clone(), n[0].clone()], vec![n[2].clone()]));
    for name in n.iter().skip(3).take(RECENT + 2) {
        pick(&mut app, name);
    }
    pick(&mut app, &n[0]);
    let (pinned, recent) = lists(&app);
    assert_eq!(pinned, [n[1].clone(), n[0].clone()], "other brushes and a pick of its own change nothing");
    assert_eq!(recent.len(), RECENT);
    assert!(!recent.contains(&n[0]) && !recent.contains(&n[2]), "no pinned brush and no old one: {recent:?}");
    set_pinned(&mut app, &n[1], false);
    let (pinned, recent) = lists(&app);
    assert_eq!((pinned, &recent[0], recent.len()), (vec![n[0].clone()], &n[1], RECENT), "unpinned, it is a recent one again");
}

#[test]
fn a_renamed_brush_stays_and_one_without_its_library_comes_back() {
    let mut app = app();
    let n = names(&app);
    pick(&mut app, &n[0]);
    pick(&mut app, &n[1]);
    set_pinned(&mut app, &n[0], true);
    app.run("brush.presets.rename", json!({"name": n[0], "newName": "My pinned"})).unwrap();
    app.run("brush.presets.rename", json!({"name": n[1], "newName": "My recent"})).unwrap();
    let ctx = app.ctx().clone();
    note(&mut app, &ctx);
    assert_eq!(lists(&app), (vec!["My pinned".to_owned()], vec!["My recent".to_owned()]));
    app.session.prefs.edit(|p| p.pinned_brushes.push("Not loaded".into()));
    pick(&mut app, &n[2]);
    assert!(lists(&app).0.contains(&"Not loaded".to_owned()), "kept until its library is there");
}

fn harness(size: egui::Vec2, app: impl FnOnce(&mut PhotocraftApp) + 'static) -> H {
    let builder = Harness::builder().with_size(size).with_max_steps(64).with_step_dt(1.0 / 60.0);
    let builder = if std::env::var_os("PHOTOCRAFT_RECENT_SNAPSHOT").is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
        let mut a = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        a.ui.tool = Tool::Brush;
        app(&mut a);
        a
    });
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.recentBrushes", json!({"show": true})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.window", json!({"panel": "recentBrushes", "native": false})).unwrap();
    h.run_steps(8);
    h
}

fn click(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    h.run_steps(2);
}

/// The star of the row of preset `name`.
fn star(h: &H, name: &str) -> Pos2 {
    let label = format!("Pin {name}");
    let star = h.query_all_by_role(Role::Button).chain(h.query_all_by_role(Role::CheckBox)).chain(h.query_all_by_role(Role::Switch));
    let found = star.into_iter().find(|n| n.accesskit_node().label().is_some_and(|l| l == label || l.starts_with(&format!("{label},"))));
    found.unwrap_or_else(|| panic!("{label} shows")).rect().center()
}

#[test]
fn the_star_pins_without_a_pick_and_a_click_on_a_row_picks_without_moving_it() {
    let mut h = harness(vec2(1440.0, 900.0), |app| {
        let n = names(app);
        for name in &n[..4] {
            pick(app, name);
        }
    });
    let n = names(h.state());
    let current = h.state().session.tools.current_preset.clone();
    let at = star(&h, &n[1]);
    click(&mut h, at);
    assert_eq!(lists(h.state()).0, [n[1].clone()], "the star pinned it");
    assert_eq!(h.state().session.tools.current_preset, current, "and picked nothing");

    let before = lists(h.state()).1;
    let row = star(&h, &n[0]) + vec2(60.0, 0.0);
    click(&mut h, row);
    assert_eq!(h.state().session.tools.current_preset.as_deref(), Some(n[0].as_str()), "the row picks its brush");
    assert_eq!(lists(h.state()).1, before, "the rows stay while the pointer is on the panel");
    h.event(Event::PointerGone);
    h.run_steps(3);
    assert_eq!(lists(h.state()).1[0], n[0], "then the brush goes to the front");

    if let Some(path) = std::env::var_os("PHOTOCRAFT_RECENT_SNAPSHOT") {
        h.run_steps(4);
        h.render().unwrap().save(path).unwrap();
    }
}

/// Tiles have no star, so there the row menu pins.
#[test]
fn the_menu_of_a_tile_pins_and_unpins() {
    let mut h = harness(vec2(1440.0, 900.0), |app| {
        let n = names(app);
        for name in &n[..2] {
            pick(app, name);
        }
        app.ui.recent_brushes_panel.view = PresetView::Grid;
    });
    let name = names(h.state())[0].clone();
    for (command, pinned) in [("Pin", vec![name.clone()]), ("Unpin", Vec::new())] {
        let tile = h.query_all_by(|n| n.role() != Role::Label && n.label().is_some_and(|l| l == name || l.starts_with(&format!("{name},")))).next();
        let at = tile.expect("the tile shows").rect().center();
        h.event(Event::PointerMoved(at));
        h.run_steps(2);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        h.run_steps(4);
        let entry = h.get_by_role_and_label(Role::MenuItem, command).rect().center();
        if let Some(path) = std::env::var_os("PHOTOCRAFT_RECENT_SNAPSHOT") {
            h.render().unwrap().save(std::path::Path::new(&path).with_file_name("recent-grid.png")).unwrap();
        }
        click(&mut h, entry);
        assert_eq!(lists(h.state()).0, pinned);
    }
}

#[test]
fn a_workspace_saved_before_the_panel_can_show_it() {
    let id = "recentBrushes";
    let mut old = serde_json::to_value(crate::panels::registry::default_workspace()).unwrap();
    // The built-in workspace holds the panel among its closed ones.
    let closed = old["hidden"].as_array_mut().unwrap();
    closed.retain(|panel| !panel.to_string().contains(id));
    let saved = json!({ "docking": old });
    assert!(!saved.to_string().contains(id), "the save knows no such panel: {saved}");
    let mut app = app();
    let workspace = crate::panel_docking::loaded(&app, &saved);
    Arc::make_mut(&mut app.ui.docking).replace(workspace);
    assert!(!crate::panel_docking::is_shown(&app, id), "it starts closed");
    assert!(crate::panel_docking::show_panel(&mut app, id, None).unwrap());
    assert!(crate::panel_docking::is_shown(&app, id));
}
