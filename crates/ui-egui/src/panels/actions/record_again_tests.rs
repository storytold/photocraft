//! Record Again uses the real editor while retaining the selected step and permissions. These trials read the dialog
//! host (`app.framework`), so they live in the crate.
use photocraft_engine::actions_cmds::ActionsExt;
use std::sync::atomic::{AtomicUsize, Ordering};

use craft::automation::ui::actions::{ActionSelection, ActionsPanelCommands};
use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamKind};
use craft::ui::runtime::commands::CommandRef;
use egui_kittest::Harness;
use photocraft_engine::actions_cmds::{Action, ActionStep};
use photocraft_engine::{EngineError, Session};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};

/// Draw the actual dialog host over one selected command, without a GPU or file service.
pub(super) fn harness(command: &str, params: Value) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width":8,"height":6})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let mut action = Action::new("A", vec![ActionStep::new(command, params), ActionStep::new("select.all", json!({}))]);
    action.disabled.insert(0);
    action.dialogs.insert(0);
    app.session.actions_mut().list.push(action).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Step(0, 0));
    let mut h =
        Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 760.0)).build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(3);
    h
}

/// One control request through the public channel; the reply is the request's answer.
fn control(h: &mut Harness<'static, Box<PhotocraftApp>>, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new(method, params);
    let reply = match handle(h.state_mut(), &ctx, &request) {
        Reply::Done(reply) => reply,
        _ => panic!("{method} answers at once"),
    };
    h.run_steps(3);
    reply
}

/// Open by firing the panel menu's Record Again row, preserving its selected-step and enablement checks.
pub(super) fn open(h: &mut Harness<'static, Box<PhotocraftApp>>) -> DialogId {
    let ctx = h.ctx.clone();
    assert!(super::menu::run_fired(h.state_mut(), &ctx, &CommandRef::from(ActionsPanelCommands::RecordAgain)), "the Actions panel owns the row");
    h.run_steps(3);
    h.state().framework.dialogs.stack().top().expect("the editor opened")
}

/// Sets one field of dialog `id` as an agent would.
fn set_field(h: &mut Harness<'static, Box<PhotocraftApp>>, id: DialogId, field: &str, value: Value) -> Value {
    control(h, "ui.dialog.set", json!({"dialog": id, "field": field, "value": value}))
}

/// Answers OK on dialog `id`; the error is the reason the dialog refused.
pub(super) fn confirm(h: &mut Harness<'static, Box<PhotocraftApp>>, id: DialogId) -> Result<(), String> {
    let reply = control(h, "ui.dialog.confirm", json!({"dialog": id}));
    if reply["ok"] == true { Ok(()) } else { Err(reply["error"].as_str().unwrap_or("refused").to_string()) }
}

/// Cancels dialog `id`.
fn cancel(h: &mut Harness<'static, Box<PhotocraftApp>>, id: DialogId) {
    control(h, "ui.dialog.cancel", json!({"dialog": id}));
}

/// The number the open dialog `id` lists under `key`, whatever kind of hosted dialog it is.
fn number(h: &Harness<'static, Box<PhotocraftApp>>, id: DialogId, key: &str) -> Option<f64> {
    h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id)?.fields?.get(key)?.as_f64()
}

/// Whether dialog `id` is still open.
fn is_open(h: &Harness<'static, Box<PhotocraftApp>>, id: DialogId) -> bool {
    h.state().framework.dialogs.stack().contains(id)
}

/// A resize with different recorded and document sizes exposes seeding from the wrong source.
fn sizing() -> Harness<'static, Box<PhotocraftApp>> {
    harness("image.imageSize", json!({"width":4,"height":3,"resample":"nearest"}))
}

/// Cancel preserves the step and document; OK runs only that step and stores its new settings.
#[test]
fn seeded_editor_cancels_or_updates_only_the_original_step() {
    let mut h = sizing();
    let original = h.state().session.actions().list.clone();
    let revision = h.state().session.active().unwrap().revision;
    let dialog = open(&mut h);
    assert_eq!(number(&h, dialog, "width"), Some(4.0));
    assert_eq!(number(&h, dialog, "height"), Some(3.0));
    cancel(&mut h, dialog);
    assert_eq!(h.state().session.actions().list, original);
    assert_eq!(h.state().session.active().unwrap().revision, revision);
    assert!(!is_open(&h, dialog));
    let dialog = open(&mut h);
    set_field(&mut h, dialog, "constrain", json!(false));
    assert_eq!(set_field(&mut h, dialog, "width", json!(6))["ok"], true);
    assert_eq!(set_field(&mut h, dialog, "height", json!(5))["ok"], true);
    confirm(&mut h, dialog).unwrap();
    assert!(!h.state().dialog_open());
    let action = h.state().session.actions().list.action(0).unwrap();
    assert_eq!(action.steps.len(), 2);
    assert_eq!(action.steps[0].params["width"].as_f64(), Some(6.0));
    assert!(action.disabled.contains(&0));
    assert!(action.dialogs.contains(&0));
    assert_eq!(h.state().session.active().unwrap().doc.size, photocraft_engine::doc::Size::new(6, 5));
    assert!(h.state().session.active().unwrap().doc.selection.is_none());
}

/// Permit initial settings while denying a later edit even if the current gate is removed.
fn limited_resize(id: &str, params: &Value) -> photocraft_engine::Result<()> {
    if id == "image.imageSize" && params.get("width").and_then(Value::as_f64).is_some_and(|w| w >= 10.0) {
        Err(EngineError::Other("resize denied".into()))
    } else {
        Ok(())
    }
}

/// Changed definitions/documents, retained denials, invalid settings and retargeting cannot overwrite.
#[test]
fn stale_denied_or_failed_edit_preserves_the_stored_step() {
    for mode in ["action-stale", "document-stale", "denied", "retargeted", "failed"] {
        let mut h = sizing();
        if mode == "denied" {
            h.state_mut().session.authorize = Some(limited_resize);
        }
        let dialog = open(&mut h);
        // Whether the dialog took the edit: a value its row cannot show is refused when it is set.
        let mut accepted = true;
        match mode {
            "action-stale" => {
                h.state_mut().run("actions.rename", json!({"action":"A","name":"Changed"})).unwrap();
            }
            "document-stale" => {
                h.state_mut().run("file.new", json!({"width":3,"height":3})).unwrap();
            }
            "denied" => {
                h.state_mut().session.authorize = None;
                assert_eq!(set_field(&mut h, dialog, "width", json!(10))["ok"], true);
            }
            "retargeted" => {
                let other = ActionStep::new("select.all", json!({}));
                h.state_mut().session.actions_mut().list.replace_step(0, 0, other).unwrap();
            }
            _ => {
                accepted = set_field(&mut h, dialog, "percent", json!(-1))["ok"] == true;
            }
        }
        let original = h.state().session.actions().list.clone();
        let revision = h.state().session.active().unwrap().revision;
        if accepted {
            assert!(confirm(&mut h, dialog).is_err(), "{mode}");
        }
        assert_eq!(h.state().session.actions().list, original, "{mode}");
        assert_eq!(h.state().session.active().unwrap().revision, revision, "{mode}");
        cancel(&mut h, dialog);
        let retry = open(&mut h);
        cancel(&mut h, retry);
    }
}

/// Confirmation of an impostor dialog leaves the original editor's private state intact.
#[test]
fn another_dialog_cannot_consume_the_selected_step() {
    let mut h = sizing();
    let original = h.state().session.actions().list.clone();
    let real = open(&mut h);
    let key = h.state().framework.dialogs.open_dialogs().into_iter().find(|open| open.id == real).and_then(|open| open.key).expect("the editor has a key");
    // A second hosted dialog with the same key and values, as another opener could make it.
    let impostor_key = key.clone();
    let ctx = h.ctx.clone();
    let fake = h.state_mut().framework.dialogs.open(
        HostedParamDialog::new(&ctx, key, DialogFields::new(), move |fields: &mut DialogFields| {
            let rows = vec![
                Param::new("width", "Width", ParamKind::number(None, None, 4.0, 1.0, 0)),
                Param::new("height", "Height", ParamKind::number(None, None, 3.0, 1.0, 0)),
            ];
            ParamDialog::command(impostor_key.clone(), "Impostor", rows).values(Bind::bound(fields))
        })
        .instance("impostor"),
    );
    h.run_steps(3);
    let _ = confirm(&mut h, fake);
    assert_eq!(h.state().session.actions().list, original, "the impostor's answer does not touch the stored step");
    assert!(is_open(&h, real), "the real editor is still waiting for its own answer");
    confirm(&mut h, real).unwrap();
    assert_eq!(h.state().session.active().unwrap().doc.size, photocraft_engine::doc::Size::new(4, 3));
}

/// One pass of the preview routes the canvas draws: the filter route, then the adjustment route. The canvas asks them
/// both before it draws, and each checks the retained caller itself.
fn preview_routes(app: &mut PhotocraftApp, ctx: &egui::Context) {
    crate::canvas::ensure_filter_preview(app, 0, ctx);
    crate::dialogs::adjust_preview::display_doc(app, 0);
}

static PREVIEW_CHECKS: AtomicUsize = AtomicUsize::new(0);

/// Count actual preview authorization and refuse LUT paths or edited blur and gamma settings.
fn preview_gate(id: &str, params: &Value) -> photocraft_engine::Result<()> {
    if matches!(id, "filter.blur.gaussianBlur" | "image.adjustments.levels" | "image.adjustments.colorLookup") {
        PREVIEW_CHECKS.fetch_add(1, Ordering::SeqCst);
        if params.get("file").is_some() || ["radius", "gamma"].iter().any(|key| params.get(key).and_then(Value::as_f64).is_some_and(|v| v > 2.0)) {
            return Err(EngineError::Other("preview denied".into()));
        }
    }
    Ok(())
}

/// Both real preview routes check the retained caller before evaluating changed settings or LUT files.
#[test]
fn filter_and_adjustment_previews_retain_permissions_before_evaluation() {
    for command in ["filter.blur.gaussianBlur", "image.adjustments.levels", "image.adjustments.colorLookup"] {
        let params = if command.starts_with("filter.") {
            json!({"radius":1})
        } else {
            photocraft_engine::adjust_params::to_params(
                &photocraft_engine::adjust_params::default_for(command.strip_prefix("image.adjustments.").unwrap(), photocraft_engine::doc::ColorMode::Rgb)
                    .unwrap(),
            )
        };
        let mut h = harness(command, params);
        h.state_mut().session.authorize = Some(preview_gate);
        let dialog = open(&mut h);
        h.state_mut().session.authorize = None;
        let context = h.ctx.clone();
        PREVIEW_CHECKS.store(0, Ordering::SeqCst);
        preview_routes(h.state_mut(), &context);
        assert!(PREVIEW_CHECKS.load(Ordering::SeqCst) > 0, "the permitted real preview request is authorized: {command}");
        if command == "image.adjustments.levels" {
            assert!(crate::dialogs::adjust_preview::display_doc(h.state_mut(), 0).is_some(), "the permitted adjustment preview is evaluated");
        }
        let original = h.state().session.actions().list.clone();
        let revision = h.state().session.active().unwrap().revision;
        if command.starts_with("filter.") {
            set_field(&mut h, dialog, "radius", json!(8));
        } else if command == "image.adjustments.levels" {
            set_field(&mut h, dialog, "gamma", json!(8));
            // This route parses settings even with Preview off; authorization must precede it.
            set_field(&mut h, dialog, "preview", json!(false));
        } else {
            set_field(&mut h, dialog, "file", json!("/outside/forbidden.cube"));
        }
        PREVIEW_CHECKS.store(0, Ordering::SeqCst);
        preview_routes(h.state_mut(), &context);
        assert!(PREVIEW_CHECKS.load(Ordering::SeqCst) > 0, "the changed actual request was refused before evaluation: {command}");
        assert_eq!(h.state().session.actions().list, original);
        assert_eq!(h.state().session.active().unwrap().revision, revision);
        let answer = confirm(&mut h, dialog);
        assert!(answer.is_err(), "OK with the changed settings is refused: {command}");
        assert_eq!(h.state().session.actions().list, original);
    }
}

/// A Record Again editor of Define Pattern holds OK on a blank name like the menu dialog does (#14302), and a name
/// accepts it.
#[test]
fn record_again_define_pattern_refuses_a_blank_name() {
    let mut h = harness("edit.definePattern", json!({"name": "Dots"}));
    let id = open(&mut h);
    set_field(&mut h, id, "name", json!("   "));
    assert!(confirm(&mut h, id).is_err(), "a blank name is refused");
    assert!(is_open(&h, id), "the editor stays open");
    set_field(&mut h, id, "name", json!("Dots"));
    assert!(confirm(&mut h, id).is_ok(), "a named pattern is accepted");
}

/// Record Again on a Duplicate Image step stores the edit in the recorded step: OK changes the step and, as for any
/// step, runs it once (one copy). The menu's dialog would have duplicated the document and left the step alone.
#[test]
fn record_again_duplicate_image_stores_the_edit_in_the_step() {
    let mut h = harness("image.duplicate", json!({"name": "Old", "mergedOnly": false}));
    let documents = h.state().session.documents().len();
    let before = h.state().session.actions().list.action(0).unwrap().steps[0].params.clone();
    let id = open(&mut h);
    set_field(&mut h, id, "mergedOnly", json!(true));
    confirm(&mut h, id).unwrap();
    let after = h.state().session.actions().list.action(0).unwrap().steps[0].params.clone();
    assert_ne!(after, before, "the recorded step holds the edit");
    assert_eq!(after["mergedOnly"], json!(true));
    assert_eq!(h.state().session.documents().len(), documents + 1, "the step ran once");
}

/// A recorded Convert to Frame step over a selected shape layer named "Badge".
fn frame_step(params: Value) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness("layer.frame.convert", params);
    let app = h.state_mut();
    app.run("shape.create", json!({"kind": "rect", "rect": [1, 1, 5, 4], "fill": "#e07020"})).unwrap();
    app.run("layer.setProps", json!({"name": "Badge"})).unwrap();
    h
}

/// The active layer's name, and whether it is a frame.
fn active_frame(h: &Harness<'static, Box<PhotocraftApp>>) -> (String, bool) {
    let st = h.state().session.active().unwrap();
    let layer = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap();
    (layer.name.clone(), layer.frame.is_some())
}

/// #29647: OK in a Convert to Frame step's editor converts the layer and updates the step, whether the step recorded a
/// name, had none, or got another one typed. An empty name stays out of the step.
#[test]
fn record_again_convert_to_frame_takes_its_name() {
    // (recorded, typed, name of the frame, name the step keeps)
    for (recorded, typed, frame, kept) in [
        (json!({"name": "Photo"}), None, "Photo", json!("Photo")),
        (json!({}), None, "Badge", Value::Null),
        (json!({"name": "Photo"}), Some("Cover"), "Cover", json!("Cover")),
        (json!({}), Some("Cover"), "Cover", json!("Cover")),
        (json!({"name": "Photo"}), Some(""), "Badge", Value::Null),
    ] {
        let case = format!("{recorded}, typed {typed:?}");
        let mut h = frame_step(recorded);
        let id = open(&mut h);
        if let Some(name) = typed {
            assert_eq!(set_field(&mut h, id, "name", json!(name))["ok"], true, "{case}");
        }
        assert_eq!(confirm(&mut h, id), Ok(()), "{case}");
        assert_eq!(active_frame(&h), (frame.to_owned(), true), "{case}");
        assert_eq!(h.state().session.actions().list.action(0).unwrap().steps[0].params["name"], kept, "{case}");
    }
}

/// A step recorded for a layer it names converts that layer, not the active one, and keeps naming it.
#[test]
fn record_again_convert_to_frame_keeps_the_layer_the_step_names() {
    let mut h = frame_step(json!({"layer": "Badge"}));
    h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [2, 2, 7, 5], "fill": "#2070e0"})).unwrap();
    let id = open(&mut h);
    assert_eq!(confirm(&mut h, id), Ok(()));
    let app = h.state();
    let frames = app.session.active().unwrap().doc.layers.iter().filter(|l| l.frame.is_some()).map(|l| l.name.as_str()).collect::<Vec<_>>();
    assert_eq!(frames, ["Badge"]);
    assert_eq!(app.session.actions().list.action(0).unwrap().steps[0].params["layer"], "Badge");
}

#[test]
fn image_size_record_again_keeps_or_edits_reduce_noise_on_the_step() {
    let mut h = harness("image.imageSize", json!({"width": 16, "height": 12, "resample": "preserveDetails", "noise": 100}));
    for (typed, kept) in [(None, 100), (Some(30), 30)] {
        let dialog = open(&mut h);
        assert_eq!(number(&h, dialog, "noise"), Some(100.0), "the row opens on the recorded value");
        if let Some(typed) = typed {
            assert_eq!(set_field(&mut h, dialog, "noise", json!(typed))["ok"], true);
        }
        confirm(&mut h, dialog).unwrap();
        let action = h.state().session.actions().list.action(0).unwrap();
        assert_eq!(action.steps[0].params["noise"], json!(kept));
        assert_eq!(action.steps[0].params["resample"], json!("preserveDetails"));
    }
}

/// #32434: Record Again runs the step on OK, so a step on a position-locked type layer answers with the alert at once
/// and stays; a step on another layer is recorded again although the locked one is selected.
#[test]
fn warp_text_record_again_is_judged_by_the_steps_own_layer() {
    let mut h = harness("type.warpText", json!({"style": "arc", "bend": 10}));
    let app = h.state_mut();
    app.run("type.create", json!({"x": 1, "y": 5, "text": "A", "size": 4})).unwrap();
    let free = app.session.active().unwrap().active_layer.unwrap();
    app.run("type.create", json!({"x": 1, "y": 5, "text": "B", "size": 4})).unwrap();
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    let step = |h: &Harness<'static, Box<PhotocraftApp>>| h.state().session.actions().list.actions()[0].steps[0].params.clone();
    let stored = step(&h);

    let alert = open(&mut h);
    assert_eq!(number(&h, alert, "bend"), None, "the alert, not the editor");
    confirm(&mut h, alert).unwrap();
    assert_eq!(step(&h), stored);

    let own = ActionStep::new("type.warpText", json!({"style": "arc", "bend": 10, "layer": free.0}));
    h.state_mut().session.actions_mut().list.replace_step(0, 0, own).unwrap();
    let editor = open(&mut h);
    set_field(&mut h, editor, "bend", json!(30));
    confirm(&mut h, editor).unwrap();
    assert_eq!(step(&h)["bend"].as_f64(), Some(30.0));
}

/// #32434: the engine refuses first while a selection floats, and Record Again still shows the alert.
#[test]
fn warp_text_record_again_shows_the_alert_while_a_selection_floats() {
    let mut h = harness("type.warpText", json!({"style": "arc", "bend": 10}));
    let app = h.state_mut();
    let painted = app.session.active().unwrap().active_layer.unwrap();
    app.run("type.create", json!({"x": 1, "y": 5, "text": "A", "size": 4})).unwrap();
    let text = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    app.run("layer.select", json!({"layer": painted.0})).unwrap();
    app.session
        .edit("paint", |doc, _| {
            doc.layer_mut(painted).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 8, 6), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("select.rect", json!({"x": 1, "y": 1, "width": 4, "height": 3})).unwrap();
    app.run("select.float", json!({"dx": 1, "dy": 0})).unwrap();
    app.session.restore_layer_selection(Some(text), &[text], Some(text)).unwrap();
    assert!(app.session.active().unwrap().floating.is_some(), "selecting the type layer keeps the piece");

    open(&mut h);
    let dialogs: Vec<_> = h.state().framework.dialogs.open_dialogs();
    assert_eq!(dialogs.len(), 1, "the alert, not the editor");
    let message = dialogs[0].fields.as_ref().and_then(|fields| fields.get("message")?.as_str().map(str::to_owned));
    assert_eq!(message.as_deref(), Some(photocraft_engine::type_extra_cmds::WARP_TEXT_LOCKED));
    assert!(h.state().session.active().unwrap().floating.is_some());
}

/// A Pattern Fill step's Record Again editor is the generic step editor, not the menu's New Layer form: OK replaces
/// the step, and the layer properties it recorded, which the editor has no rows for, stay in it.
#[test]
fn record_again_pattern_fill_replaces_the_step_and_keeps_its_layer_properties() {
    let recorded =
        json!({"pattern": "Checkerboard", "scale": 150, "name": "Fancy", "labelColor": "blue", "mode": "Multiply", "opacity": 0.5, "clipped": false});
    let mut h = harness("layer.newFillLayer.pattern", recorded);
    // The editor sends its Path row's default, the work path, which the step then needs.
    let outline = json!({"subpaths": [{"closed": true, "knots": [[1, 1], [6, 1], [6, 5]]}]});
    h.state_mut().run("path.set", json!({"name": "work", "path": outline})).unwrap();
    let id = open(&mut h);
    assert_eq!(number(&h, id, "scale"), Some(150.0));
    for key in ["name", "labelColor", "mode", "opacity", "clipped"] {
        assert!(
            h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.fields).is_some_and(|f| f.get(key).is_none()),
            "{key}"
        );
    }
    assert_eq!(set_field(&mut h, id, "scale", json!(200))["ok"], true);
    confirm(&mut h, id).unwrap();
    assert!(!is_open(&h, id));
    let step = &h.state().session.actions().list.action(0).unwrap().steps[0];
    assert_eq!(step.params["scale"].as_f64(), Some(200.0), "{}", step.params);
    assert_eq!(
        (step.params["name"].as_str(), step.params["labelColor"].as_str(), step.params["mode"].as_str()),
        (Some("Fancy"), Some("blue"), Some("Multiply"))
    );
    assert_eq!(step.params["opacity"].as_f64(), Some(0.5));
}

#[test]
fn record_again_tree_preserves_omitted_and_numeric_leaves_type() {
    // 1. An existing Tree step that omits `leavesType` keeps it omitted when confirmed unchanged
    //    (even after another Tree dialog remembered a different choice) or when editing another field.
    let mut h = harness(crate::filter_dialog::TREE_FILTER, json!({"baseTreeType": 2, "defaultLeaves": false, "leavesColor": "#cc4411"}));
    let fresh = crate::filter_dialog::open(h.state_mut(), crate::filter_dialog::TREE_FILTER).unwrap();
    h.run_steps(3);
    assert_eq!(set_field(&mut h, fresh, "defaultLeaves", json!(false))["ok"], true);
    assert_eq!(set_field(&mut h, fresh, "leavesType", json!("7"))["ok"], true);
    confirm(&mut h, fresh).unwrap();

    let id = open(&mut h);
    confirm(&mut h, id).unwrap();
    let step = &h.state().session.actions().list.action(0).unwrap().steps[0];
    assert!(step.params.get("leavesType").is_none(), "confirming unchanged must preserve omitted leavesType: {}", step.params);
    assert_eq!(step.params["defaultLeaves"], json!(false));

    let id = open(&mut h);
    assert_eq!(set_field(&mut h, id, "lightDirection", json!(4))["ok"], true);
    confirm(&mut h, id).unwrap();
    let step = &h.state().session.actions().list.action(0).unwrap().steps[0];
    assert!(step.params.get("leavesType").is_none(), "editing an unrelated field must preserve omitted leavesType: {}", step.params);
    assert_eq!(step.params["lightDirection"].as_f64(), Some(4.0));

    // Explicitly selecting a leaf shape (including shape "1") records it on confirmation.
    let id = open(&mut h);
    assert_eq!(set_field(&mut h, id, "leavesType", json!("1"))["ok"], true);
    confirm(&mut h, id).unwrap();
    let step = &h.state().session.actions().list.action(0).unwrap().steps[0];
    assert_eq!(step.params["leavesType"], json!("1"));

    // 2. Recorded integer (3) and whole-number float (3.0) values both reopen and confirm as "3".
    for recorded in [json!(3), json!(3.0)] {
        let mut h = harness(crate::filter_dialog::TREE_FILTER, json!({"baseTreeType": 1, "defaultLeaves": false, "leavesType": recorded}));
        let id = open(&mut h);
        let shown =
            h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.fields).and_then(|f| f.get("leavesType").cloned());
        assert_eq!(shown, Some(json!("3")), "recorded {recorded} should reopen as \"3\"");
        confirm(&mut h, id).unwrap();
        let step = &h.state().session.actions().list.action(0).unwrap().steps[0];
        assert_eq!(step.params["leavesType"], json!("3"), "recorded {recorded} should confirm as \"3\"");
    }

    // 3. A fraction rounds to the shape the command draws (3.5 draws shape 4), as the command reads it.
    let mut h = harness(crate::filter_dialog::TREE_FILTER, json!({"baseTreeType": 1, "defaultLeaves": false, "leavesType": 3.5}));
    let id = open(&mut h);
    let shown = h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.fields).and_then(|f| f.get("leavesType").cloned());
    assert_eq!(shown, Some(json!("4")), "a fractional leavesType shows the shape it draws");
    confirm(&mut h, id).unwrap();
    let step = &h.state().session.actions().list.action(0).unwrap().steps[0];
    assert_eq!(step.params["leavesType"], json!("4"), "confirming keeps the shape the step draws");
}

/// Paused playback opens a step the schema would refuse (Record Again refuses it) on the shape the command draws: the
/// renderer clamps `leavesType` to 1..=16 and the command reads a whole-number string as a number.
#[test]
fn a_recorded_tree_step_beyond_the_last_shape_opens_on_the_shape_it_draws() {
    let tree = crate::filter_dialog::TREE_FILTER;
    for (recorded, shape) in [(json!(20), "16"), (json!("20"), "16"), (json!(" 7 "), "7"), (json!(0), "1"), (json!("0"), "1"), (json!(4_000_000_000u64), "16")]
    {
        let mut h = harness(tree, json!({}));
        let app = h.state_mut();
        let editor = super::open_recorded_editor(app, tree, &json!({"defaultLeaves": false, "leavesType": recorded})).unwrap();
        crate::dialogs::testing::show(app);
        let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(editor).expect("the dialog is open");
        let sent = crate::filter_dialog::command_params(tree, dialog.fields());
        assert_eq!(sent["leavesType"], json!(shape), "recorded {recorded} opens as shape {shape}");
    }

    // A negative value or one past u32::MAX is refused by the command, so it is left as it is.
    for recorded in [json!(-3), json!(5_000_000_000u64), json!("-3")] {
        let mut h = harness(tree, json!({}));
        let app = h.state_mut();
        let editor = super::open_recorded_editor(app, tree, &json!({"defaultLeaves": false, "leavesType": recorded})).unwrap();
        crate::dialogs::testing::show(app);
        let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(editor).expect("the dialog is open");
        let sent = crate::filter_dialog::command_params(tree, dialog.fields());
        assert_eq!(sent["leavesType"], json!("1"), "recorded {recorded} is not read as a shape");
    }
}

/// Alt+Reset on a recorded Tree step that left `leavesType` out keeps it out; OK records none until a shape is chosen.
#[test]
fn record_again_tree_reset_keeps_omitted_leaves_type_omitted() {
    use egui_kittest::kittest::Queryable;
    let mut h = harness(crate::filter_dialog::TREE_FILTER, json!({"baseTreeType": 2, "defaultLeaves": false}));
    let id = open(&mut h);
    h.get_by_label("Cancel").click_modifiers(egui::Modifiers::ALT);
    h.run_steps(5);
    confirm(&mut h, id).unwrap();
    let step = &h.state().session.actions().list.action(0).unwrap().steps[0];
    assert!(step.params.get("leavesType").is_none(), "Reset must not write a leavesType: {}", step.params);

    // A shape the user chose before Reset goes with the other values: Reset leaves it out again.
    let id = open(&mut h);
    assert_eq!(set_field(&mut h, id, "leavesType", json!("5"))["ok"], true);
    h.get_by_label("Cancel").click_modifiers(egui::Modifiers::ALT);
    h.run_steps(5);
    confirm(&mut h, id).unwrap();
    let step = &h.state().session.actions().list.action(0).unwrap().steps[0];
    assert!(step.params.get("leavesType").is_none(), "Reset after choosing a shape goes back to none: {}", step.params);
}

/// A recorded Tree step with a colour but no flag opens on the flags the command draws it with, and the flags it names stay.
#[test]
fn a_recorded_tree_colour_without_its_flag_opens_with_the_flag_the_command_infers() {
    let tree = crate::filter_dialog::TREE_FILTER;
    let opened = |step: Value| {
        let mut h = harness(tree, json!({}));
        let app = h.state_mut();
        let editor = super::open_recorded_editor(app, tree, &step).unwrap();
        crate::dialogs::testing::show(app);
        let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(editor).expect("the dialog is open");
        crate::filter_dialog::command_params(tree, dialog.fields())
    };
    let sent = opened(json!({"leavesColor": "#cc4411", "leavesType": "3", "branchesColor": "#112233"}));
    assert_eq!(sent["defaultLeaves"], json!(false));
    assert_eq!(sent["customBranchColor"], json!(true));
    assert_eq!(sent["leavesColor"], json!("#cc4411"));
    assert_eq!(sent["leavesType"], json!("3"));

    // Flags the step names are not changed; a step with no colour keeps the dialog's defaults.
    let sent = opened(json!({"defaultLeaves": true, "leavesColor": "#cc4411", "customBranchColor": false, "branchesColor": "#112233"}));
    assert_eq!(sent["defaultLeaves"], json!(true));
    assert_eq!(sent["customBranchColor"], json!(false));
    let sent = opened(json!({"baseTreeType": 2}));
    assert_eq!(sent["defaultLeaves"], json!(true));
    assert_eq!(sent["customBranchColor"], json!(false));
}

/// A Tree step recorded with no parameters at all leaves `leavesType` out as well, as one with other parameters does.
#[test]
fn record_again_empty_tree_step_keeps_leaves_type_omitted() {
    let mut h = harness(crate::filter_dialog::TREE_FILTER, json!({}));
    let id = open(&mut h);
    confirm(&mut h, id).unwrap();
    let step = &h.state().session.actions().list.action(0).unwrap().steps[0];
    assert!(step.params.get("leavesType").is_none(), "an empty step confirmed unchanged stays without leavesType: {}", step.params);

    // Choosing a shape records it.
    let id = open(&mut h);
    assert_eq!(set_field(&mut h, id, "defaultLeaves", json!(false))["ok"], true);
    assert_eq!(set_field(&mut h, id, "leavesType", json!("1"))["ok"], true);
    confirm(&mut h, id).unwrap();
    let step = &h.state().session.actions().list.action(0).unwrap().steps[0];
    assert_eq!(step.params["leavesType"], json!("1"));
}

/// OK on a recorded Tree step of a playing action is a use of the dialog: the menu's dialog opens on its values next.
#[test]
fn confirming_a_recorded_tree_step_during_playback_is_the_last_ok() {
    let tree = crate::filter_dialog::TREE_FILTER;
    let mut h = harness(tree, json!({}));
    let app = h.state_mut();
    let editor = super::open_recorded_editor(app, tree, &json!({"baseTreeType": 2, "defaultLeaves": false})).unwrap();
    let token = app.paused_playbacks.pause("A".into(), 1, app.session.authorize);
    app.paused_playbacks.paused.get_mut(&token).expect("the paused playback").dialog = Some(editor);
    crate::dialogs::testing::show(app);
    crate::dialogs::testing::confirm(app, editor).unwrap();

    let menu = crate::filter_dialog::open(app, tree).unwrap();
    crate::dialogs::testing::show(app);
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(menu).expect("the dialog is open");
    let sent = crate::filter_dialog::command_params(tree, dialog.fields());
    assert_eq!(sent["baseTreeType"].as_f64(), Some(2.0), "the menu dialog opens on the step's tree");
    assert_eq!(sent["defaultLeaves"], json!(false));
    assert_eq!(sent["leavesType"], json!("1"), "a leavesType the step left out keeps the row's default");
}

#[path = "unchanged_scripted_values_tests.rs"]
mod unchanged_scripted_values_tests;
