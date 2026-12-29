//! Window › Recent Brushes: which brushes the lists hold, the star that pins one, and what a restart keeps.

use craft::settings::testing::MemoryFiles;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::preset_store::{MemBackend, open};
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
    frame(app);
}

/// What a frame does with the lists, as `app/frame.rs` calls it.
fn frame(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::brush_picker::note_recent(app);
    note(app, &ctx);
}

fn label(brush: &BrushRef) -> String {
    if brush.occurrence == 0 { brush.name.clone() } else { format!("{}#{}", brush.name, brush.occurrence) }
}

/// The pinned and the recent brushes; a later one of a name as `name#occurrence`.
fn lists(app: &PhotocraftApp) -> (Vec<String>, Vec<String>) {
    let prefs = app.session.prefs();
    (prefs.pinned_brushes.iter().map(label).collect(), prefs.recent_brushes.iter().map(label).collect())
}

fn pin(app: &mut PhotocraftApp, name: &str, on: bool) {
    set_pinned(app, &BrushKey::preset(name, 0), on);
}

/// The keys the panel shows, its heads left out.
fn shown(app: &PhotocraftApp) -> Vec<BrushKey> {
    let prefs = app.session.prefs();
    let keys = |brushes: &[BrushRef]| brushes.iter().map(key_of).collect::<Vec<_>>();
    let (pinned, recent) = (keys(&prefs.pinned_brushes), keys(&prefs.recent_brushes));
    let lists = Lists { presets: &app.session.tools.presets, pinned: &pinned, recent: &recent, parts: BrushCardParts::ALL };
    let ctx = app.ctx();
    let mut out = Vec::new();
    ctx.run_ui(Default::default(), |ui| out = rows(&lists, &Env::of(ui))).textures_delta.clear();
    out.into_iter().map(|row| row.key).filter(|key| key.preset_name().is_some()).collect()
}

/// Gives the last two presets the name `Dup`.
fn twins(app: &mut PhotocraftApp) {
    let presets = Arc::make_mut(&mut *app.session.tools.presets);
    let len = presets.len();
    for preset in &mut presets[len - 2..] {
        preset.name = "Dup".into();
        preset.builtin = false;
    }
    app.session.tools.presets_rev += 1;
    frame(app);
}

#[test]
fn a_pinned_brush_keeps_its_place_and_leaves_the_recent_ones() {
    let mut app = app();
    let n = names(&app);
    for name in &n[..3] {
        pick(&mut app, name);
    }
    pin(&mut app, &n[1], true);
    pin(&mut app, &n[0], true);
    assert_eq!(lists(&app), (vec![n[1].clone(), n[0].clone()], vec![n[2].clone()]));
    for name in n.iter().skip(3).take(RECENT + 2) {
        pick(&mut app, name);
    }
    pick(&mut app, &n[0]);
    let (pinned, recent) = lists(&app);
    assert_eq!(pinned, [n[1].clone(), n[0].clone()], "other brushes and a pick of its own change nothing");
    assert_eq!(recent.len(), RECENT);
    assert!(!recent.contains(&n[0]) && !recent.contains(&n[2]), "no pinned brush and no old one: {recent:?}");
    pin(&mut app, &n[1], false);
    let (pinned, recent) = lists(&app);
    assert_eq!((pinned, &recent[0], recent.len()), (vec![n[0].clone()], &n[1], RECENT), "unpinned, it is a recent one again");
}

#[test]
fn a_renamed_brush_stays_and_one_without_its_library_comes_back() {
    let mut app = app();
    let n = names(&app);
    pick(&mut app, &n[0]);
    pick(&mut app, &n[1]);
    pin(&mut app, &n[0], true);
    app.run("brush.presets.rename", json!({"name": n[0], "newName": "My pinned"})).unwrap();
    app.run("brush.presets.rename", json!({"name": n[1], "newName": "My recent"})).unwrap();
    frame(&mut app);
    assert_eq!(lists(&app), (vec!["My pinned".to_owned()], vec!["My recent".to_owned()]));
    let away = BrushKey::Preset("Not loaded".into());
    app.session.prefs.edit(|p| p.pinned_brushes.extend(stored(&away)));
    pick(&mut app, &n[2]);
    assert!(lists(&app).0.contains(&"Not loaded".to_owned()), "kept until its library is there");
    assert!(!shown(&app).contains(&away));
    let mut preset = app.session.tools.presets[3].clone();
    preset.name = "Not loaded".into();
    Arc::make_mut(&mut *app.session.tools.presets).push(preset);
    frame(&mut app);
    assert!(shown(&app).contains(&away), "and shown again then");
}

#[test]
fn brushes_that_share_a_name_are_kept_apart() {
    let mut app = app();
    twins(&mut app);
    for nth in [0, 1] {
        app.run("tools.setBrush", json!({ "preset": "Dup", "presetOccurrence": nth })).unwrap();
        frame(&mut app);
    }
    assert_eq!(lists(&app).1[..2], ["Dup#1", "Dup"]);
    assert_eq!(shown(&app)[..2], [BrushKey::preset("Dup", 1), BrushKey::preset("Dup", 0)]);
    pin(&mut app, "Dup", true);
    app.run("brush.presets.rename", json!({"name": "Dup", "occurrence": 1, "newName": "Second"})).unwrap();
    frame(&mut app);
    assert_eq!(lists(&app).0, ["Dup"], "the pin stays on its own brush");
    assert_eq!(lists(&app).1[0], "Second");
}

#[test]
fn a_deleted_brush_leaves_its_pin_to_no_namesake() {
    let mut app = app();
    twins(&mut app);
    pin(&mut app, "Dup", true);
    app.run("brush.presets.delete", json!({"name": "Dup", "occurrence": 0})).unwrap();
    frame(&mut app);
    assert!(lists(&app).0.is_empty());
}

#[test]
fn a_brush_renamed_to_the_name_of_a_deleted_one_is_listed_once() {
    let mut app = app();
    let n = names(&app);
    for name in [&n[2], &n[1], &n[0]] {
        pick(&mut app, name);
    }
    pin(&mut app, &n[1], true);
    for name in [&n[1], &n[2]] {
        app.run("brush.presets.delete", json!({ "name": name })).unwrap();
        frame(&mut app);
    }
    app.run("brush.presets.rename", json!({"name": n[0], "newName": n[2]})).unwrap();
    frame(&mut app);
    assert_eq!(lists(&app), (vec![n[1].clone()], vec![n[2].clone()]));
    app.run("brush.presets.rename", json!({"name": n[2], "newName": n[1]})).unwrap();
    frame(&mut app);
    assert_eq!(lists(&app), (vec![n[1].clone()], Vec::new()), "pinned, so not a recent one too");
}

#[test]
fn brushes_without_a_library_and_loaded_ones_do_not_push_each_other_out() {
    let mut app = app();
    let n = names(&app);
    app.session.prefs.edit(|p| p.recent_brushes = (0..RECENT).map(|i| BrushRef { name: format!("Away {i}"), occurrence: 0 }).collect());
    for name in &n[..RECENT + 2] {
        pick(&mut app, name);
    }
    let recent = lists(&app).1;
    assert_eq!(recent.iter().filter(|name| name.starts_with("Away")).count(), RECENT, "{recent:?}");
    assert_eq!(recent.len(), 2 * RECENT);
    assert_eq!(shown(&app).len(), RECENT);
}

#[test]
fn lists_saved_as_names_still_load() {
    let old = json!({"recentBrushes": ["A", {"name": "A", "occurrence": 1}], "pinnedBrushes": ["B"]});
    let prefs: photocraft_engine::prefs::Preferences = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(prefs.recent_brushes.iter().map(label).collect::<Vec<_>>(), ["A", "A#1"]);
    let saved = serde_json::to_value(&prefs).unwrap();
    assert_eq!((&saved["recentBrushes"], &saved["pinnedBrushes"]), (&old["recentBrushes"], &old["pinnedBrushes"]));
}

#[test]
fn picks_wait_under_their_new_names_and_are_saved_at_exit() {
    let files = Arc::new(MemoryFiles::new());
    let mut h = harness_over(crate::testing::services_over(&files), vec2(1440.0, 900.0), |app| {
        let n = names(app);
        for name in [&n[1], &n[0], &n[3]] {
            pick(app, name);
        }
    });
    let n = names(h.state());
    let at = h.state().ui.recent_brushes.area.expect("the panel was drawn").1.center();
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    let before = lists(h.state()).1;
    for name in &n[..2] {
        h.state_mut().run("tools.setBrush", json!({ "preset": name })).unwrap();
        h.run_steps(2);
    }
    assert_eq!(lists(h.state()).1, before);
    h.state_mut().run("brush.presets.rename", json!({"name": n[0], "newName": "Renamed"})).unwrap();
    h.run_steps(2);
    // No frame runs between these and the exit.
    h.state_mut().run("brush.presets.rename", json!({"name": n[3], "newName": "Renamed last"})).unwrap();
    h.state_mut().run("tools.setBrush", json!({ "preset": n[4] })).unwrap();
    eframe::App::on_exit(h.state_mut());
    let restarted = PhotocraftApp::new(photocraft_engine::Session::new(), crate::testing::services_over(&files));
    assert_eq!(lists(&restarted).1, [n[4].clone(), n[1].clone(), "Renamed".to_owned(), "Renamed last".to_owned()]);
}

#[test]
fn every_pick_of_the_control_channel_in_one_frame_is_kept() {
    let app = app();
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = app.with_control(rx);
    let (n, ctx) = (names(&app), app.ctx().clone());
    let mut replies = Vec::new();
    let picks = [&n[1], &n[2]].map(|name| ("tools.setBrush", json!({ "preset": name })));
    for (command, params) in picks.into_iter().chain([("brush.presets.rename", json!({"name": n[1], "newName": "Renamed"}))]) {
        let (request, reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
        tx.send(request).unwrap();
        replies.push(reply);
    }
    app.drain_control(&ctx);
    frame(&mut app);
    assert_eq!(lists(&app).1[..2], [n[2].clone(), "Renamed".to_owned()]);
}

#[test]
fn picks_after_a_library_edit_of_the_same_frame_are_of_the_brushes_that_were_picked() {
    let mut app = app();
    let other = names(&app)[0].clone();
    twins(&mut app);
    for nth in [0, 1] {
        app.run("tools.setBrush", json!({ "preset": "Dup", "presetOccurrence": nth })).unwrap();
        frame(&mut app);
    }
    app.run("brush.presets.move", json!({"name": "Dup", "occurrence": 1, "before": "Dup", "beforeOccurrence": 0})).unwrap();
    // The second one is the first now.
    let picks = [BrushKey::preset("Dup", 0), BrushKey::preset(&other, 0)].map(BrushPick::Select);
    run_picks(&mut app, picks.into(), &[]);
    frame(&mut app);
    assert_eq!(lists(&app).1, [other, "Dup".to_owned(), "Dup#1".to_owned()]);
}

#[test]
fn the_stored_library_moves_only_brushes_listed_before_it_loaded() {
    let named = |app: &mut PhotocraftApp| {
        for name in ["Drawn", "Pinned", "Saved"] {
            let mut preset = app.session.tools.presets[0].clone();
            (preset.name, preset.builtin) = (name.into(), false);
            Arc::make_mut(&mut *app.session.tools.presets).push(preset);
        }
        app.session.brush_presets_changed();
    };
    let files = MemBackend::default();
    let mut before = app();
    before.session.attach_preset_store(open(Box::new(files.clone())));
    // Two of each name: the store then keeps the library's order, which puts the stored brushes first.
    named(&mut before);
    named(&mut before);
    before.session.sync_preset_store();

    let mut app = app();
    named(&mut app);
    app.session.prefs.edit(|p| p.pinned_brushes = vec![BrushRef { name: "Saved".into(), occurrence: 0 }]);
    frame(&mut app);
    pick(&mut app, "Drawn");
    pin(&mut app, "Pinned", true);
    app.session.attach_preset_store(open(Box::new(files)));
    frame(&mut app);
    assert_eq!(lists(&app), (vec!["Saved".to_owned(), "Pinned#2".to_owned()], vec!["Drawn#2".to_owned()]));
}

#[test]
fn a_panel_hidden_with_tab_holds_no_picks() {
    let mut h = harness(vec2(1440.0, 900.0), |_| {});
    let (n, ctx) = (names(h.state()), h.ctx.clone());
    let at = h.state().ui.recent_brushes.area.expect("the panel was drawn").1.center();
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    assert!(pointer_on_panel(h.state(), &ctx));
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert!(crate::panel_docking::is_front(h.state(), "recentBrushes"), "it keeps its place");
    assert!(!pointer_on_panel(h.state(), &ctx));
    h.state_mut().run("tools.setBrush", json!({ "preset": n[2] })).unwrap();
    h.run_steps(2);
    assert_eq!(lists(h.state()).1[0], n[2]);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert!(pointer_on_panel(h.state(), &ctx), "shown again");
}

#[test]
fn a_panel_behind_another_tab_holds_no_picks() {
    let mut h = harness(vec2(1440.0, 900.0), |_| {});
    let n = names(h.state());
    let at = h.state().ui.recent_brushes.area.expect("the panel was drawn").1.center();
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    let ctx = h.ctx.clone();
    assert!(pointer_on_panel(h.state(), &ctx));
    let id = "recentBrushes";
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.move", json!({"panel": "paths", "anchor": id, "zone": "tab"})).unwrap();
    assert!(crate::panel_docking::is_shown(h.state(), id) && !crate::panel_docking::is_front(h.state(), id));
    assert!(!pointer_on_panel(h.state(), &ctx));
    pick(h.state_mut(), &n[2]);
    assert_eq!(lists(h.state()).1[0], n[2]);
}

#[test]
fn a_click_on_the_current_brush_brings_it_to_the_front() {
    let mut app = app();
    let n = names(&app);
    pin(&mut app, &n[1], true);
    pick(&mut app, &n[0]);
    pin(&mut app, &n[1], false);
    assert_eq!(lists(&app).1, [n[1].clone(), n[0].clone()]);
    run_picks(&mut app, vec![BrushPick::Select(BrushKey::Preset(n[0].clone()))], &[]);
    frame(&mut app);
    assert_eq!(lists(&app).1, [n[0].clone(), n[1].clone()]);
}

fn harness(size: egui::Vec2, app: impl FnOnce(&mut PhotocraftApp) + 'static) -> H {
    harness_over(crate::Services::default(), size, app)
}

fn harness_over(services: crate::Services, size: egui::Vec2, app: impl FnOnce(&mut PhotocraftApp) + 'static) -> H {
    let builder = Harness::builder().with_size(size).with_max_steps(64).with_step_dt(1.0 / 60.0);
    let builder = if std::env::var_os("PHOTOCRAFT_RECENT_SNAPSHOT").is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
        let mut a = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, services);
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
