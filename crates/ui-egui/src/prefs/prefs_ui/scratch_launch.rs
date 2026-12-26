//! Scratch Disk Preferences (#25984): the Scratch Disks list in a small window of its own, opened by holding Ctrl+Alt
//! while the app starts. Until it closes, crash recovery and the files the launch was given wait
//! (`startup::recovery`), so nothing is written to a scratch disk the user is about to change.

use craft::ui::contract::{Bind, ShowContainer as _};
use craft::ui::dialog::{ButtonPlace, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::patterns::preferences::SettingsDraft;
use craft::ui::sections::GroupBox;
use serde_json::{Value, json};

use super::custom_rows::{SCRATCH_DISKS, forget_scratch_disk_selection, scratch_disks_row};
use crate::PhotocraftApp;

struct ScratchLaunch {
    /// Holds only the scratch disk list, under the key the Preferences page edits it by.
    draft: SettingsDraft,
}

impl ScratchLaunch {
    fn disks(&self) -> Vec<Value> {
        self.draft.get(SCRATCH_DISKS).unwrap_or_default()
    }
}

impl StackDialog for ScratchLaunch {
    type Result = Vec<Value>;

    fn id(&self) -> DialogId {
        dialog_id("photocraft.scratchDiskPreferences")
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<Vec<Value>>> {
        // Alt is still down from the launch when the window appears, so it must not turn Cancel into Reset.
        let out = FormDialog::new(tl!("Scratch Disk Preferences").to_string(), Bind::bound(&mut self.draft))
            .button_place(ButtonPlace::Side)
            .alt_resets(false)
            .show(ui, |ui, _, draft| {
                GroupBox::new(tl!("Scratch Disks"), None).show(ui, |ui, _| scratch_disks_row(ui, draft));
                true
            });
        match (out.accepted, out.closed) {
            (Some(draft), _) => Some(DialogResult::Ok(draft.get(SCRATCH_DISKS).unwrap_or_default())),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Vec<Value>> {
        Some(self.disks())
    }

    fn json_fields(&self) -> Option<Value> {
        Some(json!({"disks": self.disks()}))
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        if field != "disks" {
            return Err(format!("the Scratch Disk Preferences window has no field `{field}`"));
        }
        let disks: Vec<photocraft_engine::prefs::ScratchDisk> = serde_json::from_value(value).map_err(|e| format!("`disks` is not valid: {e}"))?;
        // As on the page, where the last enabled disk can't be unticked.
        if !disks.iter().any(|disk| disk.enabled) {
            return Err("`disks` must keep one disk enabled".into());
        }
        self.draft.set(SCRATCH_DISKS, &disks);
        ctx.request_repaint();
        Ok(())
    }
}

/// Opens the window over the start screen.
pub(super) fn open(app: &mut PhotocraftApp) {
    let disks = json!(app.session.prefs().scratch_disks.disks);
    open_with(app, &disks);
}

/// Opens the window with `disks` as its list.
fn open_with(app: &mut PhotocraftApp, disks: &Value) {
    forget_scratch_disk_selection(app.ctx());
    let mut draft = SettingsDraft::default();
    draft.set(SCRATCH_DISKS, disks);
    app.framework.dialogs.open(ScratchLaunch { draft });
}

/// Whether the window is open, and the start waits for its answer.
pub(crate) fn waiting(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.is_open::<ScratchLaunch>()
}

/// The change OK would make now, which automation is judged for; `None` for another dialog or an unchanged list.
pub(crate) fn command_of(app: &PhotocraftApp, id: DialogId) -> Option<(String, Value)> {
    let disks = app.framework.dialogs.get_by_id::<ScratchLaunch>(id)?.disks();
    changes(app, &disks).then(|| ("prefs.set".to_owned(), params(&disks)))
}

fn changes(app: &PhotocraftApp, disks: &[Value]) -> bool {
    json!(app.session.prefs().scratch_disks.disks) != json!(disks)
}

fn params(disks: &[Value]) -> Value {
    json!({"values": {SCRATCH_DISKS: disks}})
}

/// Stores the list OK answered with; the next frame's upkeep goes on with the start.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(answer) = app.framework.dialogs.take::<ScratchLaunch>() else { return };
    ctx.request_repaint();
    let DialogResult::Ok(disks) = answer else { return };
    if !changes(app, &disks) {
        return;
    }
    if let Err(error) = app.run("prefs.set", params(&disks)) {
        // A notice, as the status bar is not drawn over the start screen this window is for.
        crate::notices::error(app, crate::i18n::fmt(tl!("Preferences weren't saved: {error}"), &[("error", &error)]));
        // A click an automation client injected closed the window before the policy judged the change: it opens again
        // with the list the client gave, as it stays open for a control confirm, and the start keeps waiting.
        if app.automation_input {
            open_with(app, &Value::Array(disks));
        }
    }
}
