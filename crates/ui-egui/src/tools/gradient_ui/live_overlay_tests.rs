use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{frame, move_to, press, release};
use crate::state::Tool;
use photocraft_engine::gradient_fill_cmds as cmds;

/// A 200×120 document with a Gradient Fill layer drawn from (20, 60) to (180, 60).
fn app_with_fill_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.ui.tool = Tool::Gradient;
    let m = Modifiers::NONE;
    press(&mut app, [20.0, 60.0], m);
    move_to(&mut app, [100.0, 60.0], m);
    move_to(&mut app, [180.0, 60.0], m);
    release(&mut app, [180.0, 60.0], m);
    app
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn get(app: &mut PhotocraftApp) -> Value {
    app.run(cmds::GET, json!({})).unwrap()
}

/// A pass with no pointer movement in the middle of a drag (an idle repaint) keeps showing the dragged gradient: the
/// picture flipped back to the document's on such passes and flickered (#21258).
#[test]
fn a_handle_drag_shows_its_gradient_until_the_release_makes_it_one_step() {
    let mut app = app_with_fill_layer();
    let m = Modifiers::NONE;
    let before = past(&app);
    press(&mut app, [180.0, 60.0], m);
    move_to(&mut app, [165.0, 80.0], m);
    move_to(&mut app, [150.0, 100.0], m);
    let dragged = app.gradient.preview.as_ref().map(|(key, _)| *key).expect("the drag shows its gradient before release");
    for _ in 0..3 {
        frame(&mut app);
        assert_eq!(app.gradient.preview.as_ref().map(|(key, _)| *key), Some(dragged), "a pass without movement shows the dragged gradient");
    }
    assert_eq!(past(&app), before, "Update passes run no command");
    assert!((get(&mut app)["to"][0].as_f64().unwrap() - 180.0).abs() < 1e-3, "the document is unchanged during the drag");

    release(&mut app, [150.0, 100.0], m);
    let g = get(&mut app);
    assert!((g["to"][0].as_f64().unwrap() - 150.0).abs() < 1e-3 && (g["to"][1].as_f64().unwrap() - 100.0).abs() < 1e-3, "{g}");
    assert_eq!(past(&app), before + 1);
    frame(&mut app);
    assert!(app.gradient.preview.is_none(), "after the release the document holds the gradient");
}
