//! Alerts and plain prompts on the dialog host: the one place that opens a notice or a
//! `StandardPrompt`, the "Don't show again" preference those prompts share, and the readers that tell
//! which family's prompt is open.
//!
//! The host keeps one `StandardPrompt` open at a time, so every family opens through
//! [`open_prompt`] (a second open is refused, not replaced) and tags its prompt with its own type.
//! [`prompt_tagged`] and [`prompt_tag`] find the open prompt by that tag.

use craft::behavior::IconId;
use craft::ui::dialog::{Alert, DialogId, HostedAlert, PromptAnswer, PromptChoice, StackDialog, StandardPrompt};
use photocraft_engine::prefs::{RESET_ON_QUIT, RESET_WARNING_DIALOGS, WARNING_DIALOG_RESTORED};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The tag of an alert opened by [`alert_once`] or [`info_once`]: the dialog preference its "Don't show again" box sets.
pub(crate) struct AlertOnce {
    pref: &'static str,
}

struct ResetWarningDialogs;
struct ResetPreferencesOnQuit;

/// The default title for app alerts.
const TITLE: &str = "PhotoCraft";

/// Shows `alert` on the host. One alert is open at a time, and the same message opened again while it
/// is up adds nothing: the open alert's id comes back.
pub fn show(app: &mut PhotocraftApp, alert: Alert<'static>) -> DialogId {
    show_under(app, alert, None)
}

/// [`show`] with the alert opened as a child of `parent`: over a dialog in a window of its own it shows in that window.
pub(crate) fn show_under(app: &mut PhotocraftApp, alert: Alert<'static>, parent: Option<DialogId>) -> DialogId {
    show_hosted_under(app, HostedAlert::new(alert), parent)
}

/// The same one-per-message rule for an alert the caller has already wrapped to inspect its message.
pub(super) fn show_hosted_under(app: &mut PhotocraftApp, dialog: HostedAlert, parent: Option<DialogId>) -> DialogId {
    let message = |dialog: &HostedAlert| dialog.json_fields().and_then(|fields| fields.get("message").and_then(Value::as_str).map(str::to_owned));
    let host = &mut app.framework.dialogs;
    if let Some(open) = host.get::<HostedAlert>()
        && message(open) == message(&dialog)
    {
        return open.id();
    }
    match parent {
        Some(parent) => host.open_child(dialog, parent),
        None => host.open(dialog),
    }
}

/// An alert titled "PhotoCraft" with `message` and OK; see [`show`] for the one-per-message rule.
pub fn alert(app: &mut PhotocraftApp, message: impl Into<String>) -> DialogId {
    show(app, Alert::new(TITLE, message.into()))
}

/// `message` with OK and "Don't show again", as the reference shows for warnings such as the
/// Content-Aware Move tool's "No pixels are selected.". `None` once the box was ticked for `pref`.
///
/// Escape answers OK (the prompt has no Cancel), so a ticked box is kept on OK and on Escape.
pub fn alert_once(app: &mut PhotocraftApp, message: impl Into<String>, pref: &'static str) -> Option<DialogId> {
    alert_once_under(app, TITLE, message, pref, None)
}

/// The dismissible alert for callers whose prompt is explicitly titled Warning.
pub(crate) fn warning_once(app: &mut PhotocraftApp, message: impl Into<String>, pref: &'static str) -> Option<DialogId> {
    alert_once_under(app, tl!("Warning"), message, pref, None)
}

/// [`alert_once`] opened as a child of the dialog `parent`: the host waits for the child's answer
/// before an OK aimed at the parent goes through, and closes the child when the parent is cancelled.
/// The Batch Override message is a child of the form whose box was ticked (#13668).
pub(crate) fn alert_once_in(app: &mut PhotocraftApp, message: impl Into<String>, pref: &'static str, parent: DialogId) -> Option<DialogId> {
    alert_once_under(app, TITLE, message, pref, Some(parent))
}

/// Builds the dismissible prompt with the requested title and opens it plain or under `parent`.
fn alert_once_under(app: &mut PhotocraftApp, title: &str, message: impl Into<String>, pref: &'static str, parent: Option<DialogId>) -> Option<DialogId> {
    if dismissed(app, pref) {
        return None;
    }
    let prompt = StandardPrompt::custom(message.into())
        .title(title.to_owned())
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .dont_show_again()
        .tag(AlertOnce { pref });
    // Escape answers OK to the message that announces a transform box (#31596). The other messages close as before.
    let prompt = if pref == crate::symmetry_ui::UNSUPPORTED_PATH_PREF { prompt.escape(PromptChoice::Proceed) } else { prompt };
    open_prompt_under(app, prompt, parent).ok().or_else(|| prompt_tagged::<AlertOnce>(app))
}

/// [`alert_once`] with Continue (the default, Enter) and Cancel (Escape) instead of OK, as the
/// reference shows for the Spot Healing Brush's Alt-click (#12563). Neither button acts: the caller
/// has already refused what opened it. The ticked box is kept on Continue, as on [`alert_once`]'s OK.
/// `None` once the box was ticked for `pref`.
pub fn alert_once_continue(app: &mut PhotocraftApp, message: impl Into<String>, pref: &'static str) -> Option<DialogId> {
    if dismissed(app, pref) {
        return None;
    }
    let prompt = StandardPrompt::custom(message.into())
        .title(TITLE)
        .button(PromptChoice::Proceed, tl!("Continue").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .dont_show_again()
        .tag(AlertOnce { pref });
    open_prompt(app, prompt).ok().or_else(|| prompt_tagged::<AlertOnce>(app))
}

/// Whether "Don't show again" was ticked on the question remembered as `pref`.
pub fn dismissed(app: &PhotocraftApp, pref: &str) -> bool {
    app.session.prefs().dialogs.get(pref).and_then(|v| v.get("skip")).and_then(Value::as_bool) == Some(true)
}

/// Whether Reset All Warning Dialogs brought back the question remembered as `pref` and it has not shown since.
pub(crate) fn restored(app: &PhotocraftApp, pref: &str) -> bool {
    app.session.prefs().dialogs.get(pref).and_then(|value| value.get(WARNING_DIALOG_RESTORED)).and_then(Value::as_bool) == Some(true)
}

/// Confirms the immediate reset independently of the Preferences window's draft. Over the open window `parent` it shows in
/// that window, which covers the main one (#30994).
pub(crate) fn ask_reset_warning_dialogs(app: &mut PhotocraftApp, parent: Option<DialogId>) {
    let prompt = StandardPrompt::custom(tl!("Show previously dismissed warning dialogs again?"))
        .title(tl!("Preferences"))
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("OK"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .tag(ResetWarningDialogs);
    let _ = open_prompt_under(app, prompt, parent);
}

/// Asks before the reset on quit, over the open Preferences window `parent` as [`ask_reset_warning_dialogs`].
pub(crate) fn ask_reset_preferences_on_quit(app: &mut PhotocraftApp, parent: Option<DialogId>) {
    let prompt = StandardPrompt::custom(tl!("Are you sure you want to reset preferences when quitting PhotoCraft?"))
        .title(tl!("Preferences"))
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("OK"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .tag(ResetPreferencesOnQuit);
    let _ = open_prompt_under(app, prompt, parent);
}

fn warning_pref(prompt: &StandardPrompt) -> Option<&'static str> {
    use super::{
        assign_profile_layers_alert, convert_layers_filters_prompt, convert_layers_prompt, delete_layer_comp_prompt, delete_layer_prompt, live_shape_prompt,
        mask_trash_prompt, replace_layer_mask_prompt, video_transform_prompt, warp_grid_prompt,
    };
    use crate::analysis::note_alerts::{DELETE_NOTE_PREF, NoteQuestion};

    if let Some(once) = prompt.tag_as::<AlertOnce>() {
        Some(once.pref)
    } else if prompt.tag_as::<super::full_screen_notice::PendingFullScreen>().is_some() {
        Some(super::full_screen_notice::PREF)
    } else if prompt.tag_as::<crate::panels::preset_panels::new_tool_preset::BrushPresetFirst>().is_some() {
        Some(crate::panels::preset_panels::new_tool_preset::PREF)
    } else if prompt.tag_as::<convert_layers_prompt::RetainTransforms>().is_some() {
        Some(convert_layers_prompt::PREF)
    } else if prompt.tag_as::<delete_layer_prompt::PendingDelete>().is_some() {
        Some(delete_layer_prompt::PREF)
    } else if prompt.tag_as::<delete_layer_prompt::MenuDelete>().is_some() {
        Some(delete_layer_prompt::MENU_PREF)
    } else if prompt.tag_as::<delete_layer_comp_prompt::DeleteComp>().is_some() {
        Some(delete_layer_comp_prompt::PREF)
    } else if let Some(asked) = prompt.tag_as::<super::delete_text_styles_prompt::DeleteStyles>() {
        Some(asked.pref())
    } else if prompt.tag_as::<live_shape_prompt::LiveShapeAsk>().is_some() {
        Some(live_shape_prompt::PREF)
    } else if prompt.tag_as::<video_transform_prompt::VideoTransform>().is_some() {
        Some(video_transform_prompt::PREF)
    } else if prompt.tag_as::<warp_grid_prompt::WarpGridAsk>().is_some() {
        Some(warp_grid_prompt::PREF)
    } else if prompt.tag_as::<assign_profile_layers_alert::AssignProfileAsk>().is_some() {
        Some(assign_profile_layers_alert::PREF)
    } else if prompt.tag_as::<convert_layers_filters_prompt::ConvertLayersFilters>().is_some() {
        Some(convert_layers_filters_prompt::PREF)
    } else if prompt.tag_as::<super::convert_smart_filters_info::ConvertInfo>().is_some() {
        Some(super::convert_smart_filters_info::PREF)
    } else if prompt.tag_as::<super::create_layer_warning::CreateLayer>().is_some() {
        Some(super::create_layer_warning::PREF)
    } else if prompt.tag_as::<super::flatten_hidden_alert::FlattenHidden>().is_some() {
        Some(super::flatten_hidden_alert::PREF)
    } else if prompt.tag_as::<super::purge_prompt::PurgeAsk>().is_some() {
        Some(super::purge_prompt::PREF)
    } else if matches!(prompt.tag_as::<NoteQuestion>(), Some(NoteQuestion::Delete { .. })) {
        Some(DELETE_NOTE_PREF)
    } else if prompt.tag_as::<crate::analysis::DeleteMeasurements>().is_some() {
        Some(crate::analysis::DELETE_MEASUREMENTS_PREF)
    } else if prompt.tag_as::<crate::analysis::log_panel::DeleteColumns>().is_some() {
        Some(crate::analysis::log_panel::DELETE_COLUMNS_PREF)
    } else if prompt.tag_as::<replace_layer_mask_prompt::ReplaceMask>().is_some() {
        Some(replace_layer_mask_prompt::PREF)
    } else if let Some(replace) = prompt.tag_as::<super::replace_vector_mask_prompt::ReplaceVectorMask>() {
        replace.pref()
    } else if let Some(trash) = prompt.tag_as::<mask_trash_prompt::MaskTrash>() {
        trash.pref()
    } else if prompt.tag_as::<crate::menus::invoke::PointOverflowAsk>().is_some() {
        Some(crate::menus::invoke::POINT_OVERFLOW_PREF)
    } else {
        None
    }
}

/// Apply the reset's initial checkbox value once, before the prompt first receives input.
pub(crate) fn feed_restored_warning(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(prompt) = app.framework.dialogs.get_mut::<StandardPrompt>() else { return };
    let Some(pref) = warning_pref(prompt) else { return };
    let restored = app.session.prefs().dialogs.get(pref).and_then(|value| value.get(WARNING_DIALOG_RESTORED)).and_then(Value::as_bool) == Some(true);
    if restored && prompt.set_json_field(ctx, "skip", json!(true)).is_ok() {
        app.session.edit_prefs(|prefs| prefs.dialogs.remove(pref));
    }
}

/// [`alert_once`] with the catalog's info icon beside the message, as the reference shows for the
/// Content-Aware Fill workspace's Custom sampling alert (#16693). The other alerts keep their look.
pub fn info_once(app: &mut PhotocraftApp, message: impl Into<String>, pref: &'static str) -> Option<DialogId> {
    if dismissed(app, pref) {
        return None;
    }
    let prompt = StandardPrompt::custom(message.into())
        .title(TITLE)
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .dont_show_again()
        .tag(AlertOnce { pref });
    open_prompt(app, prompt).ok().or_else(|| prompt_tagged::<AlertOnce>(app))
}

/// [`info_once`] opened as a child of the dialog `parent`, as [`alert_once_in`]: the notice a dialog shows about
/// itself as it opens (#26617). `None` once the box was ticked for `pref`.
pub(crate) fn info_once_in(app: &mut PhotocraftApp, message: impl Into<String>, pref: &'static str, parent: DialogId) -> Option<DialogId> {
    if dismissed(app, pref) {
        return None;
    }
    let prompt = StandardPrompt::custom(message.into())
        .title(TITLE)
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .dont_show_again()
        .tag(AlertOnce { pref });
    open_prompt_under(app, prompt, Some(parent)).ok().or_else(|| prompt_tagged::<AlertOnce>(app))
}

/// [`alert_once_in`] titled "Preferences" with the warning icon, for a warning a Preferences row opens over the window
/// (#25907). `None` once the box was ticked for `pref`.
pub(crate) fn preferences_warning_once(app: &mut PhotocraftApp, message: impl Into<String>, pref: &'static str, parent: DialogId) -> Option<DialogId> {
    if dismissed(app, pref) {
        return None;
    }
    let prompt = StandardPrompt::custom(message.into())
        .title(tl!("Preferences").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .dont_show_again()
        .tag(AlertOnce { pref });
    open_prompt_under(app, prompt, Some(parent)).ok().or_else(|| prompt_tagged::<AlertOnce>(app))
}

/// Whether the warning reset restored the question remembered as `pref`: its box then starts ticked, once. For the
/// questions drawn outside the dialog host, which [`feed_restored_warning`] does not reach, and for an answer that
/// arrives before that feed ran.
pub(crate) fn take_restored(app: &mut PhotocraftApp, pref: &str) -> bool {
    let restored = app.session.prefs().dialogs.get(pref).and_then(|value| value.get(WARNING_DIALOG_RESTORED)).and_then(Value::as_bool) == Some(true);
    if restored {
        app.session.edit_prefs(|prefs| prefs.dialogs.remove(pref));
    }
    restored
}

/// Keeps "Don't show again" for the question remembered as `pref`, with the other dialog preferences.
pub fn remember_skip(app: &mut PhotocraftApp, pref: &str) {
    remember_skip_or(app, pref, tl!("The preference could not be saved: {error}"));
}

/// [`remember_skip`] with `failure` (a template with `{error}`) as the status text when the preference
/// could not be saved.
pub(crate) fn remember_skip_or(app: &mut PhotocraftApp, pref: &str, failure: &str) {
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert(pref.into(), json!({"skip": true}));
    });
    if let Err(error) = crate::prefs_ui::save_preferences(app) {
        app.ui.status = crate::i18n::fmt(failure, &[("error", &error)]);
        app.ui.status_error = true;
    }
}

/// Reports a refused answer in the status bar: a prompt's answer has no reply to carry the error.
pub(crate) fn report_error(app: &mut PhotocraftApp, error: impl Into<String>) {
    app.ui.status = error.into();
    app.ui.status_error = true;
}

/// Reports the `Err` of a prompt's answer; the value of an `Ok` is dropped.
pub(crate) fn report(app: &mut PhotocraftApp, result: Result<Value, String>) {
    if let Err(error) = result {
        report_error(app, error);
    }
}

/// The `PROMPTS` entry of [`alert_once`]: stores a ticked box. `false` when the answer is another
/// family's.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if answer.take_tag::<ResetPreferencesOnQuit>().is_some() {
        if answer.choice == PromptChoice::Proceed {
            let result = app.run(RESET_ON_QUIT, json!({}));
            report(app, result);
        }
        return true;
    }
    if answer.take_tag::<ResetWarningDialogs>().is_some() {
        if answer.choice == PromptChoice::Proceed {
            let result = app.run(RESET_WARNING_DIALOGS, json!({})).and_then(|_| crate::prefs_ui::save_preferences(app));
            if let Err(error) = result {
                report_error(app, error);
            }
        }
        return true;
    }
    let Some(AlertOnce { pref }) = answer.take_tag::<AlertOnce>() else { return false };
    if answer.skip {
        remember_skip(app, pref);
    }
    // The one of these alerts that something waits for: the box over a new symmetry path (#31596).
    if pref == crate::symmetry_ui::UNSUPPORTED_PATH_PREF {
        crate::symmetry_ui::open_panel_box(app);
    }
    true
}

/// Opens `prompt` unless a `StandardPrompt` is already open. `Err` carries the open prompt's id.
pub(crate) fn open_prompt(app: &mut PhotocraftApp, prompt: StandardPrompt) -> Result<DialogId, DialogId> {
    open_prompt_under(app, prompt, None)
}

/// [`open_prompt`] with the prompt opened as a child of `parent` ([`DialogHost::open_child`]), so the
/// host answers it before its parent and closes it with that parent.
pub(crate) fn open_prompt_under(app: &mut PhotocraftApp, prompt: StandardPrompt, parent: Option<DialogId>) -> Result<DialogId, DialogId> {
    let host = &mut app.framework.dialogs;
    match host.get::<StandardPrompt>().map(StackDialog::id) {
        Some(open) => Err(open),
        None => Ok(match parent {
            Some(parent) => host.open_child(prompt, parent),
            None => host.open(prompt),
        }),
    }
}

/// Takes the answer of a closed alert: it carries nothing, and the host keeps one plain result per dialog type.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    let _ = app.framework.dialogs.take::<HostedAlert>();
}

/// The ids of the alerts open now: the plain alert and the prompt of [`alert_once`]. For tests.
#[cfg(test)]
pub(crate) fn alerts(app: &PhotocraftApp) -> Vec<DialogId> {
    let host = &app.framework.dialogs;
    host.get::<HostedAlert>().map(StackDialog::id).into_iter().chain(prompt_tagged::<AlertOnce>(app)).collect()
}

/// Whether a `StandardPrompt` is open, whatever it asks: [`open_prompt`] opens no other one meanwhile.
pub(crate) fn prompt_open(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.get::<StandardPrompt>().is_some()
}

/// The open `StandardPrompt` when its tag is a `T`.
pub(crate) fn prompt_tagged<T: std::any::Any>(app: &PhotocraftApp) -> Option<DialogId> {
    app.framework.dialogs.get::<StandardPrompt>().filter(|prompt| prompt.tag_as::<T>().is_some()).map(StackDialog::id)
}

/// The tag of the open `StandardPrompt` when it is a `T`.
pub(crate) fn prompt_tag<T: std::any::Any>(app: &PhotocraftApp) -> Option<&T> {
    app.framework.dialogs.get::<StandardPrompt>()?.tag_as::<T>()
}
