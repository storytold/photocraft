//! A panel newly docked below or beside the documents starts small instead of taking a share of their room (#28298).

use super::*;
use egui::{Event, Modifiers, PointerButton, Pos2, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn harness(size: Vec2) -> AppHarness {
    let mut h = Harness::builder().with_size(size).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).expect("set the fixture's language");
        app.run("file.new", json!({"width": 400, "height": 300})).expect("open a test document");
        app
    });
    h.run_steps(8);
    h
}

fn invoke(h: &mut AppHarness, command: &str, params: Value) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, params).unwrap_or_else(|error| panic!("{command}: {error}"));
    h.run_steps(6);
}

/// The size of the tab group holding `panel`, as drawn.
fn shown(h: &AppHarness, panel: &str) -> Vec2 {
    probe::group_rect(h, panel).unwrap_or_else(|| panic!("{panel} is drawn")).size()
}

fn dock_beside_documents(h: &mut AppHarness, panel: &str, side: DockSide) {
    let placement = json!(DockPlacement::<String>::Edge(side));
    invoke(h, "window.panel.move", json!({"panel": panel, "anchor": CANVAS, "placement": placement}));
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

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 2.0
}

/// Paths and Channels take their least height below the documents in a low and a high window, by either placement, and
/// a panel without a measured height still takes its share of the room.
#[test]
fn paths_and_channels_start_at_their_least_height_below_the_documents() {
    for panel in ["paths", "channels"] {
        let mut heights = Vec::new();
        for window in [vec2(1440.0, 900.0), vec2(1440.0, 1300.0)] {
            let mut h = harness(window);
            dock_beside_documents(&mut h, panel, DockSide::Bottom);
            heights.push(shown(&h, panel).y);
            let mut h = harness(window);
            invoke(&mut h, "window.panel.move", json!({"panel": panel, "anchor": CANVAS, "zone": "bottom"}));
            heights.push(shown(&h, panel).y);
        }
        assert!(heights.iter().all(|height| near(*height, 140.0)), "{panel}: {heights:?}");
    }
    let share = |window: Vec2| {
        let mut h = harness(window);
        dock_beside_documents(&mut h, "history", DockSide::Bottom);
        shown(&h, "history").y
    };
    assert!(share(vec2(1440.0, 1300.0)) > share(vec2(1440.0, 900.0)) + 50.0);
}

/// A dragged tab released at the window's bottom edge starts as small as one the command docks.
#[test]
fn a_tab_dropped_at_the_bottom_edge_starts_small() {
    let mut h = harness(vec2(1440.0, 900.0));
    invoke(&mut h, "window.panel.activate", json!({"panel": "paths"}));
    let canvas = h.state().last_canvas_rect;
    drag_tab(&mut h, "Paths", pos2(canvas.center().x, 896.0));
    let layout = h.state().ui.docking.layout();
    assert!(matches!(layout.place(&"paths".to_owned()), Some(PanelPlace::Node(_))), "{layout:?}");
    assert!(near(shown(&h, "paths").y, 140.0), "{:?}", shown(&h, "paths"));
}

#[test]
fn the_timeline_opens_low() {
    let mut h = harness(vec2(1440.0, 900.0));
    invoke(&mut h, "window.panel.timeline", json!({"show": true}));
    assert!(near(shown(&h, "timeline").y, 154.0), "{:?}", shown(&h, "timeline"));
}

/// Beside the documents, or in a new column between them and the toolbar, a panel starts narrow, or at its own least
/// width where that is larger. The dock at the other side keeps its width.
#[test]
fn a_panel_beside_the_documents_starts_narrow() {
    let edge = |side| json!({"anchor": CANVAS, "placement": DockPlacement::<String>::Edge(side)});
    let places = [edge(DockSide::Start), edge(DockSide::End), json!({"anchor": TOOLBAR, "zone": "right"}), json!({"anchor": CANVAS, "zone": "left"})];
    for place in places {
        for panel in ["paths", "layers"] {
            let mut h = harness(vec2(1440.0, 900.0));
            let color = shown(&h, "color").x;
            let mut params = place.clone();
            params["panel"] = json!(panel);
            invoke(&mut h, "window.panel.move", params);
            let expected = if panel == "layers" { DockSpecs::of(h.state()).layers_min_width.max(238.0) } else { 238.0 };
            let width = shown(&h, panel).x;
            assert!((width - expected).abs() <= 6.0, "{panel} at {place}: {width}, not {expected}");
            assert!(near(shown(&h, "color").x, color), "{panel} at {place}: the right dock keeps its width");
        }
    }
}

/// A floating window, or a panel alone in a resized column, docks in a new column at the width it had; a panel taken
/// out of a resized column that stays starts narrow.
#[test]
fn a_new_column_keeps_the_width_its_panel_brings() {
    let dock_left = |h: &mut AppHarness, kind: &str| {
        let to = Target::at(TOOLBAR.to_owned(), DockPlacement::column(true));
        let action = match kind {
            "window" => Action::move_window("paths".to_owned(), to),
            "group" => Action::move_group("paths".to_owned(), to),
            _ => Action::move_panel("paths".to_owned(), to),
        };
        invoke(h, "window.panel.layout", json!({"action": action}));
    };
    for kind in ["window", "group", "panel"] {
        let mut h = harness(vec2(1440.0, 900.0));
        invoke(&mut h, "window.panel.float", json!({"panel": "paths", "x": 500, "y": 120, "width": 400, "height": 300}));
        dock_left(&mut h, kind);
        let width = shown(&h, "paths").x;
        assert!((width - 400.0).abs() <= 6.0, "{kind} from a floating window: {width}");
    }

    let mut h = harness(vec2(1440.0, 900.0));
    dock_left(&mut h, "panel");
    invoke(&mut h, "window.panel.layout", json!({"action": Action::resize_column("paths".to_owned(), 330.0)}));
    let before = shown(&h, "paths").x;
    invoke(
        &mut h,
        "window.panel.layout",
        json!({"action": Action::move_group("paths".to_owned(), Target::at("color".to_owned(), DockPlacement::column(false)))}),
    );
    assert!(near(shown(&h, "paths").x, before), "alone in its column: {} after {before}", shown(&h, "paths").x);

    let mut h = harness(vec2(1440.0, 900.0));
    invoke(&mut h, "window.panel.layout", json!({"action": Action::resize_column("paths".to_owned(), 420.0)}));
    dock_left(&mut h, "panel");
    let width = shown(&h, "paths").x;
    assert!((width - 238.0).abs() <= 6.0, "out of a column that stays: {width}");
}

/// The toolbar's column is as wide as its tools wherever it docks.
#[test]
fn the_toolbar_keeps_its_own_width_in_a_new_column() {
    let mut h = harness(vec2(1440.0, 900.0));
    invoke(&mut h, "window.panel.dock", json!({"panel": TOOLBAR, "side": "end"}));
    let layout = h.state().ui.docking.layout();
    let column = layout.place(&TOOLBAR.to_owned()).and_then(|place| layout.column(&place)).expect("docked in a column");
    assert!(column.steps.is_some() && column.width.is_none(), "{column:?}");
}

/// A panel that was resized below or beside the documents, closed and opened again has its last size.
#[test]
fn a_reopened_panel_has_its_last_size() {
    for (side, size) in [(DockSide::Bottom, 260.0), (DockSide::Start, 330.0)] {
        let mut h = harness(vec2(1440.0, 900.0));
        dock_beside_documents(&mut h, "paths", side);
        let extent = |h: &AppHarness| if side == DockSide::Bottom { shown(h, "paths").y } else { shown(h, "paths").x };
        let place = h.state().ui.docking.layout().place(&"paths".to_owned());
        let action = match place {
            Some(PanelPlace::Node(path)) => {
                let (&second, split) = path.split_last().expect("beside the documents");
                Action::resize_split(split.to_vec(), if second { SplitSize::FixedSecond(size) } else { SplitSize::FixedFirst(size) })
            }
            _ => Action::resize_column("paths".to_owned(), size),
        };
        invoke(&mut h, "window.panel.layout", json!({"action": action}));
        assert!(near(extent(&h), size), "{side:?}: {}", extent(&h));
        invoke(&mut h, "window.panel.close", json!({"panel": "paths"}));
        invoke(&mut h, "window.panel.activate", json!({"panel": "paths"}));
        assert!(near(extent(&h), size), "{side:?}: {}", extent(&h));
    }
}
