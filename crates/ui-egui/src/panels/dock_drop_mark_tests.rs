//! What marks the place while a panel is dragged (#28297): a line at the edge it docks at, a frame and the tab strip of
//! the group it joins, nothing where it will only float.

use craft::ui::runtime::drag::{self, DropMark};
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::probe;
use crate::{PhotocraftApp, theme::AppTheme};

/// How far two laid-out edges may differ by rounding.
const SLACK: f32 = 1.0;

type App = Harness<'static, Box<PhotocraftApp>>;

/// The app with a document open and the stock dock.
fn harness() -> App {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app
    });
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

/// Drags the Channels tab to `to` and releases it there. Gives the mark shown while it was held.
fn drop_channels(h: &mut App, to: Pos2) -> Option<DropMark> {
    let from = tab(h, "Channels").center();
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    button(h, from, true);
    h.run_steps(1);
    for step in 1..=4 {
        h.event(Event::PointerMoved(from.lerp(to, step as f32 / 4.0)));
        h.run_steps(2);
    }
    let mark = drag::mark(&h.ctx);
    button(h, to, false);
    h.run_steps(6);
    mark
}

/// The line of a mark that paints nothing else.
fn line(mark: Option<DropMark>) -> [Pos2; 2] {
    let Some(DropMark::Slot { line: Some(line), .. }) = mark else { panic!("the place is marked with a line: {mark:?}") };
    line
}

#[test]
fn a_drop_under_the_documents_is_marked_with_a_line_as_wide_as_the_new_row() {
    let mut h = harness();
    let (documents, foot) = (h.state().last_canvas_rect, group(&h, "channels").bottom());
    let [from, to] = line(drop_channels(&mut h, Pos2::new(documents.center().x, foot - 3.0)));
    let row = group(&h, "channels");
    assert!(row.top() > documents.center().y, "a row under the documents: {row:?}");
    assert!((from.y - row.bottom()).abs() <= SLACK && from.y == to.y, "along the bottom edge of {row:?}: {from:?} {to:?}");
    assert!((from.x - row.left()).abs() <= SLACK && (to.x - row.right()).abs() <= SLACK, "as wide as {row:?}: {from:?} {to:?}");
}

#[test]
fn a_drop_beside_a_dock_column_is_marked_with_a_line_as_tall_as_the_new_column() {
    let mut h = harness();
    let before = group(&h, "channels");
    let edge = before.right();
    let [from, to] = line(drop_channels(&mut h, Pos2::new(edge - 3.0, before.center().y)));
    let shown = group(&h, "channels");
    assert_eq!(probe::group_of(h.state(), "channels"), ["channels"], "a column of its own");
    let columns = probe::dock_columns(&h.ctx);
    let column = columns.iter().find(|column| column.contains(shown.center())).expect("the new column is drawn");
    assert!((from.x - edge).abs() <= SLACK && from.x == to.x, "along the edge at {edge}: {from:?} {to:?}");
    assert!((from.y - column.top()).abs() <= SLACK && (to.y - column.bottom()).abs() <= SLACK, "as tall as {column:?}: {from:?} {to:?}");
}

#[test]
fn a_drop_into_a_group_is_marked_with_its_frame_and_tab_strip() {
    let mut h = harness();
    let (joined, tab) = (group(&h, "properties"), tab(&h, "Properties"));
    let mark = drop_channels(&mut h, tab.center());
    let Some(DropMark::Tabs { area, strip, .. }) = mark else { panic!("a tab drop marks the group: {mark:?}") };
    assert!(probe::group_of(h.state(), "channels").contains(&"properties".to_owned()), "a tab of the group");
    assert!((area.min - joined.min).length() <= SLACK && (area.max - joined.max).length() <= SLACK, "the frame {area:?} is the group {joined:?}");
    assert!(strip.expand(SLACK).contains_rect(tab) && strip.height() < joined.height() / 2.0, "the strip {strip:?} holds {tab:?}");
    assert!((strip.width() - joined.width()).abs() <= SLACK, "the whole strip: {strip:?}");
}

#[test]
fn a_drop_that_floats_the_panel_is_not_marked() {
    let mut h = harness();
    let to = h.state().last_canvas_rect.center();
    let mark = drop_channels(&mut h, to);
    assert!(matches!(mark, None | Some(DropMark::None | DropMark::Slot { line: None, .. })), "no dock mark: {mark:?}");
    let floating = &h.state().ui.docking.layout().floating;
    assert!(floating.iter().any(|window| window.contains(&"channels".to_owned())), "the panel floats");
}
