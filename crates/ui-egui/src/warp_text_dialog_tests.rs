//! #218: Type › Warp Text… opens with the type layer's current warp (it always started at Arc)
//! and previews the warp live on the canvas.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::text::TextWarp;
use photocraft_doc::{Document, LayerContent};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// A document with one type layer, active.
fn app_with_type() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.run("type.create", json!({"x": 20, "y": 120, "text": "Warp", "size": 60})).unwrap();
    app
}

fn flag() -> Value {
    json!({"style": "flag", "bend": -30.0, "horizontalDistortion": 20.0, "verticalDistortion": -10.0, "orientation": "vertical"})
}

fn warp(app: &PhotocraftApp) -> Option<TextWarp> {
    let st = app.session.active().unwrap();
    warp_of(&st.doc, st.active_layer.unwrap())
}

fn warp_of(doc: &Document, id: photocraft_doc::LayerId) -> Option<TextWarp> {
    match &doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.warp.clone(),
        _ => panic!("the layer is a type layer"),
    }
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

/// The open dialogs drawn over `app`, as the window shows them.
pub(crate) fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 700.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::dialogs::run(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let mut h = h;
    h.run_steps(4);
    h
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
}

/// Set dialog values as the sliders and dropdowns would, and compute the canvas preview as a
/// frame of the canvas does.
fn edit_and_preview(h: &mut Harness<'_, Box<PhotocraftApp>>, id: DialogId, values: Value) {
    for (k, v) in values.as_object().unwrap() {
        set(h.state_mut(), id, k, v.clone());
    }
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::canvas::ensure_filter_preview(h.state_mut(), 0, &ctx);
}

/// Open Warp Text and return the dialog with its values.
fn open(app: &mut PhotocraftApp) -> (DialogId, DialogFields) {
    let id = crate::filter_dialog::open(app, "type.warpText").expect("Warp Text opens");
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    (id, fields)
}

/// OK as the button files it, then the passes in which the family runs the command.
fn confirm(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    PhotocraftApp::setup_context(&ctx, Default::default());
    crate::dialogs::testing::confirm(app, id).expect("OK is accepted");
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

fn no_dialog_open(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.is_empty()
}

fn num(f: &DialogFields, key: &str) -> f64 {
    match f.get(key) {
        Some(FieldValue::Int(i)) => *i as f64,
        Some(FieldValue::Number(n)) => *n,
        other => panic!("{key} is no number: {other:?}"),
    }
}

fn shown(f: &DialogFields) -> (&str, f64, f64, f64, &str) {
    (f.text("style").unwrap(), num(f, "bend"), num(f, "horizontalDistortion"), num(f, "verticalDistortion"), f.text("orientation").unwrap())
}

#[test]
fn warp_text_opens_with_the_type_layers_current_warp() {
    let mut app = app_with_type();
    app.run("type.warpText", flag()).unwrap();
    let (_, fields) = open(&mut app);
    assert_eq!(shown(&fields), ("flag", -30.0, 20.0, -10.0, "vertical"));
}

#[test]
fn confirming_the_warp_text_dialog_unchanged_keeps_the_layers_warp() {
    let mut app = app_with_type();
    app.run("type.warpText", flag()).unwrap();
    let before = warp(&app);
    assert_eq!(before.as_ref().map(|w| w.style.as_str()), Some("warpFlag"));
    let (id, _) = open(&mut app);
    confirm(&mut app, id);
    assert_eq!(warp(&app), before);
}

#[test]
fn warp_text_opens_at_none_for_a_layer_without_warp() {
    let mut app = app_with_type();
    let (id, fields) = open(&mut app);
    assert_eq!(shown(&fields), ("none", 50.0, 0.0, 0.0, "horizontal"));
    confirm(&mut app, id);
    assert_eq!(warp(&app), None);
}

#[test]
fn remembered_warp_values_never_override_the_layers_warp() {
    let mut app = app_with_type();
    let (id, _) = open(&mut app);
    set(&mut app, id, "style", json!("twist"));
    set(&mut app, id, "bend", json!(80.0));
    confirm(&mut app, id);
    assert_eq!(warp(&app).map(|w| (w.style, w.value)), Some(("warpTwist".to_string(), 80.0)));
    app.run("type.create", json!({"x": 20, "y": 60, "text": "Other", "size": 30})).unwrap();
    app.run("type.warpText", flag()).unwrap();
    let (_, fields) = open(&mut app);
    assert_eq!(shown(&fields), ("flag", -30.0, 20.0, -10.0, "vertical"));
}

/// #28577: a layer with a Cylinder opens showing it, and OK without a change keeps it.
#[test]
fn a_cylinder_survives_the_dialog_unchanged() {
    let mut app = app_with_type();
    app.run("edit.transform.warp", json!({"style": "cylinder", "values": [20, 135, 200, 60, 0.5, 0.5, 0.9]})).unwrap();
    let before = warp(&app);
    let (id, fields) = open(&mut app);
    assert_eq!(fields.text("style"), Some("cylinder"));
    let mut h = harness(app);
    h.run_steps(2);
    confirm(h.state_mut(), id);
    assert!(before.is_some());
    assert_eq!(warp(h.state()), before);
}

/// The labels of the dialog's value controls that take input, and of those greyed.
fn live_and_greyed(h: &Harness<'_, Box<PhotocraftApp>>) -> (Vec<String>, Vec<String>) {
    let (mut live, mut greyed) = (Vec::new(), Vec::new());
    for role in [Role::ComboBox, Role::RadioButton, Role::Slider, Role::SpinButton] {
        for node in h.query_all_by_role(role) {
            let node = node.accesskit_node();
            let list = if node.is_disabled() { &mut greyed } else { &mut live };
            list.push(node.label().unwrap_or_default());
        }
    }
    (live, greyed)
}

/// Warp Text keeps a Cylinder as it is, so only the style takes input until another one is picked.
#[test]
fn a_cylinder_greys_the_values_it_does_not_use() {
    let mut app = app_with_type();
    app.run("edit.transform.warp", json!({"style": "cylinder", "values": [20, 135, 200, 60, 0.5, 0.5, 0.9]})).unwrap();
    let (id, _) = open(&mut app);
    let mut h = harness(app);
    let (live, greyed) = live_and_greyed(&h);
    assert_eq!(live.len(), 1, "only the style: {live:?}");
    assert!(greyed.len() >= 4, "orientation, bend and both distortions: {greyed:?}");
    set(h.state_mut(), id, "style", json!("arc"));
    h.run_steps(2);
    let (live, greyed) = live_and_greyed(&h);
    assert!(greyed.is_empty() && live.len() > 4, "live {live:?}, greyed {greyed:?}");
    set(h.state_mut(), id, "style", json!("cylinder"));
    h.run_steps(2);
    assert_eq!(live_and_greyed(&h).0.len(), 1);
}

/// A PSD can carry a style without a short id: the dialog shows None and keeps the layer's values.
#[test]
fn an_unknown_warp_style_opens_at_none_with_the_layers_values() {
    let mut app = app_with_type();
    let st = app.session.active_mut().unwrap();
    let id = st.active_layer.unwrap();
    let mut doc = (*st.doc).clone();
    if let Some(LayerContent::Text(t)) = doc.layer_mut(id).map(|l| &mut l.content) {
        t.warp = Some(TextWarp {
            style: "warpCustom".into(),
            value: 12.0,
            horizontal_distortion: -5.0,
            vertical_distortion: 7.0,
            horizontal: false,
            ..Default::default()
        });
    }
    *st.doc_mut() = std::sync::Arc::new(doc);
    let (_, fields) = open(&mut app);
    assert_eq!(shown(&fields), ("none", 12.0, -5.0, 7.0, "vertical"));
}

#[test]
fn warp_text_dialog_previews_the_warp_without_editing_the_document() {
    let mut app = app_with_type();
    let (id, _) = open(&mut app);
    let (revision, original) = {
        let st = app.session.active().unwrap();
        (st.revision, st.doc.clone())
    };
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let mut h = harness(app);
    assert!(h.query_by_label("Preview").is_some(), "the dialog offers Preview");
    // The style first: with None the other rows take no value (#32425).
    edit_and_preview(&mut h, id, json!({"style": "arc"}));
    edit_and_preview(&mut h, id, json!({"bend": 40.0}));
    let app = h.state();
    let shown = app.filter_preview.as_ref().and_then(|p| p.result.clone()).expect("a preview");
    assert_eq!(warp_of(&shown, layer).map(|w| (w.style, w.value)), Some(("warpArc".to_string(), 40.0)));
    assert_ne!(photocraft_compose::flatten(&shown).px, photocraft_compose::flatten(&original).px, "the preview shows the warp");
    let st = app.session.active().unwrap();
    assert_eq!(st.revision, revision);
    assert_eq!(warp(app), None, "the document is not edited");
}

#[test]
fn cancelling_warp_text_leaves_the_document_and_history_untouched() {
    let mut app = app_with_type();
    app.run("type.warpText", flag()).unwrap();
    let (before, history) = (warp(&app), steps(&app));
    let revision = app.session.active().unwrap().revision;
    let (id, _) = open(&mut app);
    let mut h = harness(app);
    edit_and_preview(&mut h, id, json!({"style": "wave", "bend": 70.0}));
    assert!(h.state().filter_preview.as_ref().is_some_and(|p| p.result.is_some()), "the preview is on screen");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    let app = h.state();
    assert!(no_dialog_open(app));
    assert!(app.filter_preview.is_none(), "the preview is gone");
    assert_eq!(app.session.active().unwrap().revision, revision);
    assert_eq!((warp(app), steps(app)), (before, history));
}

#[test]
fn confirming_warp_text_is_one_undoable_step() {
    let mut app = app_with_type();
    app.run("type.warpText", flag()).unwrap();
    let (before, history) = (warp(&app), steps(&app));
    let (id, _) = open(&mut app);
    let mut h = harness(app);
    edit_and_preview(&mut h, id, json!({"style": "fish", "bend": 25.0, "orientation": "horizontal"}));
    h.get_by_label("OK").click();
    h.run_steps(2);
    let app = h.state_mut();
    assert!(no_dialog_open(app));
    assert_eq!(warp(app).map(|w| (w.style, w.value, w.horizontal)), Some(("warpFish".to_string(), 25.0, true)));
    assert_eq!(steps(app), history + 1);
    assert_eq!(app.session.active().unwrap().history.entries().last().map(|e| e.to_string()), Some("Warp Text".to_string()));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(warp(app), before);
}

/// #32432: Warp Text on text that is all Faux Bold asks first; its dialog then removes Faux Bold with the warp.
#[test]
fn faux_bold_text_is_asked_about_and_loses_it_with_the_warp_in_one_step() {
    use crate::dialogs::{alerts, warp_text_faux_bold_prompt::WarpFauxBold};

    let mut app = app_with_type();
    app.run("type.setStyle", json!({"fauxBold": true})).unwrap();
    let faux_bold = |app: &PhotocraftApp| crate::type_tool::target_text(app).unwrap().char_runs().iter().all(|run| run.style.faux_bold);
    let ask = |app: &mut PhotocraftApp| {
        let ctx = app.ctx().clone();
        crate::menus::invoke(app, &ctx, "type.warpText", json!({})).unwrap();
        alerts::prompt_tagged::<WarpFauxBold>(app).expect("the question opens")
    };

    let question = ask(&mut app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, question);
    crate::dialogs::take_results(&mut app, &ctx);
    assert!(no_dialog_open(&app), "Cancel opens no dialog");

    // OK with Style None keeps Faux Bold; with a style it goes, in the warp's step.
    for (style, bold) in [("none", true), ("arc", false)] {
        let question = ask(&mut app);
        confirm(&mut app, question);
        let id = app.framework.dialogs.get::<HostedParamDialog>().map(craft::ui::dialog::StackDialog::id).expect("the dialog opens");
        assert!(faux_bold(&app) && warp(&app).is_none(), "nothing changes before the dialog's OK");
        let before = steps(&app);
        set(&mut app, id, "style", json!(style));
        confirm(&mut app, id);
        assert_eq!((faux_bold(&app), warp(&app).is_some()), (bold, !bold), "{style}");
        if !bold {
            assert_eq!(steps(&app), before + 1, "one step");
        }
    }
    app.run("edit.undo", json!({})).unwrap();
    assert!(faux_bold(&app) && warp(&app).is_none(), "one undo brings back both");
}

/// #32432: the question's OK covers its own document. Another one with the same layer (the same file open twice) can
/// become active under the dialog, and its Faux Bold stays.
#[test]
fn removing_faux_bold_is_refused_while_another_document_is_active() {
    let mut app = app_with_type();
    app.run("type.setStyle", json!({"fauxBold": true})).unwrap();
    let faux_bold = |app: &PhotocraftApp| crate::type_tool::target_text(app).unwrap().char_runs().iter().all(|run| run.style.faux_bold);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "type.warpText", json!({})).unwrap();
    let question = crate::dialogs::alerts::prompt_tagged::<crate::dialogs::warp_text_faux_bold_prompt::WarpFauxBold>(&app).expect("the question opens");
    confirm(&mut app, question);
    let id = app.framework.dialogs.get::<HostedParamDialog>().map(craft::ui::dialog::StackDialog::id).expect("the dialog opens");

    // A layer without a warp opens at None, whose OK keeps Faux Bold.
    set(&mut app, id, "style", json!("arc"));

    let copy = (*app.session.active().unwrap().doc).clone();
    app.session.add_document(copy, None);
    let other = app.session.active_index().unwrap();
    assert_ne!(other, 0);
    crate::canvas::ensure_filter_preview(&mut app, other, &ctx);
    assert!(app.filter_preview.is_none(), "the other document shows no preview of the removal");
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err(), "OK is refused");
    assert!(faux_bold(&app) && warp(&app).is_none(), "the other document is untouched");

    assert!(app.session.set_active(0));
    crate::canvas::ensure_filter_preview(&mut app, 0, &ctx);
    assert!(app.filter_preview.as_ref().is_some_and(|p| p.result.is_some()), "the question's document previews the warp");
    confirm(&mut app, id);
    assert!(!faux_bold(&app) && warp(&app).is_some(), "OK is taken back on the question's document");
}

/// #32432: only the locks that refuse the warp skip the question. A position lock held by the enclosing group lets the
/// warp pass, so Faux Bold text in it is asked about; the layer's own position lock gives the alert, Lock All nothing.
#[test]
fn only_a_lock_that_refuses_the_warp_skips_the_faux_bold_question() {
    use crate::dialogs::{alerts, warp_text_faux_bold_prompt::WarpFauxBold};

    let mut app = app_with_type();
    app.run("type.setStyle", json!({"fauxBold": true})).unwrap();
    let text = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.groupLayers", json!({})).unwrap();
    let group = app.session.active().unwrap().active_layer.unwrap();
    assert_ne!(group, text);
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    app.run("layer.select", json!({"layer": text.0})).unwrap();
    assert!(app.session.active().unwrap().doc.effective_locks(text).position);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "type.warpText", json!({})).unwrap();
    let question = alerts::prompt_tagged::<WarpFauxBold>(&app).expect("a group's position lock still asks");
    app.framework.dialogs.cancel_by_id(&ctx, question);
    crate::dialogs::take_results(&mut app, &ctx);

    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    assert!(crate::menus::invoke(&mut app, &ctx, "type.warpText", json!({})).is_err());
    assert!(alerts::prompt_tagged::<WarpFauxBold>(&app).is_none(), "the layer's own position lock gives the alert only");
}

/// #32434: with Lock Position on a selected type layer the entry stays enabled and answers with an alert, not the
/// dialog. The run is refused with the same words.
#[test]
fn a_position_locked_layer_answers_with_an_alert_instead_of_the_dialog() {
    let mut app = app_with_type();
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    let history = steps(&app);
    assert!(crate::menus::is_enabled(&app, "type.warpText"));
    let ctx = app.ctx().clone();
    let error = crate::menus::invoke(&mut app, &ctx, "type.warpText", json!({})).unwrap_err();
    let open: Vec<_> = app.framework.dialogs.open_dialogs();
    assert_eq!(open.len(), 1, "one dialog, the alert");
    let message = open[0].fields.as_ref().and_then(|f| f.get("message")?.as_str().map(str::to_owned)).expect("the alert's text");
    assert!(message.contains("locked"), "{message}");
    assert_eq!(error, message);
    assert!(app.run("type.warpText", flag()).unwrap_err().to_string().contains(&message));
    assert_eq!((warp(&app), steps(&app)), (None, history));
}

/// Not measured, so as before: a warp while the text is being edited opens and applies.
#[test]
fn a_position_locked_layer_is_still_warped_while_its_text_is_edited() {
    let mut app = app_with_type();
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    let ctx = app.ctx().clone();
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    let (id, _) = open(&mut app);
    set(&mut app, id, "style", json!("arc"));
    confirm(&mut app, id);
    assert!(warp(&app).is_some());
}

/// #32434: a played step is judged by its own layer, not by the position-locked one that is selected.
#[test]
fn a_played_step_is_judged_by_its_own_layer() {
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    let mut app = app_with_type();
    let free = app.session.active().unwrap().active_layer.unwrap();
    app.run("type.create", json!({"x": 20, "y": 60, "text": "Locked", "size": 24})).unwrap();
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    let (mut own, mut list) = (flag(), flag());
    own["layer"] = json!(free.0);
    list["layers"] = json!([free.0]);
    for (name, step) in [("Own", own), ("List", list), ("Selected", flag())] {
        let mut action = Action::new(name, vec![ActionStep::new("type.warpText", step)]);
        action.dialogs.insert(0);
        app.session.actions_mut().list.push(action).unwrap();
    }

    for name in ["Own", "List"] {
        app.run("actions.play", json!({"action": name})).unwrap();
        let id = app.framework.dialogs.stack().top().expect("the step's editor opens");
        confirm(&mut app, id);
        assert!(warp_of(&app.session.active().unwrap().doc, free).is_some(), "{name}");
        assert_eq!(warp(&app), None, "{name}: the selected layer stays as it is");
        app.run("type.warpText", json!({"layer": free.0, "style": "none"})).unwrap();
    }

    let _ = app.run("actions.play", json!({"action": "Selected"}));
    let id = app.framework.dialogs.stack().top().expect("the alert");
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none_or(|dialog| !dialog.fields().contains("bend")), "no Warp Text dialog");
    assert_eq!(warp(&app), None);
}

/// #32434: a step with a `range` and no layer changes the active layer only, so another selected layer's lock is not asked.
#[test]
fn a_played_range_step_is_judged_by_the_active_layer() {
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    let mut app = app_with_type();
    let free = app.session.active().unwrap().active_layer.unwrap();
    app.run("type.create", json!({"x": 20, "y": 60, "text": "Locked", "size": 24})).unwrap();
    let locked = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    app.run("layer.select", json!({"layer": free.0})).unwrap();
    app.run("layer.select", json!({"layer": locked.0, "mode": "toggle"})).unwrap();
    app.session.active_mut().unwrap().set_active_layer(Some(free));
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
    let mut step = flag();
    step["range"] = json!([0, 1]);
    let mut action = Action::new("Range", vec![ActionStep::new("type.warpText", step)]);
    action.dialogs.insert(0);
    app.session.actions_mut().list.push(action).unwrap();
    app.run("actions.play", json!({"action": "Range"})).unwrap();
    let id = app.framework.dialogs.stack().top().expect("a dialog");
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some_and(|dialog| dialog.fields().contains("bend")), "the step's editor");
    confirm(&mut app, id);
    let doc = &app.session.active().unwrap().doc;
    assert!(warp_of(doc, free).is_some() && warp_of(doc, locked).is_none());
}

/// #32434: a step on the text being edited previews and applies on its locked layer whichever way it names it, or
/// when it names none, and does not join the edit's history state.
#[test]
fn a_played_step_on_the_edited_text_previews_and_applies() {
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    for by in ["range", "layers", "layer", ""] {
        let mut app = app_with_type();
        app.session.prefs.edit(|p| p.actions.create_single_history_state = false);
        let layer = app.session.active().unwrap().active_layer.unwrap();
        app.run("layer.lockLayers", json!({"position": true})).unwrap();
        let doc = app.session.active().unwrap().doc.clone();
        let mut step = flag();
        match by {
            "range" => step[by] = json!([0, 1]),
            "layers" => step[by] = json!([layer.0]),
            "layer" => step[by] = json!(layer.0),
            _ => {}
        }
        let shown = crate::filter_dialog::preview_document(&doc, Some(layer), "type.warpText", &step, 1).expect("a preview");
        assert!(warp_of(&shown, layer).is_some(), "{by}");

        let mut action = Action::new("Edited", vec![ActionStep::new("type.warpText", step)]);
        action.dialogs.insert(0);
        app.session.actions_mut().list.push(action).unwrap();
        let ctx = app.ctx().clone();
        crate::type_tool::edit_active(&mut app, &ctx).unwrap();
        let session = app.ui.text_edit.as_ref().unwrap().session.clone();
        app.run("actions.play", json!({"action": "Edited"})).unwrap();
        let id = app.framework.dialogs.stack().top().expect("the step's editor");
        confirm(&mut app, id);
        assert!(warp(&app).is_some(), "{by}");
        assert_ne!(app.session.active().unwrap().coalesce, Some(session), "{by}: a state of its own");
    }
}

/// #32434: the status line shows the refusal in the interface language, also as a played step's failure.
#[test]
fn the_refusal_is_translated_for_the_status_line() {
    use photocraft_engine::type_extra_cmds::{WARP_TEXT_LOCKED, WARP_TEXT_ONE_LOCKED};
    for message in [WARP_TEXT_LOCKED, WARP_TEXT_ONE_LOCKED] {
        let catalog: &'static str = format!("\t{message}\tgesperrt\n").leak();
        let failed = format!("Step 1 failed: {message}");
        let shown = crate::i18n::with_language(crate::i18n::fixture_lang("de", catalog), || crate::app::translated_refusal(&failed));
        assert_eq!(shown.as_deref(), Some("Step 1 failed: gesperrt"));
    }
}
