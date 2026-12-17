//! #11805: a right-click on the image during a Perspective Crop session opens a menu with Crop
//! and Cancel. Crop commits as Enter does, Cancel clears the quad as Esc does; with no quad the
//! right-click keeps today's behaviour.

use craft::draw::ui::crop::CropLength;
use craft::ui::runtime::env::UnitKind;
use serde_json::{Value, json};

use super::*;
use crate::control::{ControlRequest, Reply, handle};

const QUAD: [[f64; 2]; 4] = [[20.0, 20.0], [180.0, 20.0], [180.0, 130.0], [20.0, 130.0]];

/// A pending quad on the Perspective Crop tool.
fn set_quad(app: &mut PhotocraftApp) {
    app.canvas_tools.perspective.tool.set(Some(QUAD.map(|[x, y]| craft::behavior::kurbo::Point::new(x, y))));
}

/// The options bar's W, H and resolution: 120 × 90 px at 150 px/in.
fn set_size_fields(app: &mut PhotocraftApp) {
    let fields = &mut app.ui.tool_options.perspective_crop;
    fields.width = Some(CropLength::new(120.0, UnitKind::Pixels));
    fields.height = Some(CropLength::new(90.0, UnitKind::Pixels));
    fields.resolution = "150".into();
}

/// Opens the Perspective Crop menu for `tool` at a screen point, as the canvas does for a right-click.
fn open_pcrop(app: &mut PhotocraftApp, tool: Tool) -> bool {
    open(app, tool, MenuKind::PerspectiveCrop, egui::pos2(10.0, 10.0), [10.0, 10.0], None)
}

/// A 200 × 150 document with the Perspective Crop tool.
fn app() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PerspectiveCrop;
    (app, egui::Context::default())
}

fn call(app: &mut PhotocraftApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (req, _rx) = ControlRequest::new(method, params);
    match handle(app, ctx, &req) {
        Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

fn right_click(app: &mut PhotocraftApp, _ctx: &egui::Context, x: f64, y: f64) -> bool {
    let tool = app.ui.tool;
    open_at(app, tool, Mods::NONE, egui::pos2(x as f32, y as f32), [x, y], None)
}

fn listed(app: &mut PhotocraftApp, ctx: &egui::Context) -> Option<Vec<(String, bool)>> {
    let inspected = call(app, ctx, "ui.inspect", json!({}));
    let entries = inspected.pointer("/result/canvasToolMenu/entries").and_then(Value::as_array)?.clone();
    Some(entries.iter().map(|e| (e["id"].as_str().unwrap_or("―").to_string(), e["enabled"].as_bool().unwrap_or(false))).collect())
}

fn size(app: &PhotocraftApp) -> (u32, u32) {
    let s = app.session.active().unwrap().doc.size;
    (s.width, s.height)
}

#[test]
fn with_a_pending_quad_the_menu_is_crop_then_cancel() {
    let (mut app, ctx) = app();
    set_quad(&mut app);
    right_click(&mut app, &ctx, 100.0, 70.0);
    assert_eq!(listed(&mut app, &ctx), Some(vec![(PCROP_COMMIT.to_string(), true), (PCROP_CANCEL.to_string(), true)]), "exactly two entries, no separator");
    let labels: Vec<&str> = rows(app.ui.canvas_tool_menu.as_ref().unwrap()).iter().flatten().map(|(l, _)| *l).collect();
    assert_eq!(labels, ["Crop", "Cancel"]);
}

#[test]
fn crop_commits_as_enter_does() {
    // The same quad committed with Enter's `commit` and with the menu's Crop.
    let (mut by_enter, _) = app();
    set_quad(&mut by_enter);
    crate::perspective_crop_ui::apply(&mut by_enter);
    let (mut app, ctx) = app();
    set_quad(&mut app);
    let steps = app.session.active().unwrap().history.past_len();
    right_click(&mut app, &ctx, 100.0, 70.0);
    assert_eq!(call(&mut app, &ctx, "ui.context.choose", json!({"id": PCROP_COMMIT}))["ok"], true);
    assert_eq!(size(&app), size(&by_enter), "the same crop as Enter");
    assert_ne!(size(&app), (200, 150), "it cropped");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "one undo step");
    assert!(!crate::perspective_crop_ui::pending(&app), "the session ended");
}

#[test]
fn crop_keeps_the_options_bars_size_and_resolution() {
    // The menu's Crop passes W, H and the resolution to the crop, as Enter does.
    let (mut app, ctx) = app();
    set_quad(&mut app);
    set_size_fields(&mut app);
    right_click(&mut app, &ctx, 100.0, 70.0);
    assert_eq!(call(&mut app, &ctx, "ui.context.choose", json!({"id": PCROP_COMMIT}))["ok"], true);
    assert_eq!(size(&app), (120, 90), "the typed size");
    assert_eq!(app.session.active().unwrap().doc.resolution_dpi, 150.0, "the typed resolution");
}

#[test]
fn cancel_clears_the_quad_as_esc_does() {
    let (mut app, ctx) = app();
    set_quad(&mut app);
    let steps = app.session.active().unwrap().history.past_len();
    right_click(&mut app, &ctx, 100.0, 70.0);
    assert_eq!(call(&mut app, &ctx, "ui.context.choose", json!({"id": PCROP_CANCEL}))["ok"], true);
    assert!(!crate::perspective_crop_ui::pending(&app));
    assert_eq!(size(&app), (200, 150), "document unchanged");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
}

#[test]
fn without_a_quad_the_right_click_keeps_todays_behaviour() {
    let (mut app, ctx) = app();
    right_click(&mut app, &ctx, 100.0, 70.0);
    assert_eq!(listed(&mut app, &ctx), None, "no menu with no quad");
    set_quad(&mut app);
    assert!(!open_pcrop(&mut app, Tool::Crop), "only the Perspective Crop tool");
}

#[test]
fn crop_after_the_document_changed_crops_nothing() {
    let (mut app, ctx) = app();
    set_quad(&mut app);
    right_click(&mut app, &ctx, 100.0, 70.0);
    // Another document becomes active before the pick: the menu belongs to the first one, nothing is cropped.
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    choose(&mut app, &ctx, PCROP_COMMIT);
    assert_eq!(size(&app), (64, 48));
}

#[test]
fn crop_with_no_document_left_is_no_panic() {
    let (mut empty, ctx2) = app();
    set_quad(&mut empty);
    assert!(open_pcrop(&mut empty, Tool::PerspectiveCrop));
    empty.run("file.close", json!({})).unwrap();
    choose(&mut empty, &ctx2, PCROP_COMMIT);
    assert!(empty.session.active().is_none());
    assert!(empty.ui.canvas_tool_menu.is_none(), "the menu is closed");
}

#[test]
fn after_a_tool_switch_the_menu_does_nothing() {
    // `ui.set` switches tools before the menu is dismissed (no frame between): neither row acts.
    let (mut app, ctx) = app();
    set_quad(&mut app);
    right_click(&mut app, &ctx, 100.0, 70.0);
    assert_eq!(call(&mut app, &ctx, "ui.set", json!({"tool": "Pencil"}))["ok"], true);
    for id in [PCROP_COMMIT, PCROP_CANCEL] {
        assert_eq!(call(&mut app, &ctx, "ui.context.choose", json!({"id": id}))["ok"], false, "{id}");
    }
    assert_eq!(size(&app), (200, 150), "nothing cropped");
    assert_eq!(crate::perspective_crop_ui::quad(&app), Some(QUAD), "the quad is kept");
}

#[test]
fn an_unknown_id_is_rejected_and_keeps_the_session() {
    let (mut app, ctx) = app();
    set_quad(&mut app);
    right_click(&mut app, &ctx, 100.0, 70.0);
    for id in ["canvasMenu.perspectiveCrop.bogus", "crop.commit", "select.all"] {
        assert_eq!(call(&mut app, &ctx, "ui.context.choose", json!({"id": id}))["ok"], false, "{id}");
        assert!(app.ui.canvas_tool_menu.is_some(), "{id}: the menu stays open");
    }
    assert_eq!(crate::perspective_crop_ui::quad(&app), Some(QUAD), "the session is not cancelled");
    // Called directly (not through the control channel) too.
    choose(&mut app, &ctx, "canvasMenu.perspectiveCrop.bogus");
    assert_eq!(crate::perspective_crop_ui::quad(&app), Some(QUAD));
    assert_eq!(size(&app), (200, 150));
}

#[test]
fn crop_is_authorized_as_the_perspective_crop_command() {
    // The automation policy sees Crop as the `image.perspectiveCrop` call Enter makes, with its
    // corners and the W, H and resolution fields: a policy that denies it keeps the document as it was.
    let (mut app, ctx) = app();
    set_quad(&mut app);
    set_size_fields(&mut app);
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = std::sync::Arc::clone(&seen);
    app.services.automation_command = Some(Box::new(move |id, params| {
        if let Ok(mut log) = log.lock() {
            log.push((id.to_string(), params.clone()));
        }
        if id == "image.perspectiveCrop" { Err(photocraft_engine::EngineError::Other("perspective crops are denied".into())) } else { Ok(()) }
    }));
    right_click(&mut app, &ctx, 100.0, 70.0);
    let r = call(&mut app, &ctx, "ui.context.choose", json!({"id": PCROP_COMMIT}));
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(size(&app), (200, 150), "nothing cropped");
    assert_eq!(crate::perspective_crop_ui::quad(&app), Some(QUAD), "the quad is kept");
    let seen = seen.lock().unwrap().clone();
    let crop = seen.iter().find(|(id, _)| id == "image.perspectiveCrop").map(|(_, p)| p.clone());
    let crop = crop.unwrap_or_default();
    assert_eq!(crop["corners"], json!(QUAD), "the policy sees the quad's corners: {seen:?}");
    assert_eq!((&crop["width"], &crop["height"], &crop["resolution"]), (&json!(120.0), &json!(90.0), &json!(150.0)), "and the crop size: {crop}");
}
