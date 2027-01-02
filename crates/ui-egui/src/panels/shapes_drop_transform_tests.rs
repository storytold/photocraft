//! #31958: a shape dropped from the Shapes panel opens in Free Transform. Enter without a change and Escape leave the dropped
//! layer and its one history state.

use craft::keymap::Mods;
use egui::vec2;
use serde_json::json;

use super::{PresetEvent, PresetKey, SHAPES, apply, canvas_drop_rect};
use crate::PhotocraftApp;
use crate::state::Tool;

/// A document shown at 100 %, with a saved path selected in the Paths panel.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("path.set", json!({"name": "Other", "path": {"subpaths": [{"knots": [[1, 1], [5, 9]]}]}})).unwrap();
    app.ui.selected_path = Some("Other".into());
    app.ui.selected_path_saved = true;
    app.ui.tool = tool;
    app.sync_views();
    crate::canvas::testing::frame(&mut app);
    let view = &mut app.ui.views[0];
    (view.zoom, view.center) = (1.0, [32.0, 24.0]);
    view.clear_pending();
    crate::canvas::testing::frame(&mut app);
    app
}

/// Drops the Heart `x` points right of the canvas' middle.
fn drop_shape(app: &mut PhotocraftApp, x: f32) {
    let ctx = app.ctx().clone();
    let at = canvas_drop_rect(app).center() + vec2(x, 0.0);
    apply(app, &ctx, SHAPES, &[], &[], vec![PresetEvent::drop_at(PresetKey::Item("Heart".into()), at, Mods::NONE)]);
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// The path of the active layer.
fn shape(app: &PhotocraftApp) -> [f64; 4] {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let bounds = photocraft_engine::transform_cmds::content_frame(&st.doc, layer);
    [bounds.x0, bounds.y0, bounds.x1, bounds.y1].map(f64::from)
}

#[test]
fn a_drop_opens_the_box_and_enter_or_escape_leave_the_dropped_shape() {
    let ends: [fn(&mut PhotocraftApp); 2] = [crate::transform_tool::commit, crate::transform_tool::cancel];
    for tool in [Tool::Move, Tool::PathSelection] {
        for end in ends {
            let mut app = app(tool);
            let (before, layers) = (steps(&app), app.session.active().unwrap().doc.layers.len());
            drop_shape(&mut app, 0.0);
            assert_eq!(steps(&app), before + 1, "{tool:?}: one state for the drop");
            let dropped = shape(&app);
            let st = app.session.active().unwrap();
            let open = app.ui.transform.as_ref().expect("the box is open");
            assert_eq!(Some(open.layer), st.active_layer.map(|layer| layer.0), "{tool:?}: on the new layer");
            assert!(open.path.as_ref().is_none_or(|path| path["name"] != "Other"), "{tool:?}: not over the path selected before");
            end(&mut app);
            assert!(app.ui.transform.is_none());
            assert_eq!((steps(&app), app.session.active().unwrap().doc.layers.len()), (before + 1, layers + 1), "{tool:?}");
            assert_eq!(shape(&app), dropped, "{tool:?}: at its dropped size");
        }
    }
}

#[test]
fn a_moved_box_is_committed_as_a_step_of_its_own() {
    let mut app = app(Tool::Move);
    drop_shape(&mut app, 0.0);
    let (before, dropped) = (steps(&app), shape(&app));
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved(craft::behavior::kurbo::Vec2::new(5.0, 0.0)));
    crate::transform_tool::commit(&mut app);
    assert_eq!(steps(&app), before + 1);
    assert_eq!(shape(&app)[0], dropped[0] + 5.0);
}

/// Neither a drop that makes no layer nor the command on its own opens a box.
#[test]
fn only_a_drop_that_makes_a_layer_opens_the_box() {
    let mut app = app(Tool::Move);
    let beside = canvas_drop_rect(&app).width();
    drop_shape(&mut app, beside);
    assert!(app.ui.transform.is_none(), "a drop beside the canvas");
    app.run("shape.presets.place", json!({"preset": "Heart"})).unwrap();
    assert!(app.ui.transform.is_none(), "the command alone");
}

/// A second drop applies the first box and opens one of its own.
#[test]
fn a_second_drop_gets_its_own_box() {
    let mut app = app(Tool::Move);
    drop_shape(&mut app, 0.0);
    let (first, before) = (app.ui.transform.as_ref().unwrap().layer, steps(&app));
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved(craft::behavior::kurbo::Vec2::new(5.0, 0.0)));
    drop_shape(&mut app, 0.0);
    let open = app.ui.transform.as_ref().expect("the second box");
    assert_eq!(Some(open.layer), app.session.active().unwrap().active_layer.map(|layer| layer.0));
    assert_ne!(open.layer, first);
    assert_eq!(steps(&app), before + 2, "the first box, then the second drop");
}

/// With an alpha channel targeted, the box is the new layer's and leaves the channel alone. The colour channels show again.
#[test]
fn a_targeted_channel_is_left_alone() {
    let mut app = app(Tool::Move);
    app.run("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    app.run("select.saveSelection", json!({"name": "Saved"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "Saved"})).unwrap();
    let hidden = |app: &PhotocraftApp| app.session.active().unwrap().channel_view.color_hidden.contains(&true);
    assert!(hidden(&app), "the channel is shown alone");
    drop_shape(&mut app, 0.0);
    assert!(!hidden(&app));
    let open = app.ui.transform.as_mut().expect("the box is open");
    assert!(open.target.is_none());
    open.edit_box(|b| *b = b.moved(craft::behavior::kurbo::Vec2::new(5.0, 0.0)));
    let (channels, dropped) = (app.session.active().unwrap().doc.channels.clone(), shape(&app));
    crate::transform_tool::commit(&mut app);
    assert_eq!(app.session.active().unwrap().doc.channels, channels);
    assert_eq!(shape(&app)[0], dropped[0] + 5.0);
}

/// In Quick Mask no box opens, except with the colour channels active: the edits go to the layers then.
#[test]
fn quick_mask_opens_a_box_only_with_the_colour_channels_active() {
    for inactive in [false, true] {
        let mut app = app(Tool::Move);
        app.run("select.editInQuickMaskMode", json!({})).unwrap();
        let st = app.session.active_mut().unwrap();
        assert!(st.doc.quick_mask.is_some());
        st.channel_view.quick_mask_inactive = inactive;
        drop_shape(&mut app, 0.0);
        assert_eq!(app.ui.transform.is_some(), inactive);
    }
}

/// Runs the background jobs of `app` to their end, as its frames do.
fn finish_jobs(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    while app.session.has_jobs() {
        crate::jobs_ui::tick(app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn says_not_placed(app: &PhotocraftApp) -> bool {
    app.ui.notices.iter().any(|notice| notice.title.contains("not placed"))
}

/// While the box before is still being applied in the background, one drop waits for it and then gets its own box; a further
/// one says that it placed nothing (#35652).
#[test]
fn a_drop_during_a_running_commit_waits_for_it() {
    let mut app = app(Tool::Move);
    drop_shape(&mut app, 0.0);
    let (first, before) = (app.ui.transform.as_ref().unwrap().layer, steps(&app));
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved(craft::behavior::kurbo::Vec2::new(5.0, 0.0)));
    app.background_jobs = true;
    drop_shape(&mut app, 0.0);
    assert!(crate::transform_tool::committing(&app).is_some(), "the commit runs in the background");
    assert!(!says_not_placed(&app));
    drop_shape(&mut app, 0.0);
    // A notice too: the end of the commit takes the status line.
    assert!(app.ui.status_error && says_not_placed(&app), "{}", app.ui.status);
    finish_jobs(&mut app);
    let open = app.ui.transform.as_ref().expect("the second box");
    assert_ne!(open.layer, first);
    assert_eq!(Some(open.layer), app.session.active().unwrap().active_layer.map(|layer| layer.0));
    assert_eq!(steps(&app), before + 2, "the first box, then the second shape");
}

/// A shape that waited is not placed in the document that came to the front meanwhile.
#[test]
fn a_waiting_drop_is_not_placed_in_another_document() {
    let mut app = app(Tool::Move);
    drop_shape(&mut app, 0.0);
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved(craft::behavior::kurbo::Vec2::new(5.0, 0.0)));
    app.background_jobs = true;
    drop_shape(&mut app, 0.0);
    app.session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    let layers = |app: &PhotocraftApp| app.session.documents().iter().map(|st| st.doc.layers.len()).collect::<Vec<_>>();
    let before = layers(&app);
    finish_jobs(&mut app);
    assert!(says_not_placed(&app) && app.waiting_shape_drop.is_none());
    assert_eq!(layers(&app), before);
}

/// Nor does a shape dropped on another document wait for the transform: its place is one there.
#[test]
fn a_drop_on_another_document_does_not_wait() {
    let mut app = app(Tool::Move);
    drop_shape(&mut app, 0.0);
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved(craft::behavior::kurbo::Vec2::new(5.0, 0.0)));
    app.background_jobs = true;
    crate::transform_tool::commit(&mut app);
    let first = app.session.active_index().unwrap();
    app.session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    drop_shape(&mut app, 0.0);
    assert!(says_not_placed(&app) && app.waiting_shape_drop.is_none());
    app.session.set_active(first);
    let layers = app.session.active().unwrap().doc.layers.len();
    finish_jobs(&mut app);
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers);
}
