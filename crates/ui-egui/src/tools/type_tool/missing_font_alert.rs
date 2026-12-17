//! The question a Type tool click into type set in a font that is not installed asks before editing starts (#21057,
//! the reference application's behaviour measured in #18328):
//!
//! - **Cancel**, the default button (Enter) and the Escape answer, changes nothing: no edit, no selection change, no
//!   history step.
//! - **Replace** starts editing at the click with this layer's missing fonts set in the default font. The replacement
//!   is part of the edit's one history step, named "Edit Type Layer" like the reference application's.
//! - **Manage** starts no edit and opens Manage Missing Fonts for the whole document.
//!
//! Only a click on the canvas asks: the engine commands (`type.edit`, `type.create`, ...) never ask. A scripted
//! canvas click (`ui.pointer` with the Type tool active) asks like a user's click and waits for an answer through
//! `ui.dialog.*`.

use craft::behavior::IconId;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::runtime::env::Label;
use photocraft_engine::type_extra_cmds::{missing_font_ranges, missing_fonts_in_layer};

use super::pointer::start_edit_at;
use super::{LayerId, PhotocraftApp, active_doc_id, json, text_layer};
use crate::dialogs::alerts;

/// The tag of the question: the click it holds back, in the document it was made in.
pub(crate) struct MissingFontEdit {
    document: Option<u64>,
    layer: LayerId,
    at: (f64, f64),
}

/// Asks when type layer `id` uses a font that is not installed. `true` when the click must not start editing now:
/// the question is open, or another question is (the host keeps one open), which holds the click back as well.
pub(super) fn ask(app: &mut PhotocraftApp, id: LayerId, x: f64, y: f64) -> bool {
    let missing = app.session.active().and_then(|st| text_layer(&st.doc, id)).map(missing_fonts_in_layer).unwrap_or_default();
    if missing.is_empty() {
        return false;
    }
    let prompt = StandardPrompt::custom(tl!("This type layer uses fonts that are not installed:").to_owned())
        .title(tl!("PhotoCraft").to_owned())
        .icon(IconId::new("warning"))
        .lines(missing.into_iter().map(Label::from))
        .paragraph(tl!("Replace sets them in the default font so you can edit now. Manage handles the missing fonts of the whole document.").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .button(PromptChoice::Proceed, tl!("Replace").to_owned())
        .button(PromptChoice::Alternate, tl!("Manage").to_owned())
        .default_choice(PromptChoice::Cancel)
        .tag(MissingFontEdit { document: active_doc_id(app), layer: id, at: (x, y) });
    let _ = alerts::open_prompt(app, prompt);
    true
}

/// Sets the missing runs of layer `id` in the default font under the edit session `key`, so the session's typing and
/// commit join that one history step. `false` when the command was refused (the reason is in the status bar): the edit
/// must not start then.
pub(super) fn replace_in_session(app: &mut PhotocraftApp, id: LayerId, key: &str) -> bool {
    let ranges = app.session.active().and_then(|st| text_layer(&st.doc, id)).map(missing_font_ranges).unwrap_or_default();
    if ranges.is_empty() {
        return true;
    }
    // The face the default family is set in, as Replace All Missing Fonts sets it: the upright Regular face.
    let family = photocraft_text::fonts::DEFAULT_FAMILY;
    let runs: Vec<_> = ranges
        .into_iter()
        .map(|(start, end)| json!({"start": start, "end": end, "font": family, "fontStyle": "Regular", "variations": {"ital": null, "slnt": null}}))
        .collect();
    match app.run("type.edit", json!({"layer": id.0, "runs": runs, "coalesce": key})) {
        Ok(_) => true,
        Err(error) => {
            alerts::report_error(app, error);
            false
        }
    }
}

/// The `PROMPTS` entry of the question; `false` when the answer is another family's.
pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<MissingFontEdit>() else { return false };
    // The answer can come after the user switched documents: it is about the clicked document and layer only.
    let same_document = active_doc_id(app) == ask.document;
    let layer_there = same_document && app.session.active().and_then(|st| text_layer(&st.doc, ask.layer)).is_some();
    match answer.choice {
        PromptChoice::Proceed if layer_there && app.ui.text_edit.is_none() => {
            // Locked while the question was up: refused as a click on it is. The text, the fonts and the history stay
            // unchanged, and the layer is selected, as on a direct click.
            if app.session.active().is_some_and(|st| st.doc.effective_locks(ask.layer).all) {
                let _ = app.session.select_layer(ask.layer);
                alerts::alert(app, tl!("Could not use the type tool because the layer is locked."));
            } else {
                start_edit_at(app, ctx, ask.layer, ask.at.0, ask.at.1, true);
            }
        }
        // `open` returns `None`, and nothing opens, when no font is missing any more.
        PromptChoice::Alternate if same_document => {
            let _ = crate::dialogs::manage_missing_fonts::open(app);
        }
        _ => {}
    }
    true
}
