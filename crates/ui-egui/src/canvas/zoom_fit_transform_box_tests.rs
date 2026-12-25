//! #27773: Fit on Screen shows the transform box along with the canvas, so the handles of a layer larger than the
//! canvas can be reached: with Free Transform open, and with the Move tool's Show Transform Controls.

use craft::behavior::CanvasView;
use craft::behavior::kurbo::Point;
use craft::ui::canvas::{ViewCommands, ViewRequest};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_windows::{active_key, view_mut, view_of, views_of};
use crate::canvas::testing::{ctx, shown, view, window};
use crate::state::{Tool, ViewKey};

/// An 800 x 500 document whose layer covers 2400 x 1500 from its top-left corner, on the Move tool with Show Transform
/// Controls as `controls`.
fn app(controls: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("prefs.set", json!({"path": "general.animatedZoom", "value": false})).unwrap();
    window(&mut app, egui::vec2(1400.0, 900.0));
    app.run("file.new", json!({"width": 2400, "height": 1500})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#28a046"})).unwrap();
    app.run("image.canvasSize", json!({"width": 800, "height": 500, "anchor": "topLeft"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_show_transform = controls;
    shown(&mut app);
    app
}

fn invoke(app: &mut PhotocraftApp, id: &str) {
    let context = ctx(app);
    crate::menus::invoke(app, &context, id, json!({})).unwrap();
    shown(app);
}

fn fitted(app: &mut PhotocraftApp) -> CanvasView {
    invoke(app, "view.fitOnScreen");
    view(app).expect("the canvas shows the document")
}

fn shows(view: &CanvasView, corners: &[[f64; 2]]) -> bool {
    corners.iter().all(|&[x, y]| view.rect.contains(view.to_screen(Point::new(x, y))))
}

const LAYER: [[f64; 2]; 4] = [[0.0, 0.0], [2400.0, 0.0], [2400.0, 1500.0], [0.0, 1500.0]];

#[test]
fn fit_on_screen_shows_every_handle_of_an_open_free_transform() {
    let mut app = app(false);
    let canvas = fitted(&mut app);
    assert!(!shows(&canvas, &LAYER), "without a box the canvas alone is fitted");
    invoke(&mut app, "edit.freeTransform");
    assert!((view(&app).unwrap().zoom - canvas.zoom).abs() < 1e-6, "opening the box leaves the zoom");
    let boxed = fitted(&mut app);
    assert!(shows(&boxed, &LAYER), "every corner of the box is on screen");
    let middle = |v: &CanvasView| v.to_screen(Point::new(400.0, 250.0));
    assert!((middle(&boxed) - middle(&canvas)).length() <= 1.0, "the canvas stays centred: {:?}, {:?}", middle(&boxed), middle(&canvas));
}

#[test]
fn fit_on_screen_follows_the_box_as_it_was_turned() {
    let mut app = app(false);
    invoke(&mut app, "edit.freeTransform");
    let upright = fitted(&mut app);
    let context = ctx(&app);
    crate::menus::invoke(&mut app, &context, "edit.transform.rotate90Cw", json!({})).unwrap();
    shown(&mut app);
    let quad = app.ui.transform.as_ref().expect("the box stays open").quad_array();
    let turned = fitted(&mut app);
    assert!(shows(&turned, &quad), "every corner of the turned box is on screen: {quad:?}");
    assert!(turned.zoom < upright.zoom, "the turned box reaches further down");
}

#[test]
fn fit_on_screen_shows_the_move_tools_transform_controls() {
    let mut app = app(true);
    assert!(shows(&fitted(&mut app), &LAYER), "every corner of the controls is on screen");
}

/// A large layer's warp leaves its box open while it commits in the background, also after a switch to another document.
#[test]
fn fit_on_screen_ignores_the_box_of_another_document() {
    let mut app = app(false);
    app.run("file.new", json!({"width": 800, "height": 500})).unwrap();
    app.sync_views();
    shown(&mut app);
    let alone = fitted(&mut app);
    assert!(app.session.set_active(0));
    invoke(&mut app, "edit.freeTransform");
    assert!(app.session.set_active(1));
    let other = fitted(&mut app);
    assert!(app.ui.transform.is_some(), "the box is still open on its own document");
    assert_eq!(other.zoom, alone.zoom, "the document without the box is fitted alone");
}

/// A box inside the canvas is in view with the canvas, so the fit is the canvas's own.
#[test]
fn a_box_inside_the_canvas_leaves_the_fit_as_it_was() {
    let mut app = app(false);
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 300, "height": 200})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#28a046"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let alone = fitted(&mut app);
    invoke(&mut app, "edit.freeTransform");
    let boxed = fitted(&mut app);
    assert!(app.ui.transform.is_some(), "the box is open");
    assert_eq!(boxed.zoom, alone.zoom);
}

/// Opens a second view of the document beside the first: the front view's key, then the other's.
fn two_views(app: &mut PhotocraftApp) -> (ViewKey, ViewKey) {
    invoke(app, "window.arrange.newWindowForDocument");
    invoke(app, "window.arrange.twoUpVertical");
    let front = active_key(app).expect("a document is open");
    let other = views_of(app, front.doc).into_iter().find(|key| *key != front).expect("the document has two views");
    (front, other)
}

/// The zoom the view of `key` comes to with Fit on Screen.
fn fit(app: &mut PhotocraftApp, key: ViewKey) -> f32 {
    view_mut(app, key).expect("the view is kept").request(ViewCommands::FitOnScreen);
    shown(app);
    view_of(app, key).expect("the view is kept").zoom
}

/// Window > Arrange > New Window for Document: only the document's front view draws an open Free Transform's box, so the
/// other one fits the canvas alone.
#[test]
fn fit_on_screen_in_a_view_without_the_box_shows_the_canvas_alone() {
    let mut app = app(false);
    let (front, other) = two_views(&mut app);
    let (front_alone, other_alone) = (fit(&mut app, front), fit(&mut app, other));
    invoke(&mut app, "edit.freeTransform");
    assert!(app.ui.transform.is_some(), "the box is open");
    assert_eq!(fit(&mut app, other), other_alone, "the view without the box");
    assert!(fit(&mut app, front) < front_alone, "the view that draws the box zooms out to it");
}

/// The Move tool's controls are drawn in every view of the document, so another view fits them too, until Free Transform
/// opens its box on the front view alone.
#[test]
fn fit_on_screen_in_another_view_shows_the_move_tools_controls() {
    let mut app = app(false);
    let (_, other) = two_views(&mut app);
    let alone = fit(&mut app, other);
    app.ui.tool_options.move_show_transform = true;
    shown(&mut app);
    assert!(fit(&mut app, other) < alone, "the other view zooms out to the controls it draws");
    invoke(&mut app, "edit.freeTransform");
    assert!(app.ui.transform.is_some(), "the box is open");
    assert_eq!(fit(&mut app, other), alone, "the view without the box");
}

/// The fit a document opens with (and its settle refit) is the app's, not the user's: it shows the canvas alone, whether
/// or not the Move tool's controls are on.
#[test]
fn the_opening_fit_shows_the_canvas_alone_with_the_move_tools_controls_on() {
    let opened = |controls: bool| {
        let mut app = app(controls);
        let key = active_key(&app).expect("a document is open");
        view_mut(&mut app, key).expect("the view is kept").pending.push(ViewRequest::Open);
        shown(&mut app);
        view_of(&app, key).expect("the view is kept").zoom
    };
    assert_eq!(opened(true), opened(false), "the controls do not change the opening zoom");
    let mut app = app(true);
    assert!(shows(&fitted(&mut app), &LAYER), "a fit the user asks for afterwards still shows the controls");
}
