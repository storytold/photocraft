use super::*;
use photocraft_doc::{LayerContent, LayerId};
use photocraft_geom::Rect;

/// A document whose active layer is a smart object made from a 100x60 rectangle, with `edit`
/// (an `edit.transform` or `layer.translate` call) applied to it. Returns the smart object's id.
fn session(edit: (&str, Value)) -> (photocraft_engine::Session, LayerId) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("setup", |doc, _| {
        doc.layers.last_mut().unwrap().surface_mut().unwrap().fill_rect(Rect::new(50, 40, 150, 100), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute(edit.0, edit.1).unwrap();
    (s, id)
}

fn scaled() -> (photocraft_engine::Session, LayerId) {
    session(("edit.transform", json!({"scaleX": 50, "scaleY": 50})))
}

fn app_with(session: photocraft_engine::Session) -> Box<PhotocraftApp> {
    PhotocraftApp::new(session, crate::Services::default())
}

fn pending(app: &PhotocraftApp) -> Option<craft::ui::dialog::DialogId> {
    alerts::prompt_tagged::<RetainTransforms>(app)
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// The bounds of what the active layer shows: a smart object's rendering, or a layer's pixels.
fn shown(app: &PhotocraftApp) -> Rect {
    let state = app.session.active().unwrap();
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    match &layer.content {
        LayerContent::Smart(sm) => sm.cache.as_ref().unwrap().content_bounds(),
        _ => layer.surface().unwrap().content_bounds(),
    }
}

fn is_smart(app: &PhotocraftApp, id: LayerId) -> bool {
    app.session.active().unwrap().doc.layer(id).is_some_and(|l| matches!(l.content, LayerContent::Smart(_)))
}

#[test]
fn yes_is_the_default_and_keeps_the_transform() {
    let (s, id) = scaled();
    let mut app = app_with(s);
    let ctx = app.ctx().clone();
    let (placed, before) = (shown(&app), past(&app));
    app.run(COMMAND, json!({})).unwrap();
    let question = pending(&app).expect("a scaled smart object asks first");
    assert!(is_smart(&app, id), "nothing changes while the question is open");
    crate::dialogs::confirm(&mut app, &ctx, question).unwrap();
    assert!(!is_smart(&app, id));
    assert_eq!(shown(&app), placed, "the pixels keep the transform");
    assert_eq!(past(&app), before + 1);
}

#[test]
fn no_unpacks_the_contents_at_their_own_size() {
    let (s, id) = scaled();
    let mut app = app_with(s);
    let ctx = app.ctx().clone();
    let placed = shown(&app);
    app.run(COMMAND, json!({})).unwrap();
    let question = pending(&app).unwrap();
    app.framework.dialogs.set_json_field(&ctx, question, "choice", json!("alternate")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, question).unwrap();
    assert!(!is_smart(&app, id));
    let unpacked = shown(&app);
    assert!(unpacked.width() > placed.width() && unpacked.height() > placed.height(), "{unpacked:?} is larger than {placed:?}");
    assert!(unpacked.x0 < placed.x0 && unpacked.x1 > placed.x1, "and centred around where the object sat");
}

#[test]
fn cancel_changes_nothing() {
    let (s, id) = scaled();
    let mut app = app_with(s);
    let ctx = app.ctx().clone();
    let (revision, before) = (app.session.active().unwrap().revision, past(&app));
    app.run(COMMAND, json!({})).unwrap();
    let question = pending(&app).unwrap();
    crate::dialogs::cancel(&mut app, &ctx, question).unwrap();
    assert!(is_smart(&app, id));
    assert_eq!((app.session.active().unwrap().revision, past(&app)), (revision, before));
}

#[test]
fn a_moved_object_converts_without_asking() {
    let (s, id) = session(("layer.translate", json!({"dx": 30, "dy": 12})));
    let mut app = app_with(s);
    app.run(COMMAND, json!({})).unwrap();
    assert!(pending(&app).is_none());
    assert!(!is_smart(&app, id));
}

#[test]
fn automation_and_an_explicit_answer_never_ask() {
    for how in ["automation", "programmatic", "explicit"] {
        let (s, id) = scaled();
        let mut app = app_with(s);
        let placed = shown(&app);
        let params = if how == "explicit" { json!({"retainTransforms": true}) } else { json!({}) };
        app.automation_input = how == "automation";
        app.programmatic_playback = how == "programmatic";
        app.run(COMMAND, params).unwrap();
        assert!(pending(&app).is_none(), "{how} asked");
        assert!(!is_smart(&app, id), "{how} converted");
        assert_eq!(shown(&app), placed, "{how} kept the transform");
    }
}

#[test]
fn dont_show_again_is_kept_only_with_yes() {
    let (s, _) = scaled();
    let mut app = app_with(s);
    let ctx = app.ctx().clone();
    app.run(COMMAND, json!({})).unwrap();
    let question = pending(&app).unwrap();
    app.framework.dialogs.set_json_field(&ctx, question, "skip", json!(true)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, question, "choice", json!("alternate")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, question).unwrap();
    assert!(!alerts::dismissed(&app, PREF), "a No is not remembered");

    app.session.undo();
    app.run(COMMAND, json!({})).unwrap();
    let question = pending(&app).expect("asked again after a No");
    app.framework.dialogs.set_json_field(&ctx, question, "skip", json!(true)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, question).unwrap();
    assert!(alerts::dismissed(&app, PREF));

    app.session.undo();
    let placed = shown(&app);
    app.run(COMMAND, json!({})).unwrap();
    assert!(pending(&app).is_none(), "a remembered Yes converts without asking");
    assert_eq!(shown(&app), placed, "and keeps the transform");
}
