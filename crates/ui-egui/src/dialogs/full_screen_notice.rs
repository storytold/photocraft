//! The toolbar cycle asks before entering Full Screen; the shell still owns every other screen-mode path.
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::runtime::commands::{
    self, Binding, CommandDef, CommandDefError, CommandRef, CommandScope, CommandSet, EditCommand, FireSource, Fired, Platform,
};
use craft::ui::runtime::env::Env;
use craft::ui::shell::{ScreenMode, ScreenModeCommands};

use super::alerts;
use crate::PhotocraftApp;

pub(crate) const PREF: &str = "view.screenMode.fullScreen.notice";

pub(crate) struct PendingFullScreen {
    previous: ScreenMode,
}

/// A taking-only subset: it registers no commands and leaves explicit modes and the other cycle edge in the shell queue.
#[derive(Clone, Copy)]
struct EnteringCycle(ScreenModeCommands);

impl CommandSet for EnteringCycle {
    const SCOPE: CommandScope = ScreenModeCommands::SCOPE;
    fn from_ref(command: &CommandRef) -> Option<Self> {
        let command = ScreenModeCommands::from_ref(command)?;
        (command == ScreenModeCommands::Cycle).then_some(Self(command))
    }
    fn id(self) -> &'static str {
        self.0.id()
    }
    fn defs() -> Result<Vec<CommandDef>, CommandDefError> {
        ScreenModeCommands::defs()
    }
    fn no_default_on() -> Vec<(&'static str, Platform)> {
        ScreenModeCommands::no_default_on()
    }
    fn edits() -> Vec<(&'static str, EditCommand)> {
        ScreenModeCommands::edits()
    }
    fn holds() -> Vec<(&'static str, CommandScope)> {
        ScreenModeCommands::holds()
    }
    fn platform_defaults() -> Result<Vec<(&'static str, Platform, Binding)>, CommandDefError> {
        ScreenModeCommands::platform_defaults()
    }
}

fn pending_cycle() -> egui::Id {
    egui::Id::unique("photocraft.full_screen_toolbar_cycle")
}

/// Take a toolbar cycle before the next shell pass can apply it.
pub(crate) fn after_button(app: &mut PhotocraftApp, ui: &egui::Ui, button: egui::Id) {
    if alerts::dismissed(app, PREF) {
        return;
    }
    let chain = Env::of(ui).view().command_chain().clone();
    let Some((_, fired)) = commands::take_around::<EnteringCycle>(ui.ctx(), button, &chain) else { return };
    if !matches!(fired.source, FireSource::Pointer | FireSource::Access) {
        // Only toolbar activation asks. A future producer queuing a key/menu command during the body keeps its route.
        commands::fire(ui.ctx(), fired.command, fired.source);
        return;
    }
    ui.ctx().data_mut(|data| data.insert_temp(pending_cycle(), Some(fired)));
}

/// Decide using the mode the shell applied this pass, including any command it took before drawing the toolbar.
pub(crate) fn finish_cycle(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(fired) = ctx.data_mut(|data| data.remove_temp::<Option<Fired>>(pending_cycle()).flatten()) else { return };
    if app.ui.view.screen_mode == ScreenMode::FullScreenWithMenuBar {
        ask(app);
    } else {
        commands::fire(ctx, fired.command, fired.source);
    }
}

fn ask(app: &mut PhotocraftApp) {
    if app.session.documents().is_empty() {
        return;
    }
    let prompt = StandardPrompt::custom(tl!("Full Screen Mode hides the application controls. Press F or Escape to return to Standard Screen Mode."))
        .title(tl!("Full Screen"))
        .button(PromptChoice::Proceed, tl!("Enter Full Screen"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .dont_show_again()
        .tag(PendingFullScreen { previous: app.ui.view.screen_mode });
    let _ = alerts::open_prompt(app, prompt);
}

pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(pending) = answer.take_tag::<PendingFullScreen>() else { return false };
    if answer.choice == PromptChoice::Proceed && app.ui.view.screen_mode == pending.previous && !app.session.documents().is_empty() {
        // Pure view state: the shell follows the confirmed mode next pass without a document command or History step.
        app.ui.view.screen_mode = ScreenMode::FullScreen;
        if answer.skip {
            alerts::remember_skip(app, PREF);
        }
    }
    true
}

#[cfg(test)]
#[path = "full_screen_notice_tests.rs"]
mod tests;
