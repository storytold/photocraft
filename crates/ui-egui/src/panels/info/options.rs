//! Info Panel Options › Status Information: saved flags and the Panel Options dialog (#35239).

use craft::ui::bars::BarWords;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, StackDialog, dialog_id, serde_fields, set_serde_field};
use craft::ui::layout_components::Stack;
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::runtime::env::{Env, Label};
use craft::ui::sections::GroupBox;
use egui::Ui;
use serde_json::Value;

use crate::PhotocraftApp;

pub(crate) const OPTIONS_PREF: &str = "ui.infoPanelOptions";

/// Status Information items toggled in Info › Panel Options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InfoPanelOptions {
    pub document_profile: bool,
    pub document_dimensions: bool,
    pub layer_count: bool,
}

/// Saves the Info panel's Status Information options with the preferences.
pub fn persist_options(app: &mut PhotocraftApp) {
    let Ok(value) = serde_json::to_value(app.ui.info_options) else { return };
    if app.session.prefs().dialogs.get(OPTIONS_PREF) == Some(&value) {
        return;
    }
    app.session.prefs.edit(|p| {
        p.dialogs.insert(OPTIONS_PREF.into(), value);
    });
}

/// Restores saved Info panel options; missing or unreadable entries keep the defaults.
pub fn restore_options(app: &mut PhotocraftApp) {
    if let Some(value) = app.session.prefs().dialogs.get(OPTIONS_PREF)
        && let Ok(options) = serde_json::from_value::<InfoPanelOptions>(value.clone())
    {
        app.ui.info_options = options;
    }
}

/// The Info Panel Options dialog, editing [`InfoPanelOptions`].
pub(crate) struct InfoPanelOptionsDialog {
    id: DialogId,
    options: InfoPanelOptions,
}

impl InfoPanelOptionsDialog {
    pub(crate) fn new(initial: InfoPanelOptions) -> Self {
        Self { id: dialog_id("info-panel-options"), options: initial }
    }
}

impl StackDialog for InfoPanelOptionsDialog {
    type Result = InfoPanelOptions;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _stack: &DialogStack) -> Option<DialogResult<InfoPanelOptions>> {
        let words = Env::of(ui).words::<BarWords>();
        let shown = FormDialog::new(Label::from(tl!("Info Panel Options")), Bind::bound(&mut self.options)).show(ui, |ui, _, options| {
            GroupBox::new(Label::from(tl!("Status Information")), None).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    Checkbox::new(Bind::bound(&mut options.document_profile)).label(words.readout_document_profile.clone()).show(ui);
                    Checkbox::new(Bind::bound(&mut options.document_dimensions)).label(words.readout_document_dimensions.clone()).show(ui);
                    Checkbox::new(Bind::bound(&mut options.layer_count)).label(words.readout_layer_count.clone()).show(ui);
                });
            });
            true
        });
        match (shown.accepted, shown.closed) {
            (Some(options), _) => Some(DialogResult::Ok(options)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<InfoPanelOptions> {
        Some(self.options)
    }

    fn json_fields(&self) -> Option<Value> {
        serde_fields(&self.options)
    }

    fn set_json_field(&mut self, _ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        set_serde_field(&mut self.options, field, value)
    }
}

/// Opens the Info Panel Options dialog over the current options.
pub(crate) fn open_options(app: &mut PhotocraftApp) -> DialogId {
    app.framework.dialogs.open(InfoPanelOptionsDialog::new(app.ui.info_options))
}

/// Applies the Info Panel Options dialog's OK result; Cancel changes nothing.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(DialogResult::Ok(options)) = app.framework.dialogs.take::<InfoPanelOptionsDialog>() else { return };
    app.ui.info_options = options;
    persist_options(app);
    ctx.request_repaint();
}
