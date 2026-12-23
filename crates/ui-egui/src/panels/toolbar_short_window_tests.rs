//! #13426: on a window too short for the toolbar's one column, the docked toolbar takes as many columns as it needs,
//! so every tool stays on screen and one click away. The workspace keeps the user's chosen width: when the window is
//! tall enough again, the toolbar goes back to it.

use super::*;
use crate::panels::registry::TOOLBAR;
use egui::{Rect, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

/// A common laptop screen, where one column of the default toolbar does not fit.
const SHORT: Vec2 = vec2(1366.0, 768.0);
/// A window tall enough for the default toolbar's one column.
const TALL: Vec2 = vec2(1920.0, 1080.0);

/// The bottom slots of the default toolbar, which a short window used to clip.
const BOTTOM_TOOLS: [&str; 3] = ["Rectangle Tool", "Hand Tool", "Zoom Tool"];

/// The whole app in a `size` window with a small document open.
fn harness(size: Vec2) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(size).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).expect("set the fixture's label language");
        app.run("file.new", json!({"width": 64, "height": 64})).expect("new document");
        app
    });
    h.run_steps(8);
    h
}

/// The rect of the innermost node named `label`.
fn rect_of(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> Option<Rect> {
    h.query_all_by_label(label).last().map(|node| node.rect())
}

/// Whether the button named `label` is drawn with some size and wholly inside a window of `size`.
fn on_screen(h: &Harness<'static, Box<PhotocraftApp>>, label: &str, size: Vec2) -> bool {
    rect_of(h, label).is_some_and(|rect| rect.width() > 1.0 && rect.height() > 1.0 && Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(rect))
}

/// The steps of the toolbar's column in the workspace: the width in tool columns the user chose.
fn toolbar_columns(app: &PhotocraftApp) -> Option<u16> {
    let layout = app.ui.docking.layout();
    layout.place(&TOOLBAR.to_owned()).and_then(|place| layout.column(&place)).and_then(|column| column.steps)
}

/// How many tool columns the toolbar shows: the distinct centres of its buttons across the window.
fn shown_columns(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    let mut xs: Vec<f32> = ["Move Tool"].iter().chain(BOTTOM_TOOLS.iter()).filter_map(|label| rect_of(h, label)).map(|rect| rect.center().x).collect();
    xs.sort_by(f32::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() < 1.0);
    xs.len()
}

/// The distance between two neighbouring tool columns of the toolbar, from the centres of its buttons.
fn tool_column_pitch(h: &Harness<'static, Box<PhotocraftApp>>) -> f32 {
    let mut xs: Vec<f32> = ["Move Tool"].iter().chain(BOTTOM_TOOLS.iter()).filter_map(|label| rect_of(h, label)).map(|rect| rect.center().x).collect();
    xs.sort_by(f32::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() < 1.0);
    xs.windows(2).map(|pair| pair[1] - pair[0]).fold(f32::INFINITY, f32::min)
}

#[test]
fn a_short_window_shows_every_tool_of_the_toolbar() {
    let mut h = harness(TALL);
    let chosen = toolbar_columns(h.state());
    assert_eq!(shown_columns(&h), 1, "the toolbar is one column on a {TALL:?} window");

    h.set_size(SHORT);
    h.run_steps(8);
    for label in BOTTOM_TOOLS {
        assert!(on_screen(&h, label, SHORT), "{label} is drawn on a {SHORT:?} window: {:?}", rect_of(&h, label));
    }
    assert!(shown_columns(&h) > 1, "the toolbar wraps to more than one column");
    assert_eq!(toolbar_columns(h.state()), chosen, "the workspace keeps the toolbar's chosen width");

    // A taller window holds one column again: the toolbar goes back to the width the user chose.
    h.set_size(TALL);
    h.run_steps(8);
    assert_eq!(shown_columns(&h), 1, "the toolbar is one column again on a {TALL:?} window");
    for label in BOTTOM_TOOLS {
        assert!(on_screen(&h, label, TALL), "{label} is drawn on a {TALL:?} window: {:?}", rect_of(&h, label));
    }

    // And short again, it wraps again.
    h.set_size(SHORT);
    h.run_steps(8);
    assert!(shown_columns(&h) > 1, "the toolbar wraps again on a {SHORT:?} window");
    assert_eq!(toolbar_columns(h.state()), chosen, "the workspace still holds the chosen width");
}

/// The column's double arrow, while the toolbar is wrapped, names and switches the width the user chose.
#[test]
fn the_column_arrow_of_a_wrapped_toolbar_switches_the_chosen_width() {
    let mut h = harness(SHORT);
    for (name, columns) in [("Show in two columns", 2), ("Show in one column", 1)] {
        h.get_by_label(name).click();
        h.run_steps(8);
        assert_eq!(toolbar_columns(h.state()), Some(columns), "{name} sets the chosen width");
    }
    assert!(h.query_by_label("Show in two columns").is_some(), "the arrow offers two columns again");
}

/// The dock activates the arrow on any release within the click distance, however long the button was held: a slow
/// click is the arrow's too, in both directions, and not an edge drag.
#[test]
fn a_slow_click_on_the_column_arrow_of_a_wrapped_toolbar_switches_the_chosen_width() {
    // A window short enough that the toolbar is still wrapped with two chosen columns.
    let mut h = harness(vec2(1366.0, 360.0));
    for (name, columns) in [("Show in two columns", 2), ("Show in one column", 1)] {
        let before = toolbar_columns(h.state()).expect("the toolbar column has steps");
        assert!(shown_columns(&h) > usize::from(before), "the toolbar is wrapped before {name}");
        let at = rect_of(&h, name).expect("the column's double arrow").center();
        let time = h.ctx.input(|input| input.time);
        h.drag_at(at);
        h.run_steps(8);
        let held = h.ctx.input(|input| input.time) - time;
        assert!(held > h.ctx.options(|options| options.input_options.max_click_duration), "the button is held longer than egui's click ({held} s)");
        h.drop_at(at);
        h.run_steps(8);
        assert_eq!(toolbar_columns(h.state()), Some(columns), "a slow click on {name} sets the chosen width");
    }
}

/// An edge drag of the wrapped toolbar names the width dragged to, in tool columns, not the width less the columns the
/// window adds.
#[test]
fn an_edge_drag_of_a_wrapped_toolbar_chooses_the_width_dragged_to() {
    use crate::panels::panel_docking::probe;

    let mut h = harness(SHORT);
    let chosen = toolbar_columns(h.state()).expect("the toolbar column has steps");
    let wrapped = shown_columns(&h);
    assert!(wrapped > chosen.into(), "the window makes the toolbar wider than the chosen width");
    let column = probe::dock_columns(&h.ctx).into_iter().min_by(|a, b| a.left().total_cmp(&b.left())).expect("the toolbar's column");
    let edge = egui::pos2(column.right() + 1.0, column.center().y);
    // Past one tool column more than the toolbar shows, short of two: the width of the next step up.
    let to = edge + vec2(tool_column_pitch(&h) * 1.5, 0.0);
    h.drag_at(edge);
    h.hover_at(to);
    h.run_steps(4);
    h.drop_at(to);
    h.run_steps(8);
    let after = toolbar_columns(h.state()).expect("the toolbar column has steps");
    assert_eq!(
        usize::from(after),
        wrapped + 1,
        "a drag one tool column wider than the toolbar shows chooses that width ({chosen} to {after}, showed {wrapped})"
    );
}

/// The width dragged to is chosen by the pass that sees the drag: a drag released right after it moved does not wait for
/// the fit to take the added columns away one pass at a time.
#[test]
fn a_quick_edge_drag_of_a_wrapped_toolbar_chooses_the_width_dragged_to() {
    use crate::panels::panel_docking::probe;

    // A window short enough that one chosen column is shown as three.
    let mut h = harness(vec2(1366.0, 540.0));
    let chosen = toolbar_columns(h.state()).expect("the toolbar column has steps");
    assert_eq!(chosen, 1, "the toolbar starts at one chosen column");
    let wrapped = shown_columns(&h);
    assert_eq!(wrapped, 3, "the window shows the one chosen column as three");
    let column = probe::dock_columns(&h.ctx).into_iter().min_by(|a, b| a.left().total_cmp(&b.left())).expect("the toolbar's column");
    let edge = egui::pos2(column.right() + 1.0, column.center().y);
    let to = edge + vec2(tool_column_pitch(&h) * 1.5, 0.0);
    h.drag_at(edge);
    h.run_steps(2);
    h.hover_at(to);
    h.step();
    h.drop_at(to);
    h.run_steps(8);
    assert_eq!(toolbar_columns(h.state()).map(usize::from), Some(wrapped + 1), "a quick drag one tool column wider than the toolbar shows chooses that width");
}

/// An edge drag of the wrapped toolbar narrower than it shows, to a width still wider than the chosen one, never widens
/// the chosen width.
#[test]
fn a_narrower_edge_drag_of_a_wrapped_toolbar_never_widens_the_chosen_width() {
    use crate::panels::panel_docking::probe;

    // A window short enough that two chosen columns still wrap by at least two more.
    let size = vec2(1366.0, 360.0);
    let mut h = harness(size);
    h.get_by_label("Show in two columns").click();
    h.run_steps(8);
    let chosen = toolbar_columns(h.state()).expect("the toolbar column has steps");
    assert_eq!(chosen, 2, "the arrow chooses two columns");
    let wrapped = shown_columns(&h);
    assert!(wrapped >= usize::from(chosen) + 2, "the window makes the toolbar at least two columns wider than the chosen width ({wrapped})");
    let column = probe::dock_columns(&h.ctx).into_iter().min_by(|a, b| a.left().total_cmp(&b.left())).expect("the toolbar's column");
    let edge = egui::pos2(column.right() + 1.0, column.center().y);
    // One tool column less than the toolbar shows, still more than the chosen width.
    let to = edge - vec2(tool_column_pitch(&h), 0.0);
    h.drag_at(edge);
    h.hover_at(to);
    h.run_steps(4);
    h.drop_at(to);
    h.run_steps(8);
    let after = toolbar_columns(h.state()).expect("the toolbar column has steps");
    assert!(after <= chosen, "a narrower drag never widens the chosen width ({chosen} to {after}, at least {wrapped} columns shown)");
}

/// `ui.set dockWidth` names a model width: with the toolbar docked at the end edge, the request stores the same
/// workspace whether the window wraps the toolbar or not.
#[test]
fn a_dock_width_request_stores_the_same_widths_whether_the_end_toolbar_wraps_or_not() {
    use craft::behavior::dock::{DockEdge, Node};

    /// The end dock's columns as stored: width, iconic width and steps.
    fn end_widths(app: &PhotocraftApp) -> Vec<(Option<f32>, Option<f32>, Option<u16>)> {
        fn find(node: &Node<String>) -> Option<&Vec<craft::behavior::dock::Column<String>>> {
            match node {
                Node::Dock { side: DockEdge::End, columns, .. } => Some(columns),
                Node::Split { first, second, .. } => find(second).or_else(|| find(first)),
                _ => None,
            }
        }
        let layout = app.ui.docking.layout();
        layout
            .root
            .as_ref()
            .and_then(find)
            .map(|columns| columns.iter().map(|column| (column.width, column.iconic_width, column.steps)).collect())
            .unwrap_or_default()
    }

    let stored = |size: Vec2| {
        let mut h = harness(size);
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "window.panel.dock", json!({"panel": TOOLBAR, "column": true, "side": "end"}))
            .expect("dock the toolbar at the end edge");
        h.run_steps(8);
        let wraps = shown_columns(&h) > 1;
        let (req, _rx) = crate::control::ControlRequest::new("ui.set", json!({"dockWidth": 600.0}));
        crate::control::handle(h.state_mut(), &ctx, &req);
        h.run_steps(8);
        (wraps, end_widths(h.state()))
    };
    let (short_wraps, short) = stored(SHORT);
    let (tall_wraps, tall) = stored(vec2(SHORT.x, TALL.y));
    assert!(short_wraps && !tall_wraps, "the end toolbar wraps on the short window only");
    assert!(!short.is_empty(), "the end dock has columns");
    assert_eq!(short, tall, "the same dockWidth request stores the same end dock");
}
