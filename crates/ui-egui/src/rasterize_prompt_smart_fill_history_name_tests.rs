//! #17562: a painting tool's rasterize prompt names its History step "Rasterize Layer" for a smart
//! object and for a fill layer, as it already did for a type layer. Layer › Rasterize › … keeps its
//! own names and the shape prompt keeps today's name (the issue leaves it *not measured*).

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::dialogs::alerts;
use crate::rasterize_prompt::Rasterize;
use crate::state::Tool;

/// A 120 x 80 document with one layer of `kind` content above a white Background, its own pixels
/// targeted, and the Pencil active.
fn app(kind: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 120, "height": 80, "background": "white"})).unwrap();
    match kind {
        "smart" => {
            app.run("layer.new.layer", json!({"name": "Smart"})).unwrap();
            app.run("edit.fill", json!({"color": "#00ff00"})).unwrap();
            app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }
        "fill" => {
            app.run("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})).unwrap();
            app.run("layer.layerMask.revealAll", json!({})).unwrap();
        }
        "shape" => {
            app.run("shape.create", json!({"kind": "rect", "rect": [20, 20, 60, 40], "fill": "#ff0000"})).unwrap();
        }
        "type" => {
            app.run("type.create", json!({"x": 20, "y": 40, "text": "Hi", "size": 20})).unwrap();
        }
        other => panic!("unknown kind {other}"),
    }
    app.ui.mask_target = false;
    app.sync_mask_targets();
    app.ui.tool = Tool::Pencil;
    app
}

/// One Pencil click at 40,30: it opens the prompt instead of painting.
fn click(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 40.0, y: 30.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 40.0, y: 30.0 }, Modifiers::NONE);
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn last_step(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.entries().last().cloned()
}

fn active_content(app: &PhotocraftApp) -> &'static str {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().content.kind_name()
}

/// OK on the open prompt, as `ui.dialog.confirm` does.
fn answer(app: &mut PhotocraftApp) -> &'static str {
    let id = alerts::prompt_tagged::<Rasterize>(app).expect("the rasterize prompt opens");
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    active_content(app)
}

/// The Pencil on a smart object adds one step named "Rasterize Layer" and the layer becomes pixels.
#[test]
fn a_smart_object_prompt_names_its_step_rasterize_layer() {
    let mut app = app("smart");
    let before = past(&app);
    click(&mut app);
    assert_eq!(answer(&mut app), "Pixel");
    assert_eq!(past(&app), before + 1, "one state, and the click does not paint");
    assert_eq!(last_step(&app).as_deref(), Some("Rasterize Layer"));
}

/// The same for a fill layer, whose mask survives the conversion.
#[test]
fn a_fill_prompt_names_its_step_rasterize_layer() {
    let mut app = app("fill");
    let before = past(&app);
    click(&mut app);
    assert_eq!(answer(&mut app), "Pixel");
    assert_eq!(past(&app), before + 1);
    assert_eq!(last_step(&app).as_deref(), Some("Rasterize Layer"));
    let st = app.session.active().unwrap();
    assert!(st.doc.layer(st.active_layer.unwrap()).unwrap().mask.is_some(), "the layer mask is kept");
}

/// The type prompt keeps the name #12888 gave it.
#[test]
fn a_type_prompt_still_names_its_step_rasterize_layer() {
    let mut app = app("type");
    click(&mut app);
    assert_eq!(answer(&mut app), "Pixel");
    assert_eq!(last_step(&app).as_deref(), Some("Rasterize Layer"));
}

/// The shape prompt is *not measured*: it keeps today's engine name.
#[test]
fn a_shape_prompt_keeps_todays_step_name() {
    let mut app = app("shape");
    click(&mut app);
    assert_eq!(answer(&mut app), "Pixel");
    assert_eq!(last_step(&app).as_deref(), Some("Rasterize Shape"));
}

/// Cancel records no step and leaves the layer's content alone.
#[test]
fn cancel_adds_no_step() {
    let mut app = app("smart");
    let before = (past(&app), active_content(&app));
    click(&mut app);
    let id = alerts::prompt_tagged::<Rasterize>(&app).expect("the prompt");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert_eq!((past(&app), active_content(&app)), before);
}

/// Layer › Rasterize › Smart Object and › Fill Content (the control channel) keep their own names.
#[test]
fn the_layer_menu_commands_keep_their_own_names() {
    let mut smart = app("smart");
    smart.run("layer.rasterize.smartObject", json!({})).unwrap();
    assert_eq!(last_step(&smart).as_deref(), Some("Rasterize Smart Object"));

    let mut fill = app("fill");
    fill.run("layer.rasterize.fillContent", json!({})).unwrap();
    assert_eq!(last_step(&fill).as_deref(), Some("Rasterize Fill Content"));
}
