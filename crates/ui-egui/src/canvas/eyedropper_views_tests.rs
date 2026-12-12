//! #16893 with #17719/#17720: the Eyedropper on a document's second view. Sampling another document reads the canvas
//! that was clicked (its view's zoom) and leaves that document's front view as it is; the active document's other view
//! is not "inactive": a press there samples and makes that view the front one.

use crate::PhotocraftApp;
use crate::canvas::document_windows::{front_key, view_mut};
use crate::canvas::{document_display::CanvasHost, testing};
use crate::state::{Tool, ViewKey};
use craft::behavior::{PointerButton, kurbo::Point};
use craft::color_ui::ui::{SampleSize, SampleSource};
use craft::keymap::Mods;
use craft::ui::canvas::ToolHost;
use craft::ui::runtime::windows::{Released, WindowHost};
use egui::{Pos2, ViewportId, vec2};
use photocraft_engine::sample_cmds::{SampleLayers, sample_color_at};
use serde_json::json;

const ORANGE: [f32; 3] = [250.0 / 255.0, 120.0 / 255.0, 0.0];
const CYAN: [f32; 3] = [20.0 / 255.0, 180.0 / 255.0, 200.0 / 255.0];

fn fill(app: &mut PhotocraftApp, rect: photocraft_geom::Rect, color: &[f32]) {
    app.session
        .edit("Fixture", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(rect, color);
            Ok(())
        })
        .unwrap();
}

/// A (800 × 600, white) and B (400 × 300: cyan left of x = 100, orange 100..300, yellow beyond; the current layer is
/// the cyan one), B in two views, tiled side by side as A | B view 0 | B view 1. B's front view is view 1, the one New
/// Window opened. `active` is the active document; `zooms` are B's view 0 and view 1 zooms.
fn scene(active: usize, zooms: [f32; 2]) -> (Box<PhotocraftApp>, [ViewKey; 2]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 800, "height": 600, "name": "A", "background": "white"})).unwrap();
    app.run("file.new", json!({"width": 400, "height": 300, "name": "B", "background": "#f0c814"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Cyan"})).unwrap();
    let cyan = app.session.active().unwrap().active_layer.unwrap();
    fill(&mut app, photocraft_geom::Rect::new(0, 0, 200, 300), &[CYAN[0], CYAN[1], CYAN[2], 1.0]);
    app.run("layer.new.layer", json!({"name": "Orange"})).unwrap();
    fill(&mut app, photocraft_geom::Rect::new(100, 0, 300, 300), &[ORANGE[0], ORANGE[1], ORANGE[2], 1.0]);
    app.run("layer.select", json!({"layer": cyan.0})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let b = app.session.documents()[1].doc.id;
    let keys = [ViewKey::first(b), front_key(&app, 1).unwrap()];
    assert_ne!(keys[0], keys[1], "New Window opened B's second view as its front view");
    app.run("document.activate", json!({"document": active})).unwrap();
    app.ui.tool = Tool::Eyedropper;
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = false;
    crate::menus::invoke(&mut app, &ctx, "window.arrange.tileAllVertically", json!({})).unwrap();
    app.ui.views[0].zoom = 0.5;
    app.ui.views[0].pending.clear();
    for (key, zoom) in keys.into_iter().zip(zooms) {
        let view = view_mut(&mut app, key).unwrap();
        view.zoom = zoom;
        view.center = [200.0, 150.0];
        view.pending.clear();
    }
    testing::window(&mut app, vec2(1800.0, 930.0));
    testing::shown(&mut app);
    for _ in 0..4 {
        testing::frame(&mut app);
    }
    assert_eq!(app.session.active_index(), Some(active));
    assert_eq!(front_key(&app, 1), Some(keys[1]));
    (app, keys)
}

fn host(key: ViewKey) -> CanvasHost {
    CanvasHost { view: key.view, ..CanvasHost::main(1) }
}

/// The screen point of B's document point (`x`, 150) in the pane of `key`.
fn at(app: &PhotocraftApp, key: ViewKey, x: f64) -> Pos2 {
    let view = ToolHost::shown_space(app.ctx(), host(key).canvas_id()).expect("the view's pane is shown").view;
    let pos = view.to_screen(Point::new(x, 150.0));
    assert!(view.rect.contains(pos), "{pos:?} is in {:?}", view.rect);
    pos
}

fn settle(app: &mut PhotocraftApp, host: &WindowHost) {
    for _ in 0..16 {
        testing::frame(app);
        if host.injected_idle() {
            return;
        }
    }
    panic!("the pane did not receive the queued input");
}

fn click(app: &mut PhotocraftApp, at: Pos2, button: PointerButton, mods: Mods) {
    let host = WindowHost::of(app.ctx());
    host.inject_click(ViewportId::ROOT, at, button, 1, mods, false);
    settle(app, &host);
}

fn history(app: &PhotocraftApp) -> Vec<(u64, u64)> {
    app.session.documents().iter().map(|state| (state.revision, state.history.generation())).collect()
}

fn near(actual: [f32; 4], expected: [f32; 3]) -> bool {
    actual.into_iter().zip(expected).all(|(a, e)| (a - e).abs() <= 1.0 / 255.0)
}

/// B's composite sample at (`x`, 150) with `size` at `zoom`.
fn b_sample(app: &PhotocraftApp, x: f64, size: SampleSize, zoom: f32) -> [f32; 3] {
    let st = &app.session.documents()[1];
    let [r, g, b, _] =
        sample_color_at(&st.doc, st.active_layer, x, 150.0, size.pixels(), Some(f64::from(zoom)), SampleLayers::parse(SampleSource::All.id()).unwrap());
    [r, g, b]
}

/// Decision 1: a plain click on B's view 0 pane samples B through that pane, at view 0's zoom (not the front view's),
/// keeps A active and leaves B's front view as it is.
#[test]
fn another_documents_second_view_samples_at_its_own_zoom_and_keeps_its_front_view() {
    let (mut app, keys) = scene(0, [1.0, 0.25]);
    app.ui.tool_options.eyedropper.size = SampleSize::Avg11;
    let own = b_sample(&app, 100.0, SampleSize::Avg11, 1.0);
    let front = b_sample(&app, 100.0, SampleSize::Avg11, 0.25);
    assert!((own[0] - front[0]).abs() > 2.0 / 255.0, "the two zooms give two samples: {own:?} / {front:?}");
    let before = history(&app);
    let pos = at(&app, keys[0], 100.0);
    click(&mut app, pos, PointerButton::Primary, Mods::NONE);
    assert!(near(app.session.tools.foreground, own), "{:?} should be {own:?}", app.session.tools.foreground);
    assert_eq!(app.session.active_index(), Some(0), "A stays active");
    assert_eq!(front_key(&app, 1), Some(keys[1]), "B's front view stays view 1");
    assert_eq!(history(&app), before);
}

/// A held drag that starts on B's view 0 pane keeps its source across frames; B's other pane never takes it.
#[test]
fn a_held_drag_on_another_documents_second_view_belongs_to_that_pane() {
    let (mut app, keys) = scene(0, [1.0, 1.0]);
    app.ui.tool_options.eyedropper.source = SampleSource::Current;
    let before = history(&app);
    let window = WindowHost::of(app.ctx());
    // Beyond the current layer's painted part, then on it.
    let from = at(&app, keys[0], 250.0);
    let to = at(&app, keys[0], 150.0);
    let unchanged = app.session.tools.foreground;
    window.inject_click(ViewportId::ROOT, from, PointerButton::Primary, 1, Mods::NONE, true);
    settle(&mut app, &window);
    assert_eq!(app.session.tools.foreground, unchanged);
    assert!(super::super::tools::inactive_eyedropper_owns(&app, host(keys[0])), "the pressed pane owns the drag");
    assert!(!super::super::tools::inactive_eyedropper_owns(&app, host(keys[1])), "B's other pane does not");
    testing::frame(&mut app);
    window.inject_move(ViewportId::ROOT, to, Mods::NONE, 0.0);
    settle(&mut app, &window);
    assert!(near(app.session.tools.foreground, CYAN), "{:?}", app.session.tools.foreground);
    assert!(!super::super::tools::inactive_eyedropper_owns(&app, host(keys[1])));
    window.inject_release(ViewportId::ROOT, Some(to), Released::Button(PointerButton::Primary));
    settle(&mut app, &window);
    assert_eq!(app.session.active_index(), Some(0));
    assert_eq!(front_key(&app, 1), Some(keys[1]));
    assert_eq!(history(&app), before);
}

/// Decision 2: the active document's other view is not inactive-document sampling: a plain click there samples the
/// document and makes that view the front one.
#[test]
fn a_click_on_the_active_documents_other_view_samples_it_and_makes_it_the_front_view() {
    let (mut app, keys) = scene(1, [1.0, 0.5]);
    let before = history(&app);
    let pos = at(&app, keys[0], 150.0);
    click(&mut app, pos, PointerButton::Primary, Mods::NONE);
    assert!(near(app.session.tools.foreground, ORANGE), "{:?}", app.session.tools.foreground);
    assert_eq!(app.session.active_index(), Some(1), "B stays active");
    assert_eq!(front_key(&app, 1), Some(keys[0]), "the clicked view is B's front view");
    assert_eq!(history(&app), before);
}

/// A Shift press on the floating window of B's view 0, while A is active and B's front view is view 1, activates B
/// with view 0 as its front view, as every other activation of a view does.
#[test]
fn a_modifier_press_on_another_documents_second_view_window_makes_that_view_the_front_view() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 800, "height": 600, "name": "A", "background": "white"})).unwrap();
    app.run("file.new", json!({"width": 400, "height": 300, "name": "B", "background": "#f0c814"})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let b = app.session.documents()[1].doc.id;
    let key = ViewKey::first(b);
    let front = front_key(&app, 1).unwrap();
    assert_ne!(front, key);
    let rect = egui::Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    let window = app.ui.document_windows.float(&key, rect).unwrap();
    app.run("document.activate", json!({"document": 0})).unwrap();
    app.ui.tool = Tool::Eyedropper;
    let mut view = super::super::document_windows::view_of(&app, key).unwrap();
    view.zoom = 1.0;
    view.center = [200.0, 150.0];
    view.pending.clear();
    let canvas = CanvasHost { idx: 1, window: Some(window), view: key.view };
    let shift = egui::Modifiers::SHIFT;
    let at = Pos2::new(200.0, 150.0);
    let press = |pressed: bool| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: shift };
    for event in [Some(egui::Event::PointerMoved(at)), Some(press(true)), Some(press(false)), None] {
        let events = std::iter::once(egui::Event::ModifiersChanged(shift)).chain(event).collect();
        let input = egui::RawInput { screen_rect: Some(rect), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            super::super::document_windows::document_window_canvas(&mut app, ui, canvas, key, view.clone(), false);
        });
        out.textures_delta.clear();
    }
    assert_eq!(app.session.active_index(), Some(1), "the modifier press activates B");
    assert_eq!(front_key(&app, 1), Some(key), "with the pressed window's view as its front view");
}

/// A right-click on B's view 0 pane samples B at view 0's zoom, not at the front view's (#17720 on a second view).
#[test]
fn a_right_click_on_another_documents_second_view_samples_at_that_views_zoom() {
    let (mut app, keys) = scene(0, [0.5, 0.25]);
    app.ui.tool_options.eyedropper.size = SampleSize::Avg5;
    let own = b_sample(&app, 100.0, SampleSize::Avg5, 0.5);
    let front = b_sample(&app, 100.0, SampleSize::Avg5, 0.25);
    assert!((own[0] - front[0]).abs() > 2.0 / 255.0, "the two zooms give two samples: {own:?} / {front:?}");
    let before = history(&app);
    let pos = at(&app, keys[0], 100.0);
    click(&mut app, pos, PointerButton::Secondary, Mods::NONE);
    assert!(near(app.session.tools.foreground, own), "{:?} should be {own:?}", app.session.tools.foreground);
    assert!(app.ui.canvas_tool_menu.is_none(), "no menu opens for A");
    assert_eq!(app.session.active_index(), Some(0));
    assert_eq!(front_key(&app, 1), Some(keys[1]));
    assert_eq!(history(&app), before);
}

/// Decision 3: right-click sampling without a menu is for other documents' panes. On the active document's other view
/// the Eyedropper menu opens, as on main, and nothing is sampled.
#[test]
fn a_right_click_on_the_active_documents_other_view_opens_the_eyedropper_menu() {
    let (mut app, keys) = scene(1, [1.0, 0.5]);
    let colors = (app.session.tools.foreground, app.session.tools.background);
    let pos = at(&app, keys[0], 150.0);
    click(&mut app, pos, PointerButton::Secondary, Mods::NONE);
    let menu = app.ui.canvas_tool_menu.take().expect("the Eyedropper menu opens");
    assert_eq!(menu.kind, crate::canvas_tool_menu::MenuKind::Tool);
    assert_eq!(menu.tool, Tool::Eyedropper);
    assert_eq!((app.session.tools.foreground, app.session.tools.background), colors, "nothing is sampled");
    assert_eq!(app.session.active_index(), Some(1));
}

/// The Eyedropper menu of a right-click on the active document's other view reads its colour at that view's zoom, not
/// at the front view's: with 11 by 11 Average, the box depends on the zoom (#21700 review).
#[test]
fn the_eyedropper_menu_on_the_active_documents_other_view_reads_the_colour_at_that_views_zoom() {
    let (mut app, keys) = scene(1, [1.0, 0.25]);
    app.ui.tool_options.eyedropper.size = SampleSize::Avg11;
    let own = b_sample(&app, 100.0, SampleSize::Avg11, 1.0);
    let front = b_sample(&app, 100.0, SampleSize::Avg11, 0.25);
    assert!((own[0] - front[0]).abs() > 2.0 / 255.0, "the two zooms give two samples: {own:?} / {front:?}");
    let pos = at(&app, keys[0], 100.0);
    click(&mut app, pos, PointerButton::Secondary, Mods::NONE);
    let menu = app.ui.canvas_tool_menu.take().expect("the Eyedropper menu opens");
    assert_eq!(menu.tool, Tool::Eyedropper);
    let color = menu.color.expect("the menu read a colour");
    assert!(near([color[0], color[1], color[2], 1.0], own), "{color:?} should be {own:?}, not {front:?}");
}
