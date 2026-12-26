//! #11970: committing a Perspective Crop quad the crop can't use (crossing sides, no area) opens the reference
//! application's alert with Cancel (the default) and Don't Crop, instead of the engine's reason in the status bar.
//! Cancel keeps the quad for fixing, Don't Crop ends the session; neither touches the document.

use craft::ui::dialog::DialogId;

use super::*;
use crate::canvas::testing::frame;

/// Top-right and bottom-right swapped: the sides cross.
const CROSSED: [[f64; 2]; 4] = [[20.0, 15.0], [140.0, 110.0], [150.0, 20.0], [25.0, 100.0]];

/// The open invalid-quad alert, if there is one.
fn alert(app: &PhotocraftApp) -> Option<DialogId> {
    crate::dialogs::alerts::prompt_tagged::<InvalidQuad>(app)
}

/// Answers the prompt `id` with `choice`, as its button does.
fn answer(app: &mut PhotocraftApp, id: Option<DialogId>, choice: &str) {
    let ctx = app.ctx().clone();
    let id = id.expect("the prompt is open");
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    frame(app);
}

/// Commits the pending quad, as Enter or the options bar's Commit does.
fn commit(app: &mut PhotocraftApp) {
    apply(app);
    frame(app);
}

#[test]
fn committing_a_crossed_quad_opens_the_alert_and_neither_answer_crops() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.ui.tool = Tool::PerspectiveCrop;
    let set = |app: &mut PhotocraftApp| {
        app.canvas_tools.perspective.tool.set(Some(CROSSED.map(|[x, y]| craft::behavior::kurbo::Point::new(x, y))));
        frame(app);
    };
    let steps = app.session.active().unwrap().history.past_len();
    let untouched = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        assert_eq!((st.history.past_len(), st.doc.size.width, st.doc.size.height), (steps, 160, 120), "the document is untouched");
    };
    set(&mut app);
    // A second commit while the alert is up leaves the one alert.
    for _ in 0..2 {
        commit(&mut app);
        assert!(alert(&app).is_some(), "the alert opens");
        assert!(!app.ui.status_error, "no status-bar error as well: {}", app.ui.status);
    }
    let id = alert(&app);
    answer(&mut app, id, "proceed");
    assert!(alert(&app).is_none(), "one alert was up");
    assert_eq!((app.ui.tool, quad(&app)), (Tool::PerspectiveCrop, Some(CROSSED)), "Cancel keeps the quad for fixing");
    untouched(&app);

    // Answering "Crop the image?" with Crop opens the same alert, and keeps the quad and the tool.
    assert!(ask_before_switch(&mut app, Tool::Brush));
    frame(&mut app);
    let id = crate::dialogs::alerts::prompt_tagged::<SwitchTool>(&app);
    answer(&mut app, id, "proceed");
    assert!(alert(&app).is_some(), "the alert opens");
    assert_eq!((app.ui.tool, quad(&app)), (Tool::PerspectiveCrop, Some(CROSSED)), "the tool and the quad stay");
    untouched(&app);

    let id = alert(&app);
    answer(&mut app, id, "alternate");
    assert!(!pending(&app), "Don't Crop ends the session");
    untouched(&app);
}
