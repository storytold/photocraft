//! The Paragraph panel's own panel menu (☰). The dock adds its rows after these.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};

use super::{PhotocraftApp, justification_dialog};

/// The Paragraph panel menu's own commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::CommandSet)]
#[command(prefix = "paragraphMenu")]
pub(crate) enum ParagraphMenuCommand {
    #[command(label = "Justification...")]
    Justification,
}

/// The rows of the Paragraph panel menu, before the dock's own rows.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    vec![PanelRow::Command(CommandRef::from(ParagraphMenuCommand::Justification))]
}

/// The states of the menu's commands: its row is always available.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    crate::app::framework::derived_states(app, name, &(), || vec![(CommandRef::from(ParagraphMenuCommand::Justification), CommandState::new())])
}

/// Runs a fired command of the Paragraph menu; false for another set's command.
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(ParagraphMenuCommand::Justification) = ParagraphMenuCommand::from_ref(command) else { return false };
    if let Err(e) = justification_dialog::open(app) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    true
}
