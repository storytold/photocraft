use craft::ui::dialog::DialogId;
use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::{ToolEvent, tool_event};

fn type_app_with_selection() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 120, "height": 80})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 40, "text": "Hello"})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 16, "width": 40, "height": 30})).unwrap();
    app.ui.tool = Tool::ContentAwareMove;
    app.ui.tool_options.sample_all.content_aware_move = false;
    app.ui.tool_options.cam_transform_on_drop = false;
    // The type layer's bar hangs under its text, over the empty area a test drags.
    app.ui.panels.context_task_bar = false;
    app
}

fn active_content(app: &PhotocraftApp) -> &'static str {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().content.kind_name()
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn prompt(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<Rasterize>(app)
}

/// The Content-Aware Move drop the open prompt waits on: its offset.
fn pending_offset(app: &PhotocraftApp) -> [i32; 2] {
    let tag = alerts::prompt_tag::<Rasterize>(app).expect("the rasterize prompt is open");
    let drop = tag.cam.as_ref().expect("a Content-Aware Move prompt").lock().unwrap();
    drop.offset
}

/// OK on the prompt `id`, as `ui.dialog.confirm` does: the answer acts inside the call.
fn confirm(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// The messages of the open alerts.
fn messages(app: &PhotocraftApp) -> Vec<String> {
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::NONE);
}

#[test]
fn content_aware_move_on_type_layer_prompts_to_rasterize_and_ok_runs_move() {
    let mut app = type_app_with_selection();
    let before = past(&app);

    // Pressing inside the selection does not prompt until the non-zero drag is released.
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 30.0, pressure: 1.0 }, Modifiers::NONE);
    assert!(prompt(&app).is_none(), "mouse-down alone must not ask to rasterize");
    tool_event(&mut app, ToolEvent::Move { x: 45.0, y: 35.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 45.0, y: 35.0 }, Modifiers::NONE);

    let id = prompt(&app).expect("releasing a move drag on a type layer opens the rasterize prompt");
    assert_eq!(pending_offset(&app), [25, 5]);
    assert_eq!(past(&app), before, "nothing happens before answering the prompt");
    assert_eq!(active_content(&app), "Type");

    confirm(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(active_content(&app), "Pixel");
    assert_eq!(past(&app), before + 2, "rasterize type and content-aware move are two history states");
    let (cmd, params) = app.session.journal.last().expect("journal recorded move");
    assert_eq!(cmd, "paint.contentAwareMove");
    assert_eq!(params["offset"], json!([25, 5]));
}

#[test]
fn content_aware_move_on_type_layer_with_transform_on_drop_opens_box_after_rasterize() {
    let mut app = type_app_with_selection();
    app.ui.tool_options.cam_transform_on_drop = true;
    let before = past(&app);

    drag(&mut app, [20.0, 30.0], [44.0, 36.0]);
    assert!(app.ui.cam_transform.is_none(), "Transform On Drop waits for the rasterize prompt");
    let id = prompt(&app).expect("rasterize prompt opened");

    confirm(&mut app, id);
    assert_eq!(active_content(&app), "Pixel");
    assert_eq!(past(&app), before + 1, "rasterized first");
    assert!(app.ui.cam_transform.is_some(), "Transform On Drop box opened on the rasterized layer");

    crate::cam_transform::commit(&mut app);
    assert!(app.ui.cam_transform.is_none());
    assert_eq!(past(&app), before + 2, "committing Transform On Drop records the second history state");
}

#[test]
fn content_aware_move_cancel_leaves_type_layer_and_selection_untouched() {
    let mut app = type_app_with_selection();
    let before = (past(&app), app.session.active().unwrap().doc.clone());

    drag(&mut app, [20.0, 30.0], [50.0, 40.0]);
    let id = prompt(&app).expect("rasterize prompt opened");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();

    assert!(prompt(&app).is_none());
    assert_eq!(past(&app), before.0);
    assert_eq!(active_content(&app), "Type");
    assert_eq!(*app.session.active().unwrap().doc, *before.1, "document and selection are untouched after Cancel");
    assert!(app.session.active().unwrap().doc.selection.as_ref().is_some_and(|s| s.sample_channel(20, 30, 0) > 0.0));
}

/// #29663: a move that fails after the rasterize is taken back whole, so Toggle Last State is as greyed as before it.
#[test]
fn a_failed_move_leaves_toggle_last_state_as_it_was() {
    for undone in [false, true] {
        let mut app = type_app_with_selection();
        app.run("select.rect", json!({"x": 8, "y": 16, "width": 44, "height": 30})).unwrap();
        if undone {
            app.run("edit.undo", json!({})).unwrap();
        }
        assert_eq!(app.session.is_enabled("edit.toggleLastState"), !undone);
        let before = past(&app);
        drag(&mut app, [20.0, 30.0], [50.0, 40.0]);
        let id = prompt(&app).expect("rasterize prompt opened");
        // The engine refuses a zero offset without an alert, once the layer is rasterized.
        alerts::prompt_tag::<Rasterize>(&app).unwrap().cam.as_ref().unwrap().lock().unwrap().offset = [0, 0];
        confirm(&mut app, id);
        assert!(app.ui.status_error);
        assert_eq!((active_content(&app), past(&app)), ("Type", before), "the rasterize is taken back");
        assert_eq!(app.session.is_enabled("edit.toggleLastState"), !undone, "undone first: {undone}");
    }
}

#[test]
fn drawing_new_selection_or_sample_all_layers_on_type_layer_does_not_prompt() {
    // Drawing a new selection with Content-Aware Move on a type layer does not ask to rasterize.
    let mut app = type_app_with_selection();
    app.run("select.deselect", json!({})).unwrap();
    tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 10.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 30.0, y: 10.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 30.0, y: 30.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 10.0, y: 30.0 }, Modifiers::NONE);
    assert!(prompt(&app).is_none(), "drawing a lasso selection on a type layer must not ask to rasterize");
    assert!(app.session.active().unwrap().doc.selection.is_some());
    assert_eq!(active_content(&app), "Type");

    // With Sample All Layers on, moving refuses a type layer without asking to rasterize.
    let mut app = type_app_with_selection();
    app.ui.tool_options.sample_all.content_aware_move = true;
    drag(&mut app, [20.0, 30.0], [45.0, 35.0]);
    assert!(prompt(&app).is_none(), "Sample All Layers on must not ask to rasterize");
    assert!(app.ui.status_error);
    assert_eq!(active_content(&app), "Type");
}

#[test]
fn content_aware_move_second_drop_and_selection_change_preserve_dialog_offset() {
    let mut app = type_app_with_selection();
    drag(&mut app, [20.0, 30.0], [45.0, 35.0]);
    let id = prompt(&app).expect("rasterize prompt opened");
    assert_eq!(pending_offset(&app), [25, 5]);

    // A second drop while the prompt is open updates the pending offset instead of stacking another prompt. The
    // prompt is modal, so its press never reaches the canvas: the drop is delivered to the tool's finish.
    crate::retouch_ui::finish_content_aware_move(&mut app, [20.0, 30.0], [32.0, 26.0]);
    assert_eq!(prompt(&app), Some(id));
    assert_eq!(pending_offset(&app), [12, -4]);

    // Changing the selection before confirming refuses without rasterizing and asks again with the offset kept.
    app.run("select.rect", json!({"x": 4, "y": 4, "width": 20, "height": 20})).unwrap();
    let before_confirm = past(&app);
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(app.ui.status_error);
    assert_eq!(app.ui.status, "the selection changed");
    assert_eq!(active_content(&app), "Type");
    assert_eq!(past(&app), before_confirm);
    assert!(prompt(&app).is_some(), "the question is asked again");
    assert_eq!(pending_offset(&app), [12, -4]);
}

#[test]
fn content_aware_move_on_shape_and_fill_layers_keeps_refusal_path() {
    for kind in [Kind::Shape, Kind::Fill] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 120, "height": 80})).unwrap();
        match kind {
            Kind::Shape => {
                app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 60, 40], "fill": "#ff0000"})).unwrap();
            }
            Kind::Fill => {
                app.run("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})).unwrap();
            }
            Kind::Type | Kind::SmartObject | Kind::Generative | Kind::Strokes => continue,
        }
        app.ui.mask_target = false;
        app.sync_mask_targets();
        app.run("select.rect", json!({"x": 8, "y": 16, "width": 40, "height": 30})).unwrap();
        app.ui.tool = Tool::ContentAwareMove;
        app.ui.tool_options.sample_all.content_aware_move = false;
        // Transform On Drop is on by default now; off, the drop runs the move and its refusal.
        app.ui.tool_options.cam_transform_on_drop = false;

        drag(&mut app, [20.0, 30.0], [45.0, 35.0]);
        assert!(prompt(&app).is_none(), "{kind:?} must not open the rasterize prompt for Content-Aware Move");
        assert!(app.ui.status_error, "{kind:?} must keep the refusal status error");
    }
}

/// #33348: a drop on a Smart Object asks to rasterize it before the Transform On Drop box opens.
#[test]
fn content_aware_move_on_a_smart_object_asks_to_rasterize_it() {
    let mut app = type_app_with_selection();
    app.ui.tool_options.cam_transform_on_drop = true;
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let before = (past(&app), app.session.active().unwrap().doc.clone());
    let ctx = app.ctx().clone();

    drag(&mut app, [20.0, 30.0], [45.0, 35.0]);
    assert!(app.ui.cam_transform.is_none(), "the box waits for the answer");
    let id = prompt(&app).expect("the drop asks to rasterize the Smart Object");
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert_eq!(*app.session.active().unwrap().doc, *before.1, "Cancel changes nothing");
    assert!(app.ui.cam_transform.is_none());

    drag(&mut app, [20.0, 30.0], [45.0, 35.0]);
    let id = prompt(&app).expect("the next drop asks again");
    confirm(&mut app, id);
    assert_eq!(active_content(&app), "Pixel");
    assert_eq!(past(&app), before.0 + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Rasterize Layer"));
    assert!(app.ui.cam_transform.is_some(), "the move goes on with the rasterized layer");
}

/// #33348: a drop on a group says why it can't be used, instead of opening a box that Enter drops.
#[test]
fn content_aware_move_on_a_group_shows_an_alert() {
    let mut app = type_app_with_selection();
    app.ui.tool_options.cam_transform_on_drop = true;
    app.run("layer.new.group", json!({})).unwrap();
    let before = (past(&app), app.session.active().unwrap().doc.clone());

    drag(&mut app, [20.0, 30.0], [45.0, 35.0]);
    assert!(messages(&app)[0].contains("is a group"), "{:?}", messages(&app));
    assert!(prompt(&app).is_none(), "a group is not rasterized");
    assert!(app.ui.cam_transform.is_none(), "no box opens");
    assert_eq!(past(&app), before.0);
    assert_eq!(*app.session.active().unwrap().doc, *before.1);
}

/// #33348: a move that is refused must not cost the layer its contents: a hidden or locked one is refused without the
/// question, or at OK when it was hidden or stopped being the target meanwhile, and an empty area takes the
/// rasterizing back.
#[test]
fn a_refused_content_aware_move_keeps_the_layer() {
    for (kind, case) in
        ["Smart Object", "Type"].into_iter().flat_map(|k| ["hidden", "locked", "empty", "hidden at OK", "mask at OK", "sampling at OK"].map(|c| (k, c)))
    {
        let mut app = type_app_with_selection();
        if kind == "Smart Object" {
            app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }
        let hide = |app: &mut PhotocraftApp| {
            let id = app.session.active().unwrap().active_layer.unwrap().0;
            app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
        };
        match case {
            "locked" => app.run("layer.lockLayers", json!({"all": true})).map(|_| ()).unwrap(),
            "hidden" => hide(&mut app),
            "empty" => app.run("select.rect", json!({"x": 90, "y": 50, "width": 20, "height": 20})).map(|_| ()).unwrap(),
            _ => {}
        }
        let from = if case == "empty" { [100.0, 60.0] } else { [20.0, 30.0] };
        // As in the app: the refusal comes before the move's background job. The box, where nothing takes the
        // rasterizing back, only for what OK itself refuses.
        app.background_jobs = true;
        app.ui.tool_options.cam_transform_on_drop = case.ends_with("at OK");
        drag(&mut app, from, [from[0] - 10.0, from[1] - 5.0]);
        assert_eq!(prompt(&app).is_some(), case == "empty" || case.ends_with("at OK"), "{kind}, {case}");
        if let Some(id) = prompt(&app) {
            match case {
                "hidden at OK" => hide(&mut app),
                "mask at OK" => {
                    app.run("layer.layerMask.revealAll", json!({})).unwrap();
                    app.ui.mask_target = true;
                }
                "sampling at OK" => app.ui.tool_options.sample_all.content_aware_move = true,
                _ => {}
            }
            confirm(&mut app, id);
        }
        if matches!(case, "mask at OK" | "sampling at OK") {
            assert!(app.ui.status_error && prompt(&app).is_none(), "{kind}, {case}: the question ends with the reason");
        } else {
            let word = case.split(' ').next().unwrap();
            assert!(messages(&app)[0].contains(word), "{kind}, {case}: {:?}", messages(&app));
        }
        assert_eq!(active_content(&app), kind, "{case}");
        assert!(app.ui.cam_transform.is_none(), "{kind}, {case}: no box opens");
    }
}

/// #33348: behind the question of another tool a drop can't ask, and must not open the box on the Smart Object.
#[test]
fn a_drop_behind_another_question_opens_no_box() {
    let mut app = type_app_with_selection();
    app.ui.tool_options.cam_transform_on_drop = true;
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.ui.tool = Tool::Brush;
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 30.0, pressure: 1.0 }, Modifiers::NONE);
    let id = prompt(&app).expect("the brush asks to rasterize the Smart Object");
    app.ui.tool = Tool::ContentAwareMove;
    crate::retouch_ui::finish_content_aware_move(&mut app, [20.0, 30.0], [45.0, 35.0]);
    assert!(app.ui.cam_transform.is_none(), "no box opens");
    assert_eq!(prompt(&app), Some(id));
    assert!(alerts::prompt_tag::<Rasterize>(&app).unwrap().cam.is_none(), "it stays the brush's question");
    assert_eq!(app.ui.status, tl!("Answer the open question first."));

    // This tool's own question keeps its drop when the next one is on another layer.
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    crate::retouch_ui::finish_content_aware_move(&mut app, [20.0, 30.0], [45.0, 35.0]);
    app.run("type.create", json!({"x": 10, "y": 60, "text": "Other"})).unwrap();
    crate::retouch_ui::finish_content_aware_move(&mut app, [20.0, 30.0], [32.0, 26.0]);
    assert_eq!(pending_offset(&app), [25, 5]);
}

/// #33348: in non-linear history the rasterize step moves the later states below itself, so an Undo after a refusal
/// would land on one of them (here the layer rasterized earlier) and not on the Smart Object.
#[test]
fn a_refused_move_in_non_linear_history_keeps_the_smart_object_and_the_later_state() {
    let mut app = type_app_with_selection();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("select.rect", json!({"x": 90, "y": 50, "width": 20, "height": 20})).unwrap();
    app.session.active_mut().unwrap().history.non_linear = true;
    app.run(Kind::SmartObject.command(), json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    let (before, journal) = (past(&app), app.session.journal.clone());
    drag(&mut app, [100.0, 60.0], [90.0, 55.0]);
    let id = prompt(&app).expect("the drop asks to rasterize the Smart Object");
    confirm(&mut app, id);
    assert_eq!((active_content(&app), past(&app)), ("Smart Object", before));
    assert!(app.session.active().unwrap().history.can_redo(), "the later state stays later");
    assert_eq!(app.session.journal, journal, "a recorded action keeps no rasterize step");
}
