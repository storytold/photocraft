//! Image › Adjustments › Equalize with a selection: the dialog that asks what to equalize, as in
//! Photoshop. Equalize Selected Area Only evenly distributes the selected pixels; Equalize Entire
//! Image Based On Selected Area maps the layer within the canvas by the selected pixels' histogram.
//! OK runs `image.adjustments.equalize` with `selectedAreaOnly`. Without a selection, Equalize runs
//! at once.
//!
//! The first opening in an app run is on Equalize Entire Image Based On Selected Area; after OK the
//! dialog reopens on the choice that was used, until the app quits (#30381). The command's own default
//! (`selectedAreaOnly` true) is unchanged, and an Action step's editor opens on the step's value. By
//! hand, a smart object's pixels open it on Equalize Selected Area Only, the only choice that runs on them.
//!
//! The dialog is a hosted parameter dialog whose OK is held: [`check`] refuses it while the
//! document, layer or selection it was opened for is no longer the active one, or the entire image is
//! chosen by hand on a smart object.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

pub const COMMAND: &str = "image.adjustments.equalize";
const KEY: &str = "selectedAreaOnly";
const SELECTED: &str = "selected";
const ENTIRE: &str = "entire";

/// Where the choice of the last OK is kept for the rest of the app run (egui temp data is never saved).
fn last_choice_id() -> egui::Id {
    egui::Id::unique("photocraft.equalize.last_choice")
}

/// Keeps the choice an OK ran with, in the app's own context, which `open` reads: a confirm over the control channel
/// can pass another one. `None`: the dialog asked for no choice.
fn remember_choice(app: &PhotocraftApp, only: Option<bool>) {
    let Some(only) = only else { return };
    app.ctx().data_mut(|d| {
        d.insert_temp(last_choice_id(), only);
    });
}

/// The choice the dialog opens on: the last OK's in this app run, else the entire image. On a smart
/// object it is always the selected area, the only choice Equalize can record as a smart filter.
fn opening_choice(app: &PhotocraftApp) -> &'static str {
    let params = app.with_mask_target(COMMAND, json!({}));
    if photocraft_engine::extra_cmds::equalize_needs_selected_area_only(&app.session, &params).unwrap_or(false) {
        return SELECTED;
    }
    match app.ctx().data(|d| d.get_temp::<bool>(last_choice_id())) {
        Some(true) => SELECTED,
        _ => ENTIRE,
    }
}

/// Whether `key` is the Equalize dialog's.
pub fn owns(key: &str) -> bool {
    key == COMMAND
}

/// Whether Equalize asks first: the active document has a selection and Equalize can run.
pub fn asks(app: &PhotocraftApp) -> bool {
    asks_with(app, &Value::Null)
}

/// [`asks`] for a call with `params`, as an Action step plays it: a layer the step names is the one that must be able
/// to take Equalize, not the active one (a hidden active layer greys the menu entry, not a step naming a shown layer).
pub fn asks_with(app: &PhotocraftApp, params: &Value) -> bool {
    app.session.active().is_some_and(|st| st.doc.selection.is_some()) && app.session.is_enabled_with(COMMAND, params)
}

fn build() -> impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static {
    |fields: &mut DialogFields| {
        let options = vec![
            (SELECTED.to_string(), tl!("Equalize Selected Area Only").into()),
            (ENTIRE.to_string(), tl!("Equalize Entire Image Based On Selected Area").into()),
        ];
        // The opening choice comes from `open`; the framework's saved memory would outlive the app run.
        let rows = vec![Param::new(KEY, tl!("Equalize"), ParamKind::radio(options, Some(ENTIRE.to_string()))).not_remembered()];
        // Bound to the dialog's values, so the drawn choice is the one it opened on and automation sets.
        ParamDialog::new(COMMAND, tl!("Equalize"), rows).values(Bind::bound(fields))
    }
}

/// Opens the dialog on the last choice of this app run ([`opening_choice`]), capturing the document,
/// layer and selection it asks about.
pub fn open(app: &mut PhotocraftApp) -> DialogId {
    let choice = opening_choice(app);
    open_on(app, choice)
}

/// Opens the dialog as an Action step's editor, on the step's recorded `selectedAreaOnly` (the
/// command's default, Selected Area Only, when the step has none), so playing the step and pressing
/// OK gives what it gave before.
pub fn open_step(app: &mut PhotocraftApp, values: &Value) -> DialogId {
    let only = values.get(KEY).and_then(Value::as_bool).unwrap_or(true);
    open_on(app, if only { SELECTED } else { ENTIRE })
}

fn open_on(app: &mut PhotocraftApp, choice: &str) -> DialogId {
    let st = app.session.active();
    let captured = json!({
        "document": st.map(|s| json!(s.doc.id)).unwrap_or(Value::Null),
        "layer": st.and_then(|s| s.active_layer).map(|l| json!(l.0)).unwrap_or(Value::Null),
        "selection": st.and_then(selection_fingerprint).map(Value::String).unwrap_or(Value::Null),
    });
    let fields = DialogFields::from_pairs([(KEY, FieldValue::Text(choice.to_string()))]);

    params::open_param(app, COMMAND, fields, captured, build())
}

/// A hash of the selection's stored tiles and its default value, so OK can tell whether the
/// selection changed after the dialog opened. Tiles that share one allocation (uniform tiles,
/// copy-on-write clones) are hashed once.
pub(crate) fn selection_fingerprint(st: &photocraft_engine::DocState) -> Option<String> {
    let sel = st.doc.selection.as_ref()?;
    let mut h = DefaultHasher::new();
    // A point far outside every tile reads the default value.
    sel.sample_channel(i32::MIN / 2, i32::MIN / 2, 0).to_bits().hash(&mut h);
    let mut seen: HashMap<usize, u64> = HashMap::new();
    for (c, t) in sel.tiles() {
        let tile = *seen.entry(Arc::as_ptr(t) as usize).or_insert_with(|| {
            let mut th = DefaultHasher::new();
            t.bytes().hash(&mut th);
            th.finish()
        });
        (c.tx, c.ty, tile).hash(&mut h);
    }
    Some(format!("{:016x}", h.finish()))
}

/// The held OK's check: OK runs only while the document, layer and selection the dialog was opened
/// for are still the active ones; otherwise the dialog stays open with the reason.
pub fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let captured = params::captured(app, &result.key);
    let st = app.session.active().ok_or_else(|| Label::from("no document"))?;
    if captured.get("document") != Some(&json!(st.doc.id)) {
        return Err("the Equalize dialog belongs to another document".into());
    }
    if st.doc.selection.is_none() {
        return Err("the selection was cleared while the Equalize dialog was open".into());
    }
    if captured.get("layer") != Some(&st.active_layer.map(|l| json!(l.0)).unwrap_or(Value::Null)) {
        return Err("another layer was selected while the Equalize dialog was open".into());
    }
    if captured.get("selection") != Some(&selection_fingerprint(st).map(Value::String).unwrap_or(Value::Null)) {
        return Err("the selection changed while the Equalize dialog was open".into());
    }
    // An Action step runs as recorded, on the layer it names, and ends the Action when it is refused.
    if result.fields.text(KEY) == Some(ENTIRE)
        && crate::actions::token_of(app, result.id).is_none()
        && photocraft_engine::extra_cmds::equalize_needs_selected_area_only(&app.session, &app.with_mask_target(COMMAND, json!({}))).unwrap_or(false)
    {
        return Err("Equalize Entire Image Based On Selected Area is not available on a smart object yet".into());
    }
    Ok(())
}

/// OK: equalizes with the chosen scope and, once that worked, keeps the choice for the next opening in
/// this app run. An Action paused at the dialog goes on with its next step, or ends when Equalize failed.
/// Record Again's editor also replaces its step's choice. Without a selection a step's editor is the command's plain
/// form, whose check box holds the setting itself and is no choice to remember.
pub fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let choice = result.fields.text(KEY).map(|choice| choice != ENTIRE);
    let only = choice.or_else(|| result.fields.bool(KEY)).unwrap_or(true);
    if crate::actions::record_again::owns_dialog(app, result.id) {
        match crate::actions::record_again::confirm(app, result.id, COMMAND, json!({ KEY: only })) {
            Ok(_) => remember_choice(app, choice),
            Err(e) => crate::dialogs::alerts::report_error(app, e),
        }
        return;
    }
    let token = crate::actions::token_of(app, result.id);
    match crate::actions::run_step_dialog(app, result.id, COMMAND, json!({ KEY: only })) {
        Ok(_) => {
            remember_choice(app, choice);
            if let Some(token) = token
                && let Err(e) = crate::actions::resume(app, token)
            {
                crate::dialogs::alerts::report_error(app, e);
            }
        }
        Err(e) => {
            if let Some(token) = token {
                crate::actions::abandoned(app, token);
            }
            crate::dialogs::alerts::report_error(app, e);
        }
    }
}

/// Cancel: an Action paused at the dialog ends there, and Record Again keeps its step as it was.
pub fn cancel(app: &mut PhotocraftApp, _ctx: &egui::Context, dialog: DialogId) {
    crate::actions::record_again::cancel(app, dialog);
    if let Some(token) = crate::actions::token_of(app, dialog) {
        crate::actions::stopped(app, token);
    }
}

#[cfg(test)]
#[path = "equalize_choice_tests.rs"]
mod equalize_choice_tests;
#[cfg(test)]
mod tests;
