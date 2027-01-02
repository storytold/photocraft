//! Image › Mode confirmation for conversions that cannot keep an adjustment layer.

use std::cell::Cell;

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::DocId;
use photocraft_engine::image_cmds::mode_change_warns_about_adjustments;
use photocraft_engine::{EngineError, Result as EngineResult};
use serde_json::{Value, json};

use super::{alerts, cmyk_profile_notice, grayscale_mode_prompt};
use crate::PhotocraftApp;

struct ModeChange {
    document: DocId,
    /// Moved on by [`control_answer`] when it applies a held Type box.
    revision: Cell<u64>,
    command: String,
}

pub(crate) fn ask(app: &mut PhotocraftApp, command: &str) -> Option<Result<DialogId, String>> {
    let state = app.session.active()?;
    // Grayscale of one active channel flattens, and asks its own questions (#29064).
    let one_channel = command == "image.mode.grayscale" && photocraft_engine::color_cmds::grayscale_keeps_one_channel(state);
    if one_channel || !mode_change_warns_about_adjustments(&state.doc, command) {
        return None;
    }
    let prompt = StandardPrompt::custom(tl!("Changing modes will discard an adjustment layer; change mode anyway?"))
        .title(tl!("PhotoCraft"))
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .button(PromptChoice::Alternate, tl!("Flatten"))
        .tag(ModeChange { document: state.doc.id, revision: Cell::new(state.revision), command: command.into() });
    Some(alerts::open_prompt(app, prompt).map_err(|_| tl!("Close the current confirmation before changing modes.").into()))
}

pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(change) = answer.take_tag::<ModeChange>() else { return false };
    let params = match answer.choice {
        PromptChoice::Proceed => json!({"flatten": false}),
        PromptChoice::Alternate => json!({"flatten": true}),
        _ => return true,
    };
    let revision = change.revision.get();
    if let Err(error) = unchanged(app, change.document, revision) {
        alerts::report_error(app, error);
        return true;
    }
    // Grayscale then asks whether to discard the colour, as without a discarded layer (#23482).
    if change.command == grayscale_mode_prompt::COMMAND {
        let flatten = answer.choice == PromptChoice::Alternate;
        grayscale_mode_prompt::after_vibrance(app, change.document, revision, flatten);
        return true;
    }
    // CMYK Color then names its profile (#30429).
    if change.command == cmyk_profile_notice::COMMAND {
        cmyk_profile_notice::after_vibrance(app, change.document, revision, params);
        return true;
    }

    let result = convert(app, &change.command, params);
    alerts::report(app, result.map_err(|error| error.to_string()));
    true
}

/// Refuses an answer given after the document it was asked for changed or lost the focus.
pub(super) fn unchanged(app: &PhotocraftApp, document: DocId, revision: u64) -> Result<(), String> {
    match app.session.active() {
        Some(state) if state.doc.id == document && state.revision == revision => Ok(()),
        _ => Err(tl!("The document changed. Choose the image mode again.").into()),
    }
}

/// Runs the mode command an answered question stands for, as one history step.
pub(super) fn convert(app: &mut PhotocraftApp, command: &str, params: Value) -> EngineResult<Value> {
    crate::type_box_preview::end_drag(app);
    let revealed = crate::layer_reveal::mark(app);
    let history = crate::panels::history::mark(app);
    let result = app.run_typed(command, params);
    crate::layer_reveal::file(app, revealed);
    crate::panels::history::file(app, history);
    result
}

/// What accepting an open Image › Mode question does.
pub(super) struct Accepted {
    pub document: DocId,
    pub revision: u64,
    pub command: String,
    pub params: Value,
    /// Another question follows, so nothing converts yet.
    pub asks_next: bool,
    /// The "Don't show again" preference to keep once the conversion ran.
    pub remember: Option<&'static str>,
}

/// The control channel's OK or Flatten on the Image › Mode question `id`, whose fields are `fields`. The conversion runs
/// while the question is still open, so one refused before it starts is the reply's error and can be answered again (a
/// background job that fails later is reported after the question has closed);
/// `Some(Ok(Some(result)))` converted and leaves the caller to close the question. `Some(Ok(None))` leads to another
/// question, which the ordinary answer opens. `None` for another dialog, or for Cancel.
pub(crate) fn control_answer(app: &mut PhotocraftApp, id: DialogId, fields: &Value) -> Option<EngineResult<Option<Value>>> {
    let choice = serde_json::from_value::<PromptChoice>(fields["choice"].clone()).ok()?;
    if !matches!(choice, PromptChoice::Proceed | PromptChoice::Alternate) {
        return None;
    }
    let accepted = if alerts::prompt_tagged::<ModeChange>(app) == Some(id) {
        let change = alerts::prompt_tag::<ModeChange>(app)?;
        Accepted {
            document: change.document,
            revision: change.revision.get(),
            command: change.command.clone(),
            params: if choice == PromptChoice::Alternate { json!({"flatten": true}) } else { json!({"flatten": false}) },
            asks_next: (change.command == grayscale_mode_prompt::COMMAND && !alerts::dismissed(app, grayscale_mode_prompt::PREF))
                || (change.command == cmyk_profile_notice::COMMAND && cmyk_profile_notice::asks(app)),
            remember: None,
        }
    } else {
        let skip = fields["skip"] == true;
        grayscale_mode_prompt::accepted(app, id, choice, skip).or_else(|| cmyk_profile_notice::accepted(app, id, choice, skip))?
    };
    if let Err(error) = unchanged(app, accepted.document, accepted.revision) {
        return Some(Err(EngineError::Other(error)));
    }
    if accepted.asks_next {
        return Some(Ok(None));
    }
    // A held Type box applies its box before the conversion. The question then stands for the document with that box,
    // so a conversion that fails can still be answered again.
    crate::type_box_preview::end_drag(app);
    follow(app);
    let result = convert(app, &accepted.command, accepted.params.clone());
    if let Ok(reply) = &result {
        grayscale_mode_prompt::converted(app, &accepted.command, &accepted.params, reply, accepted.remember);
    }
    Some(result.map(Some))
}

/// Moves the open question on to the active document as it is now.
fn follow(app: &PhotocraftApp) {
    let Some(revision) = app.session.active().map(|state| state.revision) else { return };
    match alerts::prompt_tag::<ModeChange>(app) {
        Some(change) => change.revision.set(revision),
        None => {
            grayscale_mode_prompt::follow(app, revision);
            cmyk_profile_notice::follow(app, revision);
        }
    }
}

/// The Image › Mode question open now, for the reply to the answer that led to it.
pub(crate) fn open_question(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<ModeChange>(app).or_else(|| grayscale_mode_prompt::question(app)).or_else(|| cmyk_profile_notice::question(app))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};
    use photocraft_doc::{Adjustment, Color, ColorMode, Document, Layer, LayerContent, SampleType, Size};
    use photocraft_engine::Session;

    const QUESTION: &str = "Changing modes will discard an adjustment layer; change mode anyway?";

    fn document(name: &str) -> (Document, photocraft_doc::LayerId) {
        let mut doc = Document::with_background(name, Size::new(12, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let vibrance = Layer::new(
            "Vibrance",
            LayerContent::Adjustment(Adjustment::Vibrance { vibrance: 25.0, saturation: 0.0, temperature: 0.0, tint: 0.0, use_legacy: true }),
        );
        let id = vibrance.id;
        doc.layers.push(Layer::group("Adjustments", vec![vibrance]));
        (doc, id)
    }

    fn choose_mode(h: &mut Harness<'_, Box<PhotocraftApp>>, command: &str) {
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
        h.run_steps(4);
        h.get_by_label_contains(QUESTION);
    }

    #[test]
    fn mode_warning_preserves_the_document_on_cancel_or_tab_change() {
        let mut session = Session::new();
        let (first, adjustment) = document("First");
        let (second, _) = document("Second");
        let original = session.add_document(first.clone(), None);
        let other = session.add_document(second.clone(), None);
        assert!(session.set_active(original));

        let app = PhotocraftApp::new(session, crate::Services::default());
        let mut h = Harness::builder()
            .with_size(egui::vec2(1200.0, 800.0))
            .with_max_steps(64)
            .with_context(app.ctx().clone())
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, Default::default());

        let before = h.state().session.active().unwrap().history.past_len();
        choose_mode(&mut h, "image.mode.grayscale");
        h.get_by_role_and_label(Role::Button, "Cancel");
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert!(h.query_by_label_contains(QUESTION).is_none());
        let active = h.state().session.active().unwrap();
        assert_eq!(*active.doc, first);
        assert_eq!(active.history.past_len(), before);

        choose_mode(&mut h, "image.mode.bits32");
        assert!(h.state_mut().session.set_active(other));
        h.get_by_role_and_label(Role::Button, "Flatten").click();
        h.run_steps(4);
        assert!(h.query_by_label_contains(QUESTION).is_none());
        assert!(h.state().ui.status_error);
        let docs = h.state().session.documents();
        assert_eq!(*docs[original].doc, first);
        assert_eq!(*docs[other].doc, second);

        assert!(h.state_mut().session.set_active(original));
        choose_mode(&mut h, "image.mode.grayscale");
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
        assert_eq!(h.state().session.active().unwrap().doc.mode, ColorMode::Rgb, "the colour question follows (#23482)");
        h.get_by_role_and_label(Role::Button, "Discard").click();
        h.run_steps(4);
        let active = h.state().session.active().unwrap();
        assert_eq!(active.doc.mode, ColorMode::Grayscale);
        assert!(active.doc.layer(adjustment).is_none());
        assert_eq!(active.history.past_len(), before + 1);

        // OK keeps the layers below the discarded one (#28452).
        let (mut third, grouped) = document("Third");
        third.remove(grouped);
        third.layers.pop();
        third.layers.push(Layer::raster("Pixels", photocraft_doc::PixelFormat::RGBA8));
        let kept: Vec<_> = third.layers.iter().map(|layer| layer.id).collect();
        third.layers.push(Layer::new(
            "Vibrance",
            LayerContent::Adjustment(Adjustment::Vibrance { vibrance: 25.0, saturation: 0.0, temperature: 0.0, tint: 0.0, use_legacy: true }),
        ));
        h.state_mut().session.add_document(third, None);
        choose_mode(&mut h, "image.mode.bits32");
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
        let doc = &h.state().session.active().unwrap().doc;
        assert_eq!(doc.depth, SampleType::F32);
        assert_eq!(doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>(), kept);

        assert!(h.state_mut().session.set_active(other));
        let before = h.state().session.active().unwrap().history.past_len();
        // CMYK and Lab ask as well (#28453). The notice CMYK shows next (#30429) has tests of its own.
        alerts::remember_skip(h.state_mut(), cmyk_profile_notice::PREF);
        for (command, mode, depth) in [
            ("image.mode.cmyk", ColorMode::Cmyk, SampleType::U8),
            ("image.mode.lab", ColorMode::Lab, SampleType::U8),
            ("image.mode.bits32", ColorMode::Rgb, SampleType::F32),
        ] {
            choose_mode(&mut h, command);
            h.get_by_role_and_label(Role::Button, "Flatten").click();
            h.run_steps(4);
            let active = h.state().session.active().unwrap();
            assert_eq!((active.doc.mode, active.doc.depth), (mode, depth), "{command}");
            assert_eq!(active.doc.layer_count(), 1);
            assert_eq!(active.history.past_len(), before + 1);
            h.state_mut().run("edit.undo", json!({})).unwrap();
        }
    }

    fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
        let ctx = app.ctx().clone();
        let (request, _reply) = crate::control::ControlRequest::new(method, params);
        match crate::control::handle(app, &ctx, &request) {
            crate::control::Reply::Done(reply) => reply,
            _ => panic!("{method}: expected an immediate reply"),
        }
    }

    /// Opens the question of `command` over the control channel; its id.
    fn ask_over_control(app: &mut PhotocraftApp, command: &str) -> Value {
        let reply = control(app, "ui.menu.invoke", json!({"id": command}));
        assert!(reply["result"]["dialog"].is_string(), "{command} asks: {reply}");
        reply["result"]["dialog"].clone()
    }

    #[test]
    fn a_control_answer_ok_on_32_bits_keeps_the_layers_below_the_discarded_one() {
        let mut doc = Document::with_background("Bits", Size::new(12, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        doc.layers.push(Layer::raster("Pixels", photocraft_doc::PixelFormat::RGBA8));
        let kept: Vec<_> = doc.layers.iter().map(|layer| layer.id).collect();
        doc.layers.push(Layer::new(
            "Vibrance",
            LayerContent::Adjustment(Adjustment::Vibrance { vibrance: 25.0, saturation: 0.0, temperature: 0.0, tint: 0.0, use_legacy: true }),
        ));
        let mut session = Session::new();
        session.add_document(doc, None);
        let mut app = PhotocraftApp::new(session, crate::Services::default());

        let question = ask_over_control(&mut app, "image.mode.bits32");
        let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": question}));
        assert_eq!(reply["ok"], true, "{reply}");
        let doc = &app.session.active().unwrap().doc;
        assert_eq!(doc.depth, SampleType::F32);
        assert_eq!(doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>(), kept, "OK discards only the adjustment layer");
    }

    #[test]
    fn a_failed_control_answer_can_be_repeated_after_a_held_type_box_applied() {
        let mut session = Session::new();
        session.add_document(document("Held box").0, None);
        let mut app = PhotocraftApp::new(session, crate::Services::default());
        app.background_jobs = true;
        alerts::remember_skip(&mut app, cmyk_profile_notice::PREF);

        for command in ["image.mode.cmyk", "image.mode.grayscale"] {
            let created = app.run("type.create", json!({"text": "Box", "x": 1, "y": 1, "box": [0, 0, 6, 4]})).unwrap();
            let layer = photocraft_doc::LayerId(created["layer"].as_u64().unwrap());
            crate::type_box_preview::begin(&mut app, layer, "resize".into());
            assert!(crate::type_box_preview::want(&mut app, layer, [0.0, 0.0, 9.0, 6.0]));
            let mut question = ask_over_control(&mut app, command);
            if command == "image.mode.grayscale" {
                question = control(&mut app, "ui.dialog.confirm", json!({"dialog": question}))["result"]["dialog"].clone();
            }
            let revision = app.session.active().unwrap().revision;
            app.services.automation_authorize =
                Some(|command, _| if command.starts_with("image.mode.") { Err(EngineError::Other("refused".into())) } else { Ok(()) });
            assert_eq!(control(&mut app, "ui.dialog.confirm", json!({"dialog": question}))["ok"], false, "{command}");
            assert_ne!(app.session.active().unwrap().revision, revision, "{command}: the held box applied");
            app.services.automation_authorize = None;
            // With background jobs on, the conversion is a job and its reply waits for the job; this answer's reply is
            // the one checked here, so it converts inline.
            app.background_jobs = false;
            let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": question}));
            app.background_jobs = true;
            assert_eq!(reply["ok"], true, "{command}: {reply}");
            app.run("edit.undo", json!({})).unwrap();
        }
    }

    #[test]
    fn a_control_answer_reports_whether_the_mode_changed() {
        let mut session = Session::new();
        session.add_document(document("Control").0, None);
        let mut app = PhotocraftApp::new(session, crate::Services::default());
        let mode = |app: &PhotocraftApp| app.session.active().unwrap().doc.mode;
        alerts::remember_skip(&mut app, cmyk_profile_notice::PREF);

        for (command, converted) in [("image.mode.cmyk", ColorMode::Cmyk), ("image.mode.lab", ColorMode::Lab)] {
            // A conversion that fails is the reply's error, and the same question can be answered again.
            let question = ask_over_control(&mut app, command);
            app.services.automation_authorize = Some(|_, _| Err(EngineError::Other("refused".into())));
            let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": question}));
            assert_eq!(reply["ok"], false, "{command}: {reply}");
            assert!(open_question(&app).is_some(), "{command}: the question stays open");
            assert_eq!(mode(&app), ColorMode::Rgb);
            app.services.automation_authorize = None;
            let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": question}));
            assert_eq!(reply["ok"], true, "{command}: {reply}");
            assert!(open_question(&app).is_none(), "{command}: the question closed");
            assert_eq!(mode(&app), converted);
            app.run("edit.undo", json!({})).unwrap();

            // So is an answer for a document that changed since; Cancel still closes the question.
            let question = ask_over_control(&mut app, command);
            app.run("layer.new.layer", json!({})).unwrap();
            let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": question}));
            assert_eq!(reply["ok"], false, "{command}: {reply}");
            assert_eq!(mode(&app), ColorMode::Rgb);
            assert_eq!(control(&mut app, "ui.dialog.cancel", json!({"dialog": question}))["ok"], true);
            assert!(open_question(&app).is_none());
        }

        // Grayscale's reply names the colour question that follows, whose answer reports the same way.
        let question = ask_over_control(&mut app, "image.mode.grayscale");
        let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": question, "choice": "alternate"}));
        let colour = reply["result"]["dialog"].clone();
        assert!(colour.is_string(), "{reply}");
        app.services.automation_authorize = Some(|_, _| Err(EngineError::Other("refused".into())));
        assert_eq!(control(&mut app, "ui.dialog.confirm", json!({"dialog": colour}))["ok"], false);
        app.services.automation_authorize = None;
        assert_eq!(control(&mut app, "ui.dialog.confirm", json!({"dialog": colour}))["ok"], true);
        assert_eq!(mode(&app), ColorMode::Grayscale);
        assert_eq!(app.session.active().unwrap().doc.layer_count(), 1, "the Flatten answer carried over");
    }
}
