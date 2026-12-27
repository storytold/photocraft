//! Image › Mode confirmation for conversions that cannot keep an adjustment layer.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::DocId;
use photocraft_engine::image_cmds::mode_change_warns_about_adjustments;
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;

struct ModeChange {
    document: DocId,
    revision: u64,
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
        .tag(ModeChange { document: state.doc.id, revision: state.revision, command: command.into() });
    Some(alerts::open_prompt(app, prompt).map_err(|_| tl!("Close the current confirmation before changing modes.").into()))
}

pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(change) = answer.take_tag::<ModeChange>() else { return false };
    let params = match answer.choice {
        PromptChoice::Proceed => json!({"flatten": false}),
        PromptChoice::Alternate => json!({"flatten": true}),
        _ => return true,
    };
    if app.session.active().is_none_or(|state| state.doc.id != change.document || state.revision != change.revision) {
        alerts::report_error(app, tl!("The document changed. Choose the image mode again."));
        return true;
    }
    // Grayscale then asks whether to discard the colour, as without a discarded layer (#23482).
    if change.command == "image.mode.grayscale" {
        let flatten = answer.choice == PromptChoice::Alternate;
        super::grayscale_mode_prompt::after_vibrance(app, change.document, change.revision, flatten);
        return true;
    }

    crate::type_box_preview::end_drag(app);
    let revealed = crate::layer_reveal::mark(app);
    let history = crate::panels::history::mark(app);
    let result = app.run(&change.command, params);
    crate::layer_reveal::file(app, revealed);
    crate::panels::history::file(app, history);
    alerts::report(app, result);
    true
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
        // CMYK and Lab ask as well (#28453).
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
}
