//! #13057: a type layer or crop menu belongs to what it was opened on. Once an Undo removes the
//! right-clicked type layer, or another crop frame replaces the one it was opened on, its rows list
//! greyed, `ui.context.choose` refuses them, and the next frame closes the menu. With its target
//! unchanged the menu works as before.

use serde_json::{Value, json};

use super::count_tests::call;
use super::tests::open_here;
use super::*;

/// A 64 × 48 document with two committed type layers: "One" over the top half, then "Two" over the
/// bottom half (active, the last step in History). No edit runs.
fn two_type_layers() -> (Box<PhotocraftApp>, egui::Context, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool = Tool::Type;
    let one = app.run("type.create", json!({"text": "One", "size": 14, "x": 2, "y": 16})).unwrap()["layer"].as_u64().unwrap();
    let two = app.run("type.create", json!({"text": "Two", "size": 14, "x": 2, "y": 40})).unwrap()["layer"].as_u64().unwrap();
    assert!(app.ui.text_edit.is_none(), "committed: no edit running");
    app.sync_views();
    let ctx = app.ctx().clone();
    (app, ctx, one, two)
}

fn active_layer(app: &PhotocraftApp) -> Option<u64> {
    app.session.active().and_then(|st| st.active_layer).map(|l| l.0)
}

fn faux_bold(app: &PhotocraftApp, id: u64) -> bool {
    match &app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        LayerContent::Text(t) => t.char_runs().iter().all(|r| r.style.faux_bold),
        other => panic!("layer {id} is no longer text: {other:?}"),
    }
}

fn execute(app: &mut PhotocraftApp, ctx: &egui::Context, command: &str) -> Value {
    call(app, ctx, "engine.execute", json!({"command": command, "params": {}}))
}

/// Right-click "Two", Undo its creation: "One" is active again. Faux Bold must not land on "One",
/// the menu's rows grey and the next frame closes it.
#[test]
fn an_undo_that_removes_the_right_clicked_type_layer_closes_its_menu() {
    let (mut app, ctx, one, two) = two_type_layers();
    assert!(open_here(&mut app, Tool::Type, [20.0, 36.0]), "the right-click lands on \"Two\"");
    let menu = app.ui.canvas_tool_menu.clone().unwrap();
    assert!(matches!(menu.kind, MenuKind::TypeLayer { .. }));
    assert_eq!(active_layer(&app), Some(two));
    assert!(available(&app, &menu, FAUX_BOLD), "Faux Bold is live on \"Two\"");
    let r = execute(&mut app, &ctx, "edit.undo");
    assert_eq!(r["ok"], true, "{r}");
    assert!(app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(two)).is_none(), "the Undo removed \"Two\"");
    assert_eq!(active_layer(&app), Some(one), "and made \"One\" active");
    assert!(!entry_enabled(&app, &menu, FAUX_BOLD), "the menu's rows list greyed");
    assert!(!entry_enabled(&app, &menu, "type.editText"));
    let r = call(&mut app, &ctx, "ui.context.choose", json!({"id": FAUX_BOLD}));
    assert_eq!(r["ok"], false, "Faux Bold is refused: {r}");
    assert!(!faux_bold(&app, one), "\"One\" is not made bold");
    close_stale(&mut app);
    assert!(app.ui.canvas_tool_menu.is_none(), "the next frame closes the menu");
}

/// The target layer still there but no longer active (another layer selected): the menu closes too.
#[test]
fn the_type_layer_menu_closes_when_another_layer_becomes_active() {
    let (mut app, _ctx, one, _two) = two_type_layers();
    assert!(open_here(&mut app, Tool::Type, [20.0, 36.0]));
    app.session.select_layer(photocraft_doc::LayerId(one)).unwrap();
    close_stale(&mut app);
    assert!(app.ui.canvas_tool_menu.is_none());
}

/// Its own layer unchanged, the menu works as before: Faux Bold styles the right-clicked layer.
#[test]
fn the_type_layer_menu_still_works_on_its_own_layer() {
    let (mut app, ctx, one, two) = two_type_layers();
    assert!(open_here(&mut app, Tool::Type, [20.0, 36.0]));
    close_stale(&mut app);
    assert!(app.ui.canvas_tool_menu.is_some(), "nothing changed: the menu stays");
    let r = call(&mut app, &ctx, "ui.context.choose", json!({"id": FAUX_BOLD}));
    assert_eq!(r["ok"], true, "{r}");
    assert!(faux_bold(&app, two), "\"Two\" is bold");
    assert!(!faux_bold(&app, one), "\"One\" is not");
}

/// A 32 × 32 document under the Crop tool (Classic Mode, no snapping) with a frame drawn by the
/// agent's drag from (x0, y0) to (x1, y1).
fn crop_app() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Crop;
    app.ui.tool_options.crop.shield.classic_mode = true;
    app.ui.extras.snap = false;
    (app, ctx)
}

/// `ui.pointer` delivered to the canvas (`testing::control`).
fn pointer(app: &mut PhotocraftApp, _ctx: &egui::Context, params: Value) {
    let r = crate::canvas::testing::control(app, "ui.pointer", params);
    assert_eq!(r["ok"], true, "{r}");
}

fn drag(app: &mut PhotocraftApp, ctx: &egui::Context, from: [f64; 2], to: [f64; 2]) {
    let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    pointer(
        app,
        ctx,
        json!({"tool": "Crop", "events": [
            {"kind":"down","x":from[0],"y":from[1]},
            {"kind":"move","x":mid[0],"y":mid[1]},
            {"kind":"move","x":to[0],"y":to[1]},
            {"kind":"up","x":to[0],"y":to[1]}]}),
    );
}

fn right_click_crop(app: &mut PhotocraftApp, ctx: &egui::Context, at: [f64; 2]) -> CanvasToolMenu {
    pointer(app, ctx, json!({"tool": "Crop", "button": "secondary", "events": [{"kind":"down","x":at[0],"y":at[1]},{"kind":"up","x":at[0],"y":at[1]}]}));
    let menu = app.ui.canvas_tool_menu.clone().expect("the crop menu opens");
    assert!(matches!(menu.kind, MenuKind::Crop { .. }));
    menu
}

/// A crop menu opened on the second of two drawn frames, then Edit › Undo (the crop session's own
/// step) while the menu is open puts the first frame back in its place: Crop must not crop to
/// that frame, and the next frame closes the menu. (A canvas press while the menu is open lands on
/// the menu or closes it, so the frame changes under an open menu through Undo or the channel.)
#[test]
fn a_crop_frame_replaced_under_the_open_menu_closes_it() {
    let (mut app, ctx) = crop_app();
    drag(&mut app, &ctx, [4.0, 4.0], [28.0, 20.0]);
    let first = crate::crop_ui::frame(&app).unwrap();
    drag(&mut app, &ctx, [20.0, 14.0], [24.0, 18.0]);
    let second = crate::crop_ui::frame(&app).unwrap();
    assert_ne!(first, second, "the second drag moved the frame");
    let menu = right_click_crop(&mut app, &ctx, [16.0, 12.0]);
    assert!(available(&app, &menu, CROP_COMMIT), "Crop is live on its own frame");
    crate::menus::invoke(&mut app, &ctx, "edit.undo", json!({})).unwrap();
    assert_eq!(crate::crop_ui::frame(&app), Some(first), "Undo put the first frame back");
    assert!(crate::crop_ui::pending(&app), "a crop is still pending");
    assert!(!entry_enabled(&app, &menu, CROP_COMMIT), "Crop lists greyed");
    assert!(!entry_enabled(&app, &menu, CROP_CANCEL), "and so does Cancel");
    let r = call(&mut app, &ctx, "ui.context.choose", json!({"id": CROP_COMMIT}));
    assert_eq!(r["ok"], false, "Crop is refused: {r}");
    assert_eq!(app.session.active().unwrap().doc.size.width, 32, "nothing was cropped");
    assert_eq!(crate::crop_ui::frame(&app), Some(first), "the frame is kept");
    close_stale(&mut app);
    assert!(app.ui.canvas_tool_menu.is_none(), "the next frame closes the menu");
}

/// The frame unchanged, the menu stays and Crop crops to it, as before.
#[test]
fn the_crop_menu_still_works_on_its_own_frame() {
    let (mut app, ctx) = crop_app();
    drag(&mut app, &ctx, [4.0, 4.0], [28.0, 20.0]);
    let frame = crate::crop_ui::frame(&app).unwrap();
    right_click_crop(&mut app, &ctx, [16.0, 12.0]);
    close_stale(&mut app);
    assert!(app.ui.canvas_tool_menu.is_some(), "nothing changed: the menu stays");
    let r = call(&mut app, &ctx, "ui.context.choose", json!({"id": CROP_COMMIT}));
    assert_eq!(r["ok"], true, "{r}");
    let size = app.session.active().unwrap().doc.size;
    assert_eq!([f64::from(size.width), f64::from(size.height)], [frame.rect.width(), frame.rect.height()], "cropped to the frame");
}
