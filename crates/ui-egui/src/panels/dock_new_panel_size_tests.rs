//! A panel newly docked below or beside the documents starts small instead of taking a share of their room (#28298).

use super::*;
use egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// An app in the default workspace that draws nothing: the start sizes are part of the layout.
fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Default::default())
}

fn invoke(app: &mut PhotocraftApp, command: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, command, params).unwrap_or_else(|error| panic!("{command}: {error}"));
}

fn change(app: &mut PhotocraftApp, action: Action<String>) {
    invoke(app, "window.panel.layout", json!({"action": action}));
}

/// The size the layout gives the column of `panel`, or its side of the split beside the documents. `None`: a share of
/// the room, or a column's default width.
fn size(app: &PhotocraftApp, panel: &str) -> Option<f32> {
    let layout = app.ui.docking.layout();
    let place = layout.place(&panel.to_owned()).unwrap_or_else(|| panic!("{panel} is in the layout"));
    let PanelPlace::Node(path) = &place else { return layout.column(&place).expect("docked in a column").width };
    let (&second, split) = path.split_last().expect("beside the documents");
    match node_at(layout.root.as_ref().expect("the main window"), split) {
        Some(Node::Split { size: SplitSize::FixedFirst(size), .. }) if !second => Some(*size),
        Some(Node::Split { size: SplitSize::FixedSecond(size), .. }) if second => Some(*size),
        _ => None,
    }
}

fn dock_beside_documents(app: &mut PhotocraftApp, panel: &str, side: DockSide) {
    let placement = json!(DockPlacement::<String>::Edge(side));
    invoke(app, "window.panel.move", json!({"panel": panel, "anchor": CANVAS, "placement": placement}));
}

/// Paths and Channels take their least height below the documents, by either placement, and a panel without a measured
/// height still takes its share of the room.
#[test]
fn paths_and_channels_start_at_their_least_height_below_the_documents() {
    let least = registry::row_height("paths");
    assert!(least.is_some());
    let mut a = app();
    dock_beside_documents(&mut a, "paths", DockSide::Bottom);
    assert_eq!(size(&a, "paths"), least, "by the edge");
    let mut a = app();
    invoke(&mut a, "window.panel.move", json!({"panel": "channels", "anchor": CANVAS, "zone": "bottom"}));
    assert_eq!(size(&a, "channels"), least, "by the zone");
    let mut a = app();
    dock_beside_documents(&mut a, "history", DockSide::Bottom);
    assert_eq!(size(&a, "history"), None, "History has no least height, so it takes a share of the room, not Paths' {least:?}");
}

/// Drags the tab `label` to `to` and releases it there.
fn drag_tab(h: &mut AppHarness, label: &str, to: Pos2) {
    let tab = h.query_all_by_label(label).find(|node| node.accesskit_node().role() == egui::accesskit::Role::Tab);
    let from = tab.expect("the panel's tab shows").rect().center();
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(button(from, true));
    h.run_steps(1);
    for step in 1..=6 {
        h.event(Event::PointerMoved(from.lerp(to, step as f32 / 6.0)));
        h.run_steps(2);
    }
    h.event(button(to, false));
    h.run_steps(6);
}

/// A dragged tab released at the window's bottom edge starts as small as one the command docks.
#[test]
fn a_tab_dropped_at_the_bottom_edge_starts_small() {
    let mut h: AppHarness = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).expect("set the fixture's language");
        app.run("file.new", json!({"width": 400, "height": 300})).expect("open a test document");
        invoke(&mut app, "window.panel.activate", json!({"panel": "paths"}));
        app
    });
    h.run_steps(8);
    let canvas = h.state().last_canvas_rect;
    drag_tab(&mut h, "Paths", pos2(canvas.center().x, 896.0));
    let layout = h.state().ui.docking.layout();
    assert!(matches!(layout.place(&"paths".to_owned()), Some(PanelPlace::Node(_))), "{layout:?}");
    let shown = probe::group_rect(&h, "paths").expect("Paths is drawn").height();
    let least = registry::row_height("paths").expect("Paths has a start height");
    assert!((shown - least).abs() <= 2.0, "{shown}, not {least}");
}

#[test]
fn the_timeline_opens_low() {
    let least = registry::row_height("timeline");
    assert!(least.is_some());
    let mut a = app();
    invoke(&mut a, "window.panel.timeline", json!({"show": true}));
    assert_eq!(size(&a, "timeline"), least);
}

/// Beside the documents, or in a new column between them and the toolbar, a panel starts narrow. The dock at the other
/// side keeps its width.
#[test]
fn a_panel_beside_the_documents_starts_narrow() {
    let edge = |side| json!({"anchor": CANVAS, "placement": DockPlacement::<String>::Edge(side)});
    let places = [edge(DockSide::Start), edge(DockSide::End), json!({"anchor": TOOLBAR, "zone": "right"}), json!({"anchor": CANVAS, "zone": "left"})];
    for place in places {
        let mut a = app();
        let color = size(&a, "color");
        let mut params = place.clone();
        params["panel"] = json!("paths");
        invoke(&mut a, "window.panel.move", params);
        assert_eq!(size(&a, "paths"), Some(registry::SIDE_WIDTH), "at {place}");
        assert_eq!(size(&a, "color"), color, "at {place}: the right dock keeps its width");
    }
}

/// A floating window, or a panel alone in a resized column, docks in a new column at the width it had; a panel taken
/// out of a resized column that stays starts narrow.
#[test]
fn a_new_column_keeps_the_width_its_panel_brings() {
    let to = || Target::at(TOOLBAR.to_owned(), DockPlacement::column(true));
    let paths = || "paths".to_owned();
    for action in [Action::move_window(paths(), to()), Action::move_panel(paths(), to())] {
        let mut a = app();
        invoke(&mut a, "window.panel.float", json!({"panel": "paths", "x": 500, "y": 120, "width": 400, "height": 300}));
        change(&mut a, action);
        assert_eq!(size(&a, "paths"), Some(400.0), "from a floating window");
    }

    let mut a = app();
    change(&mut a, Action::move_panel(paths(), to()));
    change(&mut a, Action::resize_column(paths(), 330.0));
    change(&mut a, Action::move_group(paths(), Target::at("color".to_owned(), DockPlacement::column(false))));
    assert_eq!(size(&a, "paths"), Some(330.0), "alone in its column");

    let mut a = app();
    change(&mut a, Action::resize_column(paths(), 420.0));
    change(&mut a, Action::move_panel(paths(), to()));
    assert_eq!(size(&a, "paths"), Some(registry::SIDE_WIDTH), "out of a column that stays");
}

/// The toolbar's column is as wide as its tools wherever it docks.
#[test]
fn the_toolbar_keeps_its_own_width_in_a_new_column() {
    let mut a = app();
    invoke(&mut a, "window.panel.dock", json!({"panel": TOOLBAR, "side": "end"}));
    let layout = a.ui.docking.layout();
    let column = layout.place(&TOOLBAR.to_owned()).and_then(|place| layout.column(&place)).expect("docked in a column");
    assert!(column.steps.is_some() && column.width.is_none(), "{column:?}");
}

/// A panel that was resized below or beside the documents, closed and opened again has its last size.
#[test]
fn a_reopened_panel_has_its_last_size() {
    for (side, last) in [(DockSide::Bottom, 260.0), (DockSide::Start, 330.0)] {
        let mut a = app();
        dock_beside_documents(&mut a, "paths", side);
        let action = match a.ui.docking.layout().place(&"paths".to_owned()) {
            Some(PanelPlace::Node(path)) => {
                let (&second, split) = path.split_last().expect("beside the documents");
                Action::resize_split(split.to_vec(), if second { SplitSize::FixedSecond(last) } else { SplitSize::FixedFirst(last) })
            }
            _ => Action::resize_column("paths".to_owned(), last),
        };
        change(&mut a, action);
        assert_eq!(size(&a, "paths"), Some(last), "{side:?}");
        invoke(&mut a, "window.panel.close", json!({"panel": "paths"}));
        invoke(&mut a, "window.panel.activate", json!({"panel": "paths"}));
        assert_eq!(size(&a, "paths"), Some(last), "{side:?}: opened again");
    }
}
