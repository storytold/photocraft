//! #28543: the Move tool's layer marquee selects the layers it touches while it is dragged, as measured in the
//! reference application, not only on release.

use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// A white document whose layers A (20,20-50,50), B (80,20-110,50) and C (150,100-180,130) lie apart, with the Move tool
/// and Auto-Select on.
fn app(background: &str) -> (Box<PhotocraftApp>, [LayerId; 3]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 150, "background": background})).unwrap();
    let layers = [[20, 20], [80, 20], [150, 100]].map(|[x, y]| {
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": x, "y": y, "width": 30, "height": 30})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.session.active().unwrap().active_layer.unwrap()
    });
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    app.ui.tool_options.move_target = "layer".into();
    (app, layers)
}

fn select(app: &mut PhotocraftApp, layer: LayerId) {
    app.run("layer.select", json!({"layer": layer.0})).unwrap();
}

fn selected(app: &PhotocraftApp) -> Vec<LayerId> {
    app.session.active().unwrap().selected_layers().to_vec()
}

fn down(app: &mut PhotocraftApp, [x, y]: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, mods);
}

/// Moves the pointer to `to` with the button down and returns the layers selected then.
fn drag(app: &mut PhotocraftApp, [x, y]: [f64; 2], mods: Modifiers) -> Vec<LayerId> {
    tool_event(app, ToolEvent::Move { x, y, pressure: 1.0 }, mods);
    selected(app)
}

const START: [f64; 2] = [5.0, 5.0];
const NOTHING: [f64; 2] = [12.0, 12.0];
const OVER_A: [f64; 2] = [60.0, 60.0];
const OVER_A_B: [f64; 2] = [120.0, 60.0];

#[test]
fn the_selection_follows_the_box_as_it_grows_and_shrinks() {
    let (mut app, [a, b, c]) = app("white");
    select(&mut app, c);
    let (doc, steps) = (app.session.active().unwrap().doc.clone(), app.session.active().unwrap().history.past_len());
    down(&mut app, START, Modifiers::NONE);
    assert_eq!(drag(&mut app, OVER_A_B, Modifiers::NONE), [a, b]);
    assert_eq!(drag(&mut app, OVER_A, Modifiers::NONE), [a], "a smaller box drops B");
    assert_eq!(drag(&mut app, NOTHING, Modifiers::NONE), [], "back on empty canvas");
    assert_eq!(drag(&mut app, OVER_A_B, Modifiers::NONE), [a, b]);
    tool_event(&mut app, ToolEvent::Up { x: OVER_A[0], y: OVER_A[1] }, Modifiers::NONE);
    assert_eq!(selected(&app), [a], "the box at the release counts");
    let st = app.session.active().unwrap();
    assert_eq!(st.history.past_len(), steps, "no history step");
    assert_eq!(st.doc, doc, "nothing moved");
}

#[test]
fn shift_keeps_the_layers_selected_before_while_the_box_shrinks() {
    let (mut app, [a, b, c]) = app("white");
    select(&mut app, c);
    down(&mut app, START, Modifiers::SHIFT);
    assert_eq!(drag(&mut app, OVER_A_B, Modifiers::SHIFT), [a, b, c]);
    assert_eq!(drag(&mut app, OVER_A, Modifiers::SHIFT), [a, c]);
    assert_eq!(drag(&mut app, NOTHING, Modifiers::SHIFT), [c]);
    let st = app.session.active().unwrap();
    assert_eq!(st.active_layer, Some(c), "the active layer comes back with the selection");
}

/// A box begun on transparency that ends on nothing keeps the selection it began with, as before the live selection,
/// also when it touched a layer on the way.
#[test]
fn a_box_from_transparency_back_on_nothing_leaves_the_selection_as_it_was() {
    let (mut app, [a, _, c]) = app("transparent");
    select(&mut app, c);
    down(&mut app, START, Modifiers::NONE);
    assert_eq!(drag(&mut app, OVER_A, Modifiers::NONE), [a]);
    // Back over the press point, where the box has no area.
    drag(&mut app, START, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: START[0], y: START[1] }, Modifiers::NONE);
    assert_eq!(selected(&app), [c]);
}

/// However many moves a drag has, an action being recorded gets one selection step: the box it ended with.
#[test]
fn a_drag_is_one_recorded_step() {
    let (mut app, _) = app("transparent");
    let before = app.session.journal.len();
    down(&mut app, START, Modifiers::NONE);
    for to in [OVER_A, OVER_A_B, OVER_A] {
        drag(&mut app, to, Modifiers::NONE);
    }
    assert_eq!(app.session.journal.len(), before, "nothing is recorded while the button is down");
    tool_event(&mut app, ToolEvent::Up { x: OVER_A[0], y: OVER_A[1] }, Modifiers::NONE);
    let steps = &app.session.journal[before..];
    assert_eq!(steps.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["layer.selectInRect"]);
    assert_eq!(steps[0].1["width"], json!(OVER_A[0] - START[0] + 2.0), "the box of the release, which reaches one pixel further on each side");
}

/// The app's canvas in a window, so keys and the transform box take their real path.
fn window(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(vec2(1000.0, 800.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    h
}

fn point(h: &mut Harness<'static, Box<PhotocraftApp>>, at: [f64; 2], pressed: Option<bool>) {
    let pos = crate::canvas::testing::to_screen(h.state_mut(), at);
    h.hover_at(pos);
    if let Some(pressed) = pressed {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(2);
}

#[test]
fn escape_keeps_the_layers_the_box_touched() {
    let (mut app, [a, b, _]) = app("white");
    select(&mut app, b);
    let mut h = window(app);
    point(&mut h, START, Some(true));
    point(&mut h, OVER_A, None);
    assert_eq!(selected(h.state()), [a]);
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.state().layer_box.is_none(), "Escape ends the box");
    assert_eq!(selected(h.state()), [a]);
    // The button is still down: the drag is over all the same.
    point(&mut h, OVER_A_B, None);
    point(&mut h, OVER_A_B, Some(false));
    assert_eq!(selected(h.state()), [a]);
}

#[test]
fn the_transform_box_follows_the_box_during_the_drag() {
    let (mut app, [_, _, c]) = app("white");
    app.ui.tool_options.move_show_transform = true;
    app.ui.panels.context_task_bar = false;
    select(&mut app, c);
    let mut h = window(app);
    // The box as the canvas draws it: its control is in the accessibility tree only while it is shown.
    let drawn = |h: &Harness<'static, Box<PhotocraftApp>>| {
        use egui_kittest::kittest::Queryable as _;
        h.query_all_by_label_contains("Transform controls").next().is_some()
    };
    let frame = |h: &Harness<'static, Box<PhotocraftApp>>| crate::canvas::transform_controls_frame(h.state()).map(|r| [r.x0, r.y0, r.x1, r.y1]);
    point(&mut h, START, Some(true));
    point(&mut h, OVER_A, None);
    assert_eq!(frame(&h), Some([20.0, 20.0, 50.0, 50.0]), "round A");
    assert!(drawn(&h), "drawn while the button is down");
    point(&mut h, OVER_A_B, None);
    assert_eq!(frame(&h), Some([20.0, 20.0, 110.0, 50.0]), "round A and B");
    point(&mut h, NOTHING, None);
    assert_eq!(frame(&h), None);
    assert!(!drawn(&h));
    // Released on a corner of the box it drew: the drag stays the marquee's.
    point(&mut h, [50.0, 50.0], None);
    point(&mut h, [50.0, 50.0], Some(false));
    assert!(h.state().ui.transform.is_none(), "no Free Transform session");
    assert!(drawn(&h));
}
