//! #27756: OK on the shape prompt a painting tool raises adds one history state named
//! "Rasterize Layer"; the `layer.rasterize.shape` command keeps its own step name.

use serde_json::json;

use super::tests::{active_content, answer, app_with, click, past, prompt};
use super::*;

fn active_layer_content(app: &PhotocraftApp) -> photocraft_doc::LayerContent {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().content.clone()
}

fn step_name(app: &PhotocraftApp) -> Option<String> {
    app.session.active()?.history.undo_label().map(str::to_string)
}

#[test]
fn ok_on_the_shape_prompt_names_its_step_rasterize_layer() {
    let mut direct = app_with(Kind::Shape);
    let shape = active_layer_content(&direct);
    direct.run(Kind::Shape.command(), json!({})).unwrap();
    assert_eq!(step_name(&direct).as_deref(), Some("Rasterize Shape"), "the command");

    let mut app = app_with(Kind::Shape);
    app.ui.tool = Tool::Brush;
    let before = past(&app);
    click(&mut app, 30.0, 20.0);
    let id = prompt(&app).expect("the prompt opens");
    answer(&mut app, id);
    assert_eq!(past(&app), before + 1, "exactly one state");
    assert_eq!(step_name(&app).as_deref(), Some("Rasterize Layer"));
    assert_eq!(active_content(&app), "Pixel");
    assert!(active_layer_content(&app) == active_layer_content(&direct), "the press painted nothing");

    app.run("edit.undo", json!({})).unwrap();
    assert!(active_layer_content(&app) == shape, "undo brings the shape layer back");
    assert_eq!(app.session.active().unwrap().history.redo_labels().next(), Some("Rasterize Layer"));
}
