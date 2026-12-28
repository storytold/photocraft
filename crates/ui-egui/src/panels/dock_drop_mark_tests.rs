//! What marks the place while a panel is dragged (#28297): a line at the edge it docks at, a frame and the tab strip of
//! the group it joins, nothing where it will only float.

use craft::ui::runtime::drag::{self, DropMark};
use craft::ui::style::StyleCx;
use egui::{Color32, Event, Modifiers, PointerButton, Pos2, Rect, Shape, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::probe;
use crate::{PhotocraftApp, theme::AppTheme};

/// How far two laid-out edges may differ by rounding.
const SLACK: f32 = 1.0;

/// More than a painted mark's band is wide.
const BAND: f32 = 8.0;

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

/// Drags the Channels tab to `to` and holds it there. Gives the mark shown.
fn hold_channels(h: &mut App, to: Pos2) -> Option<DropMark> {
    let from = tab(h, "Channels").center();
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    button(h, from, true);
    h.run_steps(1);
    for step in 1..=4 {
        h.event(Event::PointerMoved(from.lerp(to, step as f32 / 4.0)));
        h.run_steps(2);
    }
    drag::mark(&h.ctx)
}

/// Releases the held drag at `to`.
fn release(h: &mut App, to: Pos2) {
    button(h, to, false);
    h.run_steps(6);
}

/// Drags the Channels tab to `to` and releases it there. Gives the mark shown while it was held.
fn drop_channels(h: &mut App, to: Pos2) -> Option<DropMark> {
    let mark = hold_channels(h, to);
    release(h, to);
    mark
}

/// The rects the last frame painted, with their fills.
fn painted_rects(h: &App) -> Vec<(Rect, Color32)> {
    fn walk(shape: &Shape, out: &mut Vec<(Rect, Color32)>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| walk(&clipped.shape, out)),
            Shape::Rect(rect) => out.push((rect.rect, rect.fill)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|clipped| walk(&clipped.shape, &mut out));
    out
}

/// The fills of the rects the last frame painted at `at`.
fn fills(h: &App, at: Rect) -> Vec<Color32> {
    let same = |rect: Rect| (rect.min - at.min).length() <= SLACK && (rect.max - at.max).length() <= SLACK;
    painted_rects(h).into_iter().filter(|&(rect, _)| same(rect)).map(|(_, fill)| fill).collect()
}

/// The theme's drop mark colour.
fn drop_ink(h: &App) -> Color32 {
    StyleCx::with_root(&h.ctx, |cx| cx.color(cx.tokens.color.accent.indicator).egui())
}

/// Whether the last frame painted a band of the drop mark colour along the level or upright line from `from` to `to`.
/// A band has some thickness, and may be moved in from an edge and reach past the ends by its own width.
fn banded(h: &App, [from, to]: [Pos2; 2]) -> bool {
    let (ink, line) = (drop_ink(h), Rect::from_two_pos(from, to));
    let along = |rect: Rect| {
        let (long, short, due) =
            if line.width() > line.height() { (rect.width(), rect.height(), line.width()) } else { (rect.height(), rect.width(), line.height()) };
        short > 0.0 && short < BAND && (long - due).abs() <= BAND && (rect.center() - line.center()).length() <= BAND
    };
    painted_rects(h).into_iter().any(|(rect, fill)| fill == ink && along(rect))
}

/// Whether `fill` is a see-through tint of `ink`.
fn tint_of(fill: Color32, ink: Color32) -> bool {
    let full = ink.gamma_multiply(f32::from(fill.a()) / 255.0);
    (1..u8::MAX).contains(&fill.a()) && fill.to_array().iter().zip(full.to_array()).all(|(shown, due)| shown.abs_diff(due) <= 1)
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
    let at = Pos2::new(documents.center().x, foot - 3.0);
    let [from, to] = line(hold_channels(&mut h, at));
    assert!(banded(&h, [from, to]), "the line is painted in the theme's drop mark: {from:?} {to:?}");
    release(&mut h, at);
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
    let at = Pos2::new(edge - 3.0, before.center().y);
    let [from, to] = line(hold_channels(&mut h, at));
    assert!(banded(&h, [from, to]), "the line is painted in the theme's drop mark: {from:?} {to:?}");
    release(&mut h, at);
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
    let mark = hold_channels(&mut h, tab.center());
    let Some(DropMark::Tabs { area, strip, .. }) = mark else { panic!("a tab drop marks the group: {mark:?}") };
    let sides = [
        [area.left_top(), area.right_top()],
        [area.right_top(), area.right_bottom()],
        [area.left_bottom(), area.right_bottom()],
        [area.left_top(), area.left_bottom()],
    ];
    assert!(sides.into_iter().all(|side| banded(&h, side)), "the frame of {area:?} is painted in the theme's drop mark");
    let ink = drop_ink(&h);
    let painted = fills(&h, strip);
    assert!(painted.iter().any(|&fill| tint_of(fill, ink)), "the strip is tinted with the theme's drop mark {ink:?}: {painted:?}");
    release(&mut h, tab.center());
    assert!(!sides.into_iter().any(|side| banded(&h, side)), "the frame goes with the mark");
    assert!(!fills(&h, strip).iter().any(|&fill| tint_of(fill, ink)), "the tint goes with the mark");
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
