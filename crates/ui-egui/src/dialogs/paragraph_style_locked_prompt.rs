//! The question before Style Options of a paragraph style that text on a fully locked layer uses (#29180): Yes opens the
//! options, whose OK unlocks what it restyles; No and Escape change nothing.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};

use super::alerts;
use crate::PhotocraftApp;
use crate::type_panels_ui::options_dialog;

/// The style the question is about. Its id means something only in its document, a file closed and opened again has the
/// same document id but not the same source.
pub(crate) struct UnlockLayers {
    source: u64,
    style: u32,
    name: String,
}

/// The tag for the paragraph style `style` of the active document.
fn tag(app: &PhotocraftApp, style: u32) -> Option<UnlockLayers> {
    let state = app.session.active_tracked()?;
    let name = state.doc.text_styles.para_style(style)?.name.clone();
    Some(UnlockLayers { source: state.source(), style, name })
}

/// Asks before the options of the paragraph style `style` of the active document open.
pub(crate) fn ask(app: &mut PhotocraftApp, style: u32) -> Result<DialogId, String> {
    let tag = tag(app, style).ok_or("no such paragraph style")?;
    let prompt = StandardPrompt::custom(tl!("Some type layers that use this style, or their groups, are locked. Unlock them and continue?").to_owned())
        .title(tl!("Paragraph Style Options").to_owned())
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .tag(tag);
    alerts::open_prompt(app, prompt).map_err(|_| tl!("Answer the open question first.").to_owned())
}

/// The `PROMPTS` entry. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(asked) = answer.take_tag::<UnlockLayers>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    let holds = tag(app, asked.style).is_some_and(|now| now.source == asked.source && now.name == asked.name);
    let opened = if holds {
        options_dialog::open_unlocking(app, asked.style).map(|_| ())
    } else {
        Err(tl!("The document changed. Please open the style options again.").to_owned())
    };
    if let Err(error) = opened {
        alerts::report_error(app, error);
    }
    true
}

#[cfg(test)]
#[path = "paragraph_style_locked_prompt_tests.rs"]
mod tests;
