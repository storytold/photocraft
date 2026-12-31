//! Edit › Paste of vector art copied in another app (the SVG a vector app such as VectorCraft puts
//! on the clipboard, with or without a bitmap beside it): the Paste dialog asks what to make of it,
//! as the reference application does for art copied in its vector companion app: Smart Object (the
//! default), Pixels, Path or Shape Layer (#11158). OK runs `edit.paste` with `as` and the view centre
//! as a fallback for placement. The choice is remembered for the next paste once this one succeeds
//! (once the job lands for a background smart object paste). A paste with params (actions, scripts,
//! automation) never asks, and neither does a paste into a mask, the Quick Mask or a channel, which
//! takes the bitmap as before.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_engine::jobs::{JobEvent, JobOutcome};
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::params;

/// Edit › Paste; also the key of its dialog.
pub const COMMAND: &str = "edit.paste";
/// The dialog's one row, named after the command's param.
const KEY: &str = "as";
/// The first choice, as in the reference application.
const SMART: &str = "smart";

/// Whether the hosted dialog with `key` is the Paste dialog.
pub fn owns(key: &str) -> bool {
    key == COMMAND
}

/// Whether Edit › Paste asks first: there is a document whose target takes the dialog's choices
/// (the layer composite of a layered document, not a mask, the Quick Mask or a channel), and the
/// clipboard holds vector art another app copied. The clipboard's SVG is read last, only when
/// the rest holds.
pub fn asks(app: &mut PhotocraftApp) -> bool {
    app.session.active().is_some() && composite_target(app) && app.external_svg_on_clipboard()
}

/// Whether a paste with `as` would go where the dialog's choices can: the engine takes them only on
/// the layer composite, and the target the Layers panel adds to a paste (a layer, filter or vector
/// mask) would refuse every choice, so such a paste keeps the ordinary route.
fn composite_target(app: &PhotocraftApp) -> bool {
    photocraft_engine::edit_cmds::explicit_paste_target(&app.session) && app.with_mask_target(COMMAND, json!({})).get("target").is_none()
}

fn build() -> impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static {
    |f: &mut DialogFields| {
        let options = vec![
            (SMART.to_string(), tl!("Smart Object").into()),
            ("pixels".to_string(), tl!("Pixels").into()),
            ("path".to_string(), tl!("Path").into()),
            ("shape".to_string(), tl!("Shape Layer").into()),
        ];
        let rows = vec![Param::new(KEY, tl!("Paste As:"), ParamKind::radio(options, Some(SMART.to_string())))];
        // Bound to the host's values, so a choice clicked in the dialog and one set through
        // automation are the same value, and OK answers with it either way.
        ParamDialog::new(COMMAND, tl!("Paste"), rows).values(Bind::bound(f))
    }
}

/// Opens the Paste dialog. It keeps the document and the clipboard SVG it asked about: OK pastes into that document
/// (the held OK's document check, as for the frame dialogs) and only while the clipboard still holds that SVG
/// ([`check`]), so another app's newer copy or a switch of document while it is open pastes nothing.
pub fn open(app: &mut PhotocraftApp) -> DialogId {
    let document = app.session.active().map(|st| st.doc.id.0);
    let mut captured = json!({ "frameDocument": document });
    // A read that fails here says nothing about the clipboard, so no SVG is captured and OK does not compare one.
    if let Some(digest) = app.os_svg_digest() {
        captured["svg"] = json!(digest);
    }
    params::open_param(app, COMMAND, DialogFields::new(), captured, build())
}

/// The held OK's check: refuses when the clipboard's SVG is no longer the one the dialog asked about, then runs the
/// paste, so a refusal that depends on the choice (a locked group, Shape on art of several shapes, Path on clipped
/// art) is the reason the dialog shows and keeps it open, instead of an alert after it closed. The active view
/// supplies a fallback centre for this paste. A recorded step keeps just `as` and can be exported to an action file.
///
/// The choice is remembered for the next opening only when the paste succeeded: a smart object paste that runs as a
/// background job can still fail or be cancelled, so its choice waits for the job's end ([`on_job_event`]).
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let mode = result.fields.text(KEY).unwrap_or(SMART).to_string();
    // The clipboard may have changed while the dialog was open; the paste reads it again, so judge it first.
    // Only a read that succeeded can tell: when the read at OK fails (a busy clipboard), the paste reports
    // its own error or, for Pixels, falls back to the bitmap; when none was captured, nothing is compared.
    if let Some(offered) = params::captured(app, COMMAND).get("svg")
        && let Some(now) = app.os_svg_digest()
        && offered.as_u64() != now
    {
        return Err(Label::from(tl!("The clipboard changed. Close this dialog and choose Paste again to paste what it holds now.")));
    }
    photocraft_engine::edit_cmds::explicit_paste_refusal(&app.session, &mode).map_err(|error| Label::from(error.to_string()))?;
    let mut paste = json!({ KEY: mode });
    if let Some(view) = app.session.active_index().and_then(|i| app.ui.views.get(i)) {
        paste["viewportCenter"] = json!(view.center);
    }
    let outcome = app.run(COMMAND, paste).map_err(Label::from)?;
    match crate::jobs_ui::pending_job(&outcome) {
        Some(job) => app.jobs.paste_choices.push((job, result.clone())),
        None => result.remember(&app.ctx().clone()),
    }
    Ok(())
}

/// OK: the paste ran in [`check`], so nothing is left to do, except for the editor Record Again opened on a recorded
/// `edit.paste` step: its OK is judged by the step's check instead of [`check`], so the answer runs here, through the
/// step, which pastes and stores the new `as` in it.
pub fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    if !crate::actions::record_again::owns_dialog(app, result.id) {
        return;
    }
    let mode = result.fields.text(KEY).unwrap_or(SMART).to_string();
    let outcome = crate::actions::record_again::confirm(app, result.id, COMMAND, json!({ KEY: mode }));
    super::alerts::report(app, outcome);
}

/// A background paste from the dialog ended: its choice is remembered only when the paste landed, not when it failed
/// or was cancelled.
pub(crate) fn on_job_event(app: &mut PhotocraftApp, ctx: &egui::Context, e: &JobEvent) {
    let Some(i) = app.jobs.paste_choices.iter().position(|(job, _)| *job == e.id) else { return };
    let (_, result) = app.jobs.paste_choices.remove(i);
    if matches!(e.outcome, JobOutcome::Done(_)) {
        result.remember(ctx);
    }
}

#[cfg(test)]
mod tests;
