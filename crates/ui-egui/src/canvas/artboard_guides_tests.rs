//! #8650: on an artboard document a guide inside a board runs only across that board, and only the active board's
//! guides show unless Preferences › Guides, Grid & Slices › Show Inactive Artboard Guides is on. A guide that is not
//! drawn takes no click. Guides on no board stay canvas guides across the view.

use craft::behavior::Axis;
use egui::{Color32, Modifiers};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::guide_select;
use crate::state::Tool;

const GUIDES: &str = "view.show.guides";
const CANVAS: &str = "view.show.canvasGuides";
const ARTBOARD: &str = "view.show.artboardGuides";
/// (Canvas Guides, Artboard Guides), each step a click on one menu entry from the default.
const KIND_STEPS: [(bool, bool); 5] = [(true, true), (true, false), (false, false), (false, true), (true, true)];

/// A 450 × 200 document with the Move tool and two boards side by side: A over x 0 to 200 and B over x 250 to 450,
/// both over y 0 to 200, with a gap between them. Returns the app and the boards' layers.
fn app() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 450, "height": 200})).unwrap();
    let a = board(&mut app, [0, 0, 200, 200]);
    let b = board(&mut app, [250, 0, 200, 200]);
    app.sync_views();
    app.ui.tool = Tool::Move;
    let boards = app.session.active().unwrap().doc.artboards().into_iter().map(|(_, _, board)| board.rect).collect::<Vec<_>>();
    assert_eq!(boards.len(), 2, "two boards");
    assert!(boards.iter().all(|r| r.x0 >= 0 && r.x1 <= 450 && r.y0 == 0 && r.y1 == 200), "the boards stay where they were placed: {boards:?}");
    (app, a, b)
}

fn board(app: &mut PhotocraftApp, rect: [i32; 4]) -> LayerId {
    let made = app.run("layer.new.artboard", json!({"rect": rect})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

fn guide(app: &mut PhotocraftApp, vertical: bool, position: f64) {
    let orientation = if vertical { "vertical" } else { "horizontal" };
    app.run("view.newGuide", json!({"orientation": orientation, "position": position})).unwrap();
}

fn show_inactive(app: &mut PhotocraftApp, on: bool) {
    app.run("prefs.set", json!({"path": "guidesGridAndSlices.showInactiveArtboardGuides", "value": on})).unwrap();
}

/// With `board` active and no guide selected, a Move-tool click at document point `(x, y)`: the position of the guide
/// it selected, as (vertical, position).
fn click_on(app: &mut PhotocraftApp, board: LayerId, x: f64, y: f64) -> Option<(bool, f64)> {
    app.run("layer.select", json!({"layer": board.0})).unwrap();
    click(app, x, y)
}

/// With no guide selected, a Move-tool click at document point `(x, y)`, as [`click_on`] reports it.
fn click(app: &mut PhotocraftApp, x: f64, y: f64) -> Option<(bool, f64)> {
    guide_select::clear(app);
    // Frames before the press pass egui's double-click delay: two clicks on one point would open Preferences.
    let delay = app.ctx().options(|o| o.input_options.max_double_click_delay);
    for _ in 0..(delay * 60.0).ceil() as usize + 1 {
        crate::canvas::testing::frame(app);
    }
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x, y }, Modifiers::NONE);
    let (vertical, index) = guide_select::selected(app)?;
    let guides = &app.session.active()?.doc.guides;
    let list = if vertical { &guides.vertical } else { &guides.horizontal };
    list.get(index).map(|position| (vertical, *position))
}

#[test]
fn only_the_active_boards_guides_take_clicks_unless_inactive_ones_are_shown() {
    let (mut app, a, b) = app();
    guide(&mut app, true, 100.0);
    guide(&mut app, true, 350.0);
    // In the gap between the boards: a canvas guide.
    guide(&mut app, true, 225.0);

    assert_eq!(click_on(&mut app, a, 100.0, 150.0), Some((true, 100.0)), "the active board's guide shows and takes the click");
    assert_eq!(click_on(&mut app, a, 350.0, 150.0), None, "the other board's guide is not drawn");
    assert_eq!(click_on(&mut app, b, 350.0, 150.0), Some((true, 350.0)), "it shows once its board is active");
    assert_eq!(click_on(&mut app, b, 100.0, 150.0), None, "and then the first board's guide is not drawn");
    for active in [a, b] {
        assert_eq!(click_on(&mut app, active, 225.0, 150.0), Some((true, 225.0)), "a guide on no board shows whichever board is active");
    }

    show_inactive(&mut app, true);
    assert_eq!(click_on(&mut app, a, 350.0, 150.0), Some((true, 350.0)), "Show Inactive Artboard Guides draws the other board's guide");
    assert_eq!(click_on(&mut app, b, 100.0, 150.0), Some((true, 100.0)));
    show_inactive(&mut app, false);
    assert_eq!(click_on(&mut app, a, 350.0, 150.0), None, "turning it off hides it again");
}

#[test]
fn a_boards_guide_runs_only_across_its_board() {
    let (mut app, a, b) = app();
    // Across both boards' height, so it belongs to the active one whichever that is.
    guide(&mut app, false, 100.0);
    assert_eq!(click_on(&mut app, a, 100.0, 100.0), Some((false, 100.0)), "on its board the guide takes the click");
    assert_eq!(click_on(&mut app, a, 225.0, 100.0), None, "in the gap beside its board there is no guide");
    assert_eq!(click_on(&mut app, a, 350.0, 100.0), None, "nor across the other board");
    assert_eq!(click_on(&mut app, b, 350.0, 100.0), Some((false, 100.0)), "with the other board active it runs across that one");
    assert_eq!(click_on(&mut app, b, 100.0, 100.0), None);
}

#[test]
fn with_no_board_active_every_guide_is_a_canvas_guide() {
    let (mut app, _, _) = app();
    guide(&mut app, true, 100.0);
    guide(&mut app, false, 100.0);
    app.run("select.deselectLayers", json!({})).unwrap();
    assert!(app.session.active().unwrap().active_layer.is_none(), "no layer, so no board, is active");
    assert_eq!(click(&mut app, 100.0, 150.0), Some((true, 100.0)), "a guide on a board still shows and takes the click");
    app.run("select.deselectLayers", json!({})).unwrap();
    assert_eq!(click(&mut app, 225.0, 100.0), Some((false, 100.0)), "and it runs beyond its board, as a canvas guide");
    app.run("select.deselectLayers", json!({})).unwrap();
    guide(&mut app, true, 350.0);
    assert_eq!(click(&mut app, 350.0, 150.0), Some((true, 350.0)), "a guide just placed on a board shows too");
}

#[test]
fn a_selected_guide_that_a_board_switch_hides_is_no_longer_selected() {
    let (mut app, a, b) = app();
    guide(&mut app, true, 100.0);
    assert_eq!(click_on(&mut app, a, 100.0, 150.0), Some((true, 100.0)));
    app.run("layer.select", json!({"layer": b.0})).unwrap();
    crate::canvas::testing::frame(&mut app);
    assert_eq!(guide_select::selected(&app), None, "the guide is hidden with its board inactive");
    assert_eq!(guide_select::delete_selected(&mut app), Ok(false));
    assert_eq!(app.session.active().unwrap().doc.guides.vertical, vec![100.0], "the hidden guide is not deleted");
    app.run("layer.select", json!({"layer": a.0})).unwrap();
    assert_eq!(guide_select::selected(&app), Some((true, 0)), "it is selected again once its board is active");

    show_inactive(&mut app, true);
    app.run("layer.select", json!({"layer": b.0})).unwrap();
    assert_eq!(guide_select::selected(&app), Some((true, 0)), "a shown inactive guide stays selected");
    show_inactive(&mut app, false);
    assert_eq!(guide_select::selected(&app), None, "turning the preference off hides it and its selection");
}

/// Clicks the View › Show entry `id` unless it already is `on`.
fn set_shown(app: &mut PhotocraftApp, id: &str, on: bool) {
    if crate::view_cmds::checked(app, id) != Some(on) {
        let ctx = app.ctx().clone();
        crate::menus::invoke(app, &ctx, id, json!({})).unwrap();
    }
    assert_eq!(crate::view_cmds::checked(app, id), Some(on), "{id}");
}

fn set_kinds(app: &mut PhotocraftApp, canvas: bool, artboard: bool) {
    set_shown(app, CANVAS, canvas);
    set_shown(app, ARTBOARD, artboard);
}

/// Whether a snapping drag has a target on the vertical line `x`.
fn pulls(app: &PhotocraftApp, x: f64) -> bool {
    crate::snap_ui::canvas_targets(app, 0, None).nearest(Axis::Y, x + 0.5, 1.0).is_some_and(|target| target.position == x)
}

/// #26787: with a guide of each kind on two boards, each View › Show entry decides alone whether its kind takes clicks
/// and pulls, and Guides is checked while either shows.
#[test]
fn canvas_guides_and_artboard_guides_each_control_their_own_kind() {
    let (mut app, a, b) = app();
    guide(&mut app, true, 140.0);
    guide(&mut app, true, 310.0);
    // In the gap between the boards: a canvas guide.
    guide(&mut app, true, 230.0);
    for (canvas, artboard) in KIND_STEPS {
        set_kinds(&mut app, canvas, artboard);
        let state = format!("Canvas Guides {canvas}, Artboard Guides {artboard}");
        assert_eq!(crate::view_cmds::checked(&app, GUIDES), Some(canvas || artboard), "{state}");
        for (board, own) in [(a, 140.0), (b, 310.0)] {
            assert_eq!(click_on(&mut app, board, own, 150.0), artboard.then_some((true, own)), "{state}: the board's guide");
            assert_eq!(click_on(&mut app, board, 230.0, 150.0), canvas.then_some((true, 230.0)), "{state}: the canvas guide");
            assert_eq!((pulls(&app, 230.0), pulls(&app, own)), (canvas, artboard), "{state}: what pulls");
        }
    }

    // Extras hides both kinds without changing either entry.
    app.ui.view.extras = false;
    assert_eq!((click_on(&mut app, a, 140.0, 150.0), click_on(&mut app, a, 230.0, 150.0)), (None, None));
    assert!(!pulls(&app, 140.0) && !pulls(&app, 230.0));
}

#[test]
fn each_kind_is_painted_only_while_its_entry_is_on() {
    let (mut app, a, _) = app();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 140, "color": "#bc254d"})).unwrap();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 230, "color": "#2dbc49"})).unwrap();
    app.run("layer.select", json!({"layer": a.0})).unwrap();
    for (canvas, artboard) in KIND_STEPS {
        set_kinds(&mut app, canvas, artboard);
        let shapes = super::guide_dashed_style_tests::draw(&mut app);
        let painted = |color| super::guide_dashed_style_tests::paints(&shapes, color);
        let seen = (painted(Color32::from_rgb(0x2d, 0xbc, 0x49)), painted(Color32::from_rgb(0xbc, 0x25, 0x4d)));
        assert_eq!(seen, (canvas, artboard), "Canvas Guides {canvas}, Artboard Guides {artboard}");
    }
}

#[test]
fn artboard_guides_left_out_of_extras_show_with_extras_off() {
    let (mut app, a, _) = app();
    guide(&mut app, true, 140.0);
    guide(&mut app, true, 230.0);
    let ctx = app.ctx().clone();
    assert_eq!(click_on(&mut app, a, 230.0, 150.0), Some((true, 230.0)));
    crate::menus::invoke(&mut app, &ctx, "view.show.showExtrasOptions", json!({"artboard_guides": false})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "view.extras", json!({})).unwrap();
    assert_eq!(guide_select::selected(&app), None, "a hidden guide does not stay selected");
    assert_eq!(click_on(&mut app, a, 140.0, 150.0), Some((true, 140.0)), "left out of Extras, the board's guide stays");
    assert_eq!(click_on(&mut app, a, 230.0, 150.0), None, "Extras hides the canvas guide");
    // A new guide does not turn on the Show item of a kind Extras hides.
    set_shown(&mut app, CANVAS, false);
    crate::canvas::rulers::run_adding_guides(&mut app, "view.newGuide", json!({"orientation": "vertical", "position": 235})).unwrap();
    assert!(!app.ui.view.show.canvas_guides);
}

/// The entries keep their guides while no board is active, though every guide then looks like a canvas guide.
#[test]
fn with_no_board_active_a_boards_guide_still_follows_artboard_guides() {
    let (mut app, _, _) = app();
    guide(&mut app, true, 140.0);
    guide(&mut app, true, 230.0);
    for (canvas, artboard) in KIND_STEPS {
        set_kinds(&mut app, canvas, artboard);
        for (x, shown) in [(140.0, artboard), (230.0, canvas)] {
            app.run("select.deselectLayers", json!({})).unwrap();
            assert_eq!(click(&mut app, x, 150.0), shown.then_some((true, x)), "Canvas Guides {canvas}, Artboard Guides {artboard}: x {x}");
        }
    }
}
