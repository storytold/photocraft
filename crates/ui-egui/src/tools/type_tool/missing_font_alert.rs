//! The alert a Type tool click into type with a missing font shows before editing starts (#18328): Cancel leaves
//! everything as it is, Replace edits with this layer's missing fonts swapped for the default font, and Manage
//! lists the missing fonts of the whole document and says where to replace them.
//!
//! The alert is a prompt of the dialog host like the other warnings. It is opened only by a click on the canvas:
//! the engine commands (`type.edit`, `type.create`, ...) and so automation and headless runs never see it.

use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_engine::type_extra_cmds::{missing_font_ranges, missing_fonts_in_layer};

use super::pointer::start_edit_at;
use super::{LayerId, PhotocraftApp, active_doc_id, json, text_layer};
use crate::dialogs::alerts;

/// Marks the prompt and carries the click it interrupted.
pub(crate) struct MissingFontEdit {
    document: Option<u64>,
    layer: LayerId,
    at: (f64, f64),
}

/// Opens the alert when type layer `id` uses a font that is not installed. `true`: the alert is up (or another
/// prompt is, which holds the click back too) and the click does not start editing.
pub(super) fn ask(app: &mut PhotocraftApp, id: LayerId, x: f64, y: f64) -> bool {
    let Some(missing) = app.session.active().and_then(|st| text_layer(&st.doc, id)).map(missing_fonts_in_layer).filter(|m| !m.is_empty()) else {
        return false;
    };
    let prompt = StandardPrompt::custom(tl!("This type layer uses fonts that are not installed:").to_string())
        .title(tl!("PhotoCraft").to_string())
        .icon(craft::behavior::IconId::new("warning"))
        .lines(missing.into_iter().map(Into::into))
        .paragraph(tl!("Replace swaps them for the default font so you can edit now. Manage handles the missing fonts of the whole document.").to_string())
        .button(PromptChoice::Cancel, tl!("Cancel").to_string())
        .button(PromptChoice::Proceed, tl!("Replace").to_string())
        .button(PromptChoice::Alternate, tl!("Manage").to_string())
        .default_choice(PromptChoice::Cancel)
        .tag(MissingFontEdit { document: active_doc_id(app), layer: id, at: (x, y) });
    let _ = alerts::open_prompt(app, prompt);
    true
}

/// Sets the missing runs of layer `id` to the default font as part of the edit session `key`, so the session's
/// commit is the one history step. `false` when the command was refused (the reason is shown): the edit must not start.
pub(super) fn replace_in_session(app: &mut PhotocraftApp, id: LayerId, key: &str) -> bool {
    let ranges = app.session.active().and_then(|st| text_layer(&st.doc, id)).map(missing_font_ranges).unwrap_or_default();
    if ranges.is_empty() {
        return true;
    }
    let family = photocraft_text::fonts::DEFAULT_FAMILY;
    let runs: Vec<_> = ranges.into_iter().map(|(start, end)| json!({"start": start, "end": end, "font": family})).collect();
    match app.run("type.edit", json!({"layer": id.0, "runs": runs, "coalesce": key})) {
        Ok(_) => true,
        Err(error) => {
            alerts::report_error(app, error);
            false
        }
    }
}

/// Manage: no panel resolves the document's missing fonts, so the alert says which ones are missing and where the
/// replacement is (Type > Replace All Missing Fonts), and nothing else happens.
fn manage(app: &mut PhotocraftApp) {
    // The engine's own query (no `map`: it lists the missing families and edits nothing).
    let missing: Vec<String> = match app.run("type.resolveMissingFonts", json!({})) {
        Ok(reply) => reply["missing"].as_array().into_iter().flatten().filter_map(|name| name.as_str().map(str::to_string)).collect(),
        Err(error) => {
            alerts::report_error(app, error);
            return;
        }
    };
    let list = missing.join(", ");
    let message = if list.is_empty() {
        tl!("No fonts are missing from this document.").to_string()
    } else {
        format!(
            "{} {list}\n\n{}",
            tl!("Fonts missing from this document:"),
            tl!("Type > Replace All Missing Fonts swaps them for the default font. Nothing was changed.")
        )
    };
    alerts::alert(app, message);
}

/// The `PROMPTS` entry of the alert; `false` when the answer is another family's.
pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<MissingFontEdit>() else { return false };
    // The click's document and layer must still be there: the answer can come after the user switched documents.
    let same_document = active_doc_id(app) == ask.document;
    let same = same_document && app.session.active().and_then(|st| text_layer(&st.doc, ask.layer)).is_some();
    match answer.choice {
        PromptChoice::Proceed if same && app.ui.text_edit.is_none() => {
            // The layer may have been locked while the alert was up: refuse as a press on it does, before any editor state is set.
            if app.session.active().is_some_and(|st| st.doc.effective_locks(ask.layer).all) {
                let _ = app.session.select_layer(ask.layer);
                alerts::alert(app, tl!("Could not use the type tool because the layer is locked."));
            } else {
                start_edit_at(app, ctx, ask.layer, ask.at.0, ask.at.1, true);
            }
        }
        // Manage names the clicked document's fonts: another active document's list would answer a different question.
        PromptChoice::Alternate if same_document => manage(app),
        _ => {}
    }
    true
}
