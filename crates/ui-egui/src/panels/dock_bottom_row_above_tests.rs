//! A panel released on the boundary between the documents and the bottom dock becomes a row above the one there
//! (#28296). The row's tab strip still takes it as a tab, and the window's bottom edge still adds a row below.

use craft::ui::runtime::drag;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::probe;
use crate::{PhotocraftApp, theme::AppTheme};

/// How far two laid-out edges may differ by rounding.
const SLACK: f32 = 1.0;

type App = Harness<'static, Box<PhotocraftApp>>;

/// The app with a document open and Paths alone in a row under the documents.
fn harness() -> App {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.move", json!({"panel": "paths", "anchor": "canvas", "zone": "bottom"})).unwrap();
    h.run_steps(6);
    h
}

fn group(h: &App, panel: &str) -> Rect {
    probe::group_rect(h, panel).unwrap_or_else(|| panic!("the group of {panel} is drawn"))
}

fn tab(h: &App, name: &str) -> Rect {
    let tab = h.query_all_by_role(egui::accesskit::Role::Tab).find(|tab| tab.accesskit_node().label().is_some_and(|label| label == name));
    tab.unwrap_or_else(|| panic!("the {name} tab is drawn")).rect()
}

fn button(h: &mut App, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
}

/// Drags the Channels tab to `to` and releases it there. Gives whether the drop place was marked while it was held.
fn drop_channels(h: &mut App, to: Pos2) -> bool {
    let from = tab(h, "Channels").center();
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    button(h, from, true);
    h.run_steps(1);
    for step in 1..=4 {
        h.event(Event::PointerMoved(from.lerp(to, step as f32 / 4.0)));
        h.run_steps(2);
    }
    let marked = drag::mark(&h.ctx).is_some();
    button(h, to, false);
    h.run_steps(6);
    marked
}

#[test]
fn a_panel_dropped_between_the_documents_and_the_bottom_dock_adds_a_row_above() {
    let mut h = harness();
    let paths = group(&h, "paths");
    let documents = h.state().last_canvas_rect;
    assert!(drop_channels(&mut h, Pos2::new(paths.center().x, paths.top() - 3.0)), "the drop place is marked");
    assert_eq!(probe::group_of(h.state(), "channels"), ["channels"], "a row of its own");
    let (channels, below) = (group(&h, "channels"), group(&h, "paths"));
    assert!((below.top() - paths.top()).abs() <= SLACK && (below.bottom() - paths.bottom()).abs() <= SLACK, "Paths keeps its place: {paths:?}, {below:?}");
    assert!(channels.bottom() <= below.top() + SLACK && channels.top() < below.top(), "above Paths: {channels:?}, {below:?}");
    assert!((channels.width() - paths.width()).abs() <= SLACK, "as wide as the row: {channels:?}, {paths:?}");
    assert!(
        (channels.left() - documents.left()).abs() <= SLACK && (channels.right() - documents.right()).abs() <= SLACK,
        "as wide as the documents: {channels:?}, {documents:?}"
    );
    let shrunk = h.state().last_canvas_rect;
    assert!(shrunk.bottom() < documents.bottom() && shrunk.bottom() <= channels.top() + SLACK, "the documents give the room: {shrunk:?}");
}

#[test]
fn the_bottom_docks_tab_strip_still_takes_a_tab_and_the_bottom_edge_a_row_below() {
    let mut h = harness();
    let strip = tab(&h, "Paths");
    // Near the strip's top, next to the boundary.
    let to = Pos2::new(strip.right() + 60.0, group(&h, "paths").top() + 3.0);
    drop_channels(&mut h, to);
    assert_eq!(probe::group_of(h.state(), "channels"), ["paths", "channels"], "a tab of the row, in front of it at the end");

    let mut h = harness();
    let paths = group(&h, "paths");
    drop_channels(&mut h, Pos2::new(paths.center().x, paths.bottom() - 3.0));
    assert_eq!(probe::group_of(h.state(), "channels"), ["channels"]);
    assert!(group(&h, "channels").top() >= group(&h, "paths").bottom() - SLACK, "below Paths");
}
