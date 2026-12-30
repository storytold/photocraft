//! A normal click on the Channels footer trash asks before deleting an alpha or spot channel or leaving Quick Mask
//! (Yes / No, modelled on `delete_brush_group_alert`); Alt+click and a row dropped on the button act at once.

use super::*;
use craft::ui::dialog::DialogId;

use crate::dialogs::alerts;

type Pending = crate::dialogs::delete_channel_prompt::Pending;

fn app_with_channels() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    app.run("channel.new", json!({"name": "Alpha 2", "fill": "white"})).unwrap();
    app
}

fn app_with_spot() -> Box<PhotocraftApp> {
    let mut app = app_with_channels();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 24})).unwrap();
    app.run("channel.newSpot", json!({"name": "Ink", "color": "#0000ff", "solidity": 100})).unwrap();
    app
}

fn names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().doc.channels.iter().map(|c| c.name.clone()).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn quick_mask_on(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.doc.quick_mask.is_some())
}

fn question(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<Pending>(app)
}

fn footer(app: &mut PhotocraftApp, ctx: &egui::Context, row: Row, mods: Mods) {
    apply_footer(app, ctx, ChannelsFooterButton::Delete, &[row], mods);
}

fn yes(app: &mut PhotocraftApp, ctx: &egui::Context) {
    crate::dialogs::confirm(app, ctx, question(app).expect("the delete question is open")).unwrap();
}

#[test]
fn yes_deletes_the_alpha_channel_in_one_step() {
    let mut app = app_with_channels();
    let ctx = app.ctx().clone();
    let before = steps(&app);
    app.run("channel.target", json!({"channel": 0})).unwrap();
    footer(&mut app, &ctx, Row::Alpha(0), Mods::default());
    let id = question(&app).expect("the trash asks first");
    let prompt = app.framework.dialogs.get::<craft::ui::dialog::StandardPrompt>().unwrap();
    let host = app.framework.host();
    assert_eq!(prompt.shown_message(host), "Delete the channel “Alpha 1”?");
    assert_eq!(prompt.shown_buttons(host).into_iter().map(|(_, label)| label).collect::<Vec<_>>(), ["Yes", "No"]);
    assert_eq!(names(&app), ["Alpha 1", "Alpha 2"], "nothing deleted while it asks");
    assert_eq!(steps(&app), before);
    yes(&mut app, &ctx);
    assert!(question(&app).is_none());
    assert_eq!(names(&app), ["Alpha 2"]);
    assert_eq!(steps(&app), before + 1, "one Delete Channel step");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Delete Channel"));
    assert_eq!(app.session.active().unwrap().channel_view.target, ChannelTarget::Composite, "the composite becomes active");
    let _ = id;
}

#[test]
fn yes_deletes_the_spot_channel() {
    let mut app = app_with_spot();
    let ctx = app.ctx().clone();
    let before = steps(&app);
    let spot = names(&app).iter().position(|name| name == "Ink").expect("the spot channel");
    app.run("channel.target", json!({"channel": spot})).unwrap();
    footer(&mut app, &ctx, Row::Alpha(spot), Mods::default());
    assert!(question(&app).is_some(), "the trash asks for a spot channel too");
    yes(&mut app, &ctx);
    assert!(!names(&app).contains(&"Ink".to_owned()), "the spot channel is deleted");
    assert_eq!(steps(&app), before + 1);
}

#[test]
fn yes_deletes_an_alpha_channel_while_quick_mask_stays_on() {
    let mut app = app_with_channels();
    let ctx = app.ctx().clone();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    app.run("channel.target", json!({"channel": 0})).unwrap();
    assert!(quick_mask_on(&app));
    footer(&mut app, &ctx, Row::Alpha(0), Mods::default());
    yes(&mut app, &ctx);
    assert_eq!(names(&app), ["Alpha 2"], "only the alpha channel is deleted");
    assert!(quick_mask_on(&app), "Quick Mask stays on");
}

#[test]
fn yes_on_the_quick_mask_row_leaves_quick_mask() {
    let mut app = app_with_channels();
    let ctx = app.ctx().clone();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let before = steps(&app);
    footer(&mut app, &ctx, Row::QuickMask, Mods::default());
    let prompt = app.framework.dialogs.get::<craft::ui::dialog::StandardPrompt>().unwrap();
    assert_eq!(prompt.shown_message(app.framework.host()), "Delete the channel “Quick Mask”?");
    assert!(quick_mask_on(&app), "still in Quick Mask while it asks");
    yes(&mut app, &ctx);
    assert!(!quick_mask_on(&app));
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Exit Quick Mask"));
    assert_eq!(steps(&app), before + 1);
}

#[test]
fn no_and_escape_change_nothing() {
    for escape in [false, true] {
        let mut app = app_with_channels();
        let ctx = app.ctx().clone();
        let (before_names, before) = (names(&app), steps(&app));
        app.run("channel.target", json!({"channel": 0})).unwrap();
        footer(&mut app, &ctx, Row::Alpha(0), Mods::default());
        let id = question(&app).expect("the question opens");
        if escape {
            crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
        } else {
            app.framework.dialogs.set_json_field(&ctx, id, "choice", json!("cancel")).unwrap();
            crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        }
        assert!(question(&app).is_none(), "escape {escape}: the question closes");
        assert_eq!((names(&app), steps(&app)), (before_names, before), "escape {escape}: document and history unchanged");
    }
    // Quick Mask: No stays in it.
    let mut app = app_with_channels();
    let ctx = app.ctx().clone();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let before = steps(&app);
    footer(&mut app, &ctx, Row::QuickMask, Mods::default());
    let id = question(&app).unwrap();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(quick_mask_on(&app) && steps(&app) == before);
}

#[test]
fn yes_after_the_document_changed_deletes_nothing() {
    let mut app = app_with_channels();
    let ctx = app.ctx().clone();
    app.run("channel.target", json!({"channel": 0})).unwrap();
    footer(&mut app, &ctx, Row::Alpha(0), Mods::default());
    assert!(question(&app).is_some());
    app.run("channel.new", json!({"name": "Later"})).unwrap();
    let (after_change, after_steps) = (names(&app), steps(&app));
    yes(&mut app, &ctx);
    assert_eq!((names(&app), steps(&app)), (after_change, after_steps), "Yes deletes no channel after a change");
    assert!(names(&app).contains(&"Alpha 1".to_owned()), "the asked-about channel survives");
}

fn app_with_type_layer() -> (Box<PhotocraftApp>, photocraft_doc::LayerId, photocraft_doc::DocId) {
    let mut app = app_with_channels();
    let layer = photocraft_doc::LayerId(app.run("type.create", json!({"text": "Hello", "size": 24})).unwrap()["layer"].as_u64().unwrap());
    let doc = app.session.active().unwrap().doc.id;
    (app, layer, doc)
}

fn refresh_type_layer(app: &mut PhotocraftApp, doc: photocraft_doc::DocId, layer: photocraft_doc::LayerId) {
    let revision = app.session.active().unwrap().revision;
    let before_steps = steps(app);
    assert!(app.session.refresh_type_layers(&[photocraft_engine::TypeLayerRef { doc, layer, first_snapshot: false }]).is_empty());
    assert!(app.session.active().unwrap().revision > revision, "the font refresh advanced the revision");
    assert_eq!(steps(app), before_steps, "the font refresh took no history step");
}

#[test]
fn yes_after_a_font_refresh_deletes_the_asked_channel() {
    let (mut app, layer, doc) = app_with_type_layer();
    let ctx = app.ctx().clone();
    app.run("channel.target", json!({"channel": 0})).unwrap();
    footer(&mut app, &ctx, Row::Alpha(0), Mods::default());
    assert!(question(&app).is_some());
    refresh_type_layer(&mut app, doc, layer);
    assert_eq!(names(&app), ["Alpha 1", "Alpha 2"], "the font refresh left the channels unchanged");
    yes(&mut app, &ctx);
    assert_eq!(names(&app), ["Alpha 2"], "the asked-about channel is still deleted after a font-only refresh");
}

#[test]
fn yes_after_a_font_refresh_and_a_sibling_channel_change_deletes_nothing() {
    let (mut app, layer, doc) = app_with_type_layer();
    let ctx = app.ctx().clone();
    app.run("channel.target", json!({"channel": 0})).unwrap();
    footer(&mut app, &ctx, Row::Alpha(0), Mods::default());
    assert!(question(&app).is_some());
    refresh_type_layer(&mut app, doc, layer);
    app.run("channel.new", json!({"name": "Later"})).unwrap();
    let (after_change, after_steps) = (names(&app), steps(&app));
    yes(&mut app, &ctx);
    assert_eq!((names(&app), steps(&app)), (after_change, after_steps), "a sibling channel change still refuses, font refresh or not");
    assert!(names(&app).contains(&"Alpha 1".to_owned()), "the asked-about channel survives");
}

#[test]
fn yes_on_the_quick_mask_row_after_a_font_refresh_leaves_quick_mask() {
    let (mut app, layer, doc) = app_with_type_layer();
    let ctx = app.ctx().clone();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    footer(&mut app, &ctx, Row::QuickMask, Mods::default());
    assert!(question(&app).is_some());
    refresh_type_layer(&mut app, doc, layer);
    assert!(quick_mask_on(&app), "the font refresh left the same Quick Mask on");
    yes(&mut app, &ctx);
    assert!(!quick_mask_on(&app), "the asked Quick Mask is still left after a font-only refresh");
}

#[test]
fn control_yes_on_the_quick_mask_row_after_exit_and_reenter_reports_the_refusal() {
    let mut app = app_with_channels();
    let ctx = app.ctx().clone();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    footer(&mut app, &ctx, Row::QuickMask, Mods::default());
    assert!(question(&app).is_some());
    app.run("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let after_reenter = steps(&app);
    assert!(quick_mask_on(&app), "a new Quick Mask is on, but it is not the one asked about");
    let reply = control(&mut app, "ui.dialog.confirm", json!({"choice": "yes"}));
    assert_eq!(reply["ok"], json!(false), "{reply}");
    assert!(reply["error"].as_str().is_some_and(|error| error.contains("document changed")), "{reply}");
    assert!(question(&app).is_some(), "the question stays open");
    assert!(quick_mask_on(&app) && steps(&app) == after_reenter, "the re-entered Quick Mask is untouched");
}

#[test]
fn alt_click_and_a_drop_act_at_once() {
    let mut app = app_with_channels();
    let ctx = app.ctx().clone();
    app.run("channel.target", json!({"channel": 0})).unwrap();
    footer(&mut app, &ctx, Row::Alpha(0), Mods { alt: true, ..Mods::NONE });
    assert!(question(&app).is_none(), "Alt+click asks nothing");
    assert_eq!(names(&app), ["Alpha 2"], "Alt+click deletes at once");

    let mut app = app_with_channels();
    apply_footer_drop(&mut app, ChannelsFooterButton::Delete, &[Row::Alpha(1)]);
    assert!(question(&app).is_none(), "a drop asks nothing");
    assert_eq!(names(&app), ["Alpha 1"], "a drop deletes at once");
}

#[test]
fn direct_channel_delete_never_asks() {
    let mut app = app_with_channels();
    app.run("channel.delete", json!({"channel": 0})).unwrap();
    assert!(question(&app).is_none());
    assert_eq!(names(&app), ["Alpha 2"]);
}

fn control(app: &mut PhotocraftApp, method: &str, extra: serde_json::Value) -> serde_json::Value {
    let id = question(app).expect("the delete question is open");
    let mut params = json!({"dialog": id.value().to_string()});
    for (key, value) in extra.as_object().into_iter().flatten() {
        params[key] = value.clone();
    }
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &request) {
        craft::automation::Reply::Done(reply) => reply,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

#[test]
fn control_yes_after_a_change_reports_the_refusal_and_keeps_the_question() {
    for default in [false, true] {
        let mut app = app_with_channels();
        let ctx = app.ctx().clone();
        app.run("channel.target", json!({"channel": 0})).unwrap();
        footer(&mut app, &ctx, Row::Alpha(0), Mods::default());
        app.run("channel.new", json!({"name": "Later"})).unwrap();
        let (after_change, after_steps) = (names(&app), steps(&app));
        let reply = if default { control(&mut app, "ui.dialog.confirm", json!({})) } else { control(&mut app, "ui.dialog.confirm", json!({"choice": "yes"})) };
        assert_eq!(reply["ok"], json!(false), "default {default}: {reply}");
        assert!(reply["error"].as_str().is_some_and(|error| error.contains("document changed")), "default {default}: {reply}");
        assert!(question(&app).is_some(), "default {default}: the question stays open");
        assert_eq!((names(&app), steps(&app)), (after_change, after_steps), "default {default}: nothing deleted");
    }
}

#[test]
fn control_yes_deletes_and_no_keeps_the_channel() {
    let mut app = app_with_channels();
    let ctx = app.ctx().clone();
    app.run("channel.target", json!({"channel": 0})).unwrap();
    footer(&mut app, &ctx, Row::Alpha(0), Mods::default());
    assert_eq!(control(&mut app, "ui.dialog.confirm", json!({"choice": "no"}))["ok"], json!(true));
    assert_eq!(names(&app), ["Alpha 1", "Alpha 2"], "No deletes nothing");
    footer(&mut app, &ctx, Row::Alpha(0), Mods::default());
    assert_eq!(control(&mut app, "ui.dialog.confirm", json!({"choice": "yes"}))["ok"], json!(true));
    assert_eq!(names(&app), ["Alpha 2"]);
}

fn quick_mask_asked_with_pending_remove_stroke() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = app_with_channels();
    let ctx = app.ctx().clone();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    footer(&mut app, &ctx, Row::QuickMask, Mods::default());
    assert!(question(&app).is_some(), "the Quick Mask question is open");
    app.ui.tool = crate::state::Tool::Remove;
    crate::retouch_ui::remove_pending_add(&mut app, &[[10.0, 10.0, 1.0], [40.0, 10.0, 1.0]]);
    assert_eq!(app.remove_pending.len(), 1, "an actual Remove stroke waits");
    (app, ctx)
}

#[test]
fn control_yes_on_the_quick_mask_row_with_pending_remove_strokes_reports_the_refusal() {
    let (mut app, _ctx) = quick_mask_asked_with_pending_remove_stroke();
    let before = steps(&app);
    let reply = control(&mut app, "ui.dialog.confirm", json!({"choice": "yes"}));
    assert_eq!(reply["ok"], json!(false), "{reply}");
    assert!(reply["error"].as_str().is_some_and(|error| error.contains("Remove strokes")), "{reply}");
    assert!(question(&app).is_some(), "the question stays open");
    assert!(quick_mask_on(&app) && steps(&app) == before, "Quick Mask and history are untouched");
    assert_eq!(app.remove_pending.len(), 1, "the waiting stroke is untouched");
    // The success control: once the stroke is reset, the same open question confirms.
    assert!(crate::retouch_ui::remove_pending_cancel(&mut app));
    assert_eq!(control(&mut app, "ui.dialog.confirm", json!({"choice": "yes"}))["ok"], json!(true));
    assert!(question(&app).is_none());
    assert!(!quick_mask_on(&app));
}

#[test]
fn control_no_on_the_quick_mask_row_keeps_quick_mask_and_pending_remove_strokes() {
    let (mut app, _ctx) = quick_mask_asked_with_pending_remove_stroke();
    let before = steps(&app);
    assert_eq!(control(&mut app, "ui.dialog.confirm", json!({"choice": "no"}))["ok"], json!(true));
    assert!(question(&app).is_none());
    assert!(quick_mask_on(&app) && steps(&app) == before);
    assert_eq!(app.remove_pending.len(), 1, "No drops no waiting stroke");
}

#[test]
fn control_yes_on_the_quick_mask_row_succeeds_despite_a_stale_prior_error() {
    let mut app = app_with_channels();
    let ctx = app.ctx().clone();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    footer(&mut app, &ctx, Row::QuickMask, Mods::default());
    assert!(question(&app).is_some());
    app.ui.status = "an earlier refusal".into();
    app.ui.status_error = true;
    assert_eq!(control(&mut app, "ui.dialog.confirm", json!({"choice": "yes"}))["ok"], json!(true));
    assert!(question(&app).is_none());
    assert!(!quick_mask_on(&app));
}
