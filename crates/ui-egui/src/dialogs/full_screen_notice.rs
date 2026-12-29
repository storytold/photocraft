//! Full Screen entry from the toolbar and View menu asks before changing the window mode (#19189).
//! Keyboard cycling and the other screen modes retain their shell routes.
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StackDialog, StandardPrompt};
use craft::ui::runtime::commands::{
    self, Binding, CommandDef, CommandDefError, CommandRef, CommandScope, CommandSet, EditCommand, FireSource, Fired, Platform,
};
use craft::ui::runtime::env::Env;
use craft::ui::shell::{ScreenMode, ScreenModeCommands, ScreenModeSet};

use super::alerts;
use crate::PhotocraftApp;

pub(crate) const PREF: &str = "view.screenMode.fullScreen.notice";

pub(crate) struct PendingFullScreen {
    previous: ScreenMode,
    #[cfg(not(target_arch = "wasm32"))]
    waited_reply: Option<std::sync::mpsc::Sender<serde_json::Value>>,
}

/// A taking-only subset: it registers no commands and leaves the explicit modes in the shell queue.
#[derive(Clone, Copy)]
struct ScreenSelection<const EXPLICIT: bool>(ScreenModeCommands);

impl<const EXPLICIT: bool> CommandSet for ScreenSelection<EXPLICIT> {
    const SCOPE: CommandScope = ScreenModeCommands::SCOPE;
    fn from_ref(command: &CommandRef) -> Option<Self> {
        let command = ScreenModeCommands::from_ref(command)?;
        (if EXPLICIT { command == ScreenModeCommands::FullScreen } else { matches!(command, ScreenModeCommands::Cycle | ScreenModeCommands::CycleBack) })
            .then_some(Self(command))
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

/// A toolbar cycle held until the shell has applied this pass's mode: the command, how it fired and the modes it steps through.
#[derive(Clone)]
struct HeldCycle {
    command: ScreenModeCommands,
    fired: Fired,
    set: ScreenModeSet,
}

fn pending_cycle() -> egui::Id {
    egui::Id::unique("photocraft.full_screen_toolbar_cycle")
}

/// Take the explicit menu selection before the shell applies it.
pub(crate) fn after_menu(app: &mut PhotocraftApp, ui: &egui::Ui) {
    if alerts::dismissed(app, PREF) || app.session.documents().is_empty() {
        return;
    }
    let chain = Env::of(ui).view().command_chain().clone();
    let Some((_, fired)) = commands::take_around::<ScreenSelection<true>>(ui.ctx(), ui.scope_id(), &chain) else { return };
    if matches!(fired.source, FireSource::Menu) {
        let _ = ask(app);
    } else {
        commands::fire(ui.ctx(), fired.command, fired.source);
    }
}

/// Whether a native menu click should ask before the shell receives it.
pub(crate) fn native_selection(app: &mut PhotocraftApp, command: &CommandRef) -> bool {
    if ScreenModeCommands::from_ref(command) != Some(ScreenModeCommands::FullScreen) || app.session.documents().is_empty() || alerts::dismissed(app, PREF) {
        return false;
    }
    let _ = ask(app);
    true
}

/// Take a toolbar cycle before the next shell pass can apply it.
pub(crate) fn after_button(app: &mut PhotocraftApp, ui: &egui::Ui, button: egui::Id) {
    if alerts::dismissed(app, PREF) {
        return;
    }
    let env = Env::of(ui);
    let chain = env.view().command_chain().clone();
    let set = env.get::<ScreenModeSet>();
    let Some((ScreenSelection(command), fired)) = commands::take_around::<ScreenSelection<false>>(ui.ctx(), button, &chain) else { return };
    if !matches!(fired.source, FireSource::Pointer | FireSource::Access) {
        // Only toolbar activation asks. A future producer queuing a key/menu command during the body keeps its route.
        commands::fire(ui.ctx(), fired.command, fired.source);
        return;
    }
    ui.ctx().data_mut(|data| data.insert_temp(pending_cycle(), Some(HeldCycle { command, fired, set })));
}

/// Decide using the mode the shell applied this pass, including any command it took before drawing the toolbar.
pub(crate) fn finish_cycle(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(held) = ctx.data_mut(|data| data.remove_temp::<Option<HeldCycle>>(pending_cycle()).flatten()) else { return };
    let current = app.ui.view.screen_mode;
    // Click from With Menu Bar and Shift+click from Standard both land in Full Screen; every other edge keeps its route.
    let enters = held.command.apply(current, held.set) == ScreenMode::FullScreen;
    if enters && !app.session.documents().is_empty() {
        let _ = ask(app);
    } else {
        commands::fire(ctx, held.fired.command, held.fired.source);
    }
}

pub(crate) fn ask(app: &mut PhotocraftApp) -> Result<DialogId, DialogId> {
    if let Some(open) = app.framework.dialogs.get::<StandardPrompt>().map(StackDialog::id) {
        return Err(open);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let waited_reply = app.full_screen_wait_reply.take();
    let prompt = StandardPrompt::custom(tl!("Press Tab to show or hide the panels. Move the pointer to a screen edge to reveal a hidden panel."))
        .title(tl!("Message"))
        .paragraph(tl!("Press F or Escape to return to Standard Screen Mode."))
        .button(PromptChoice::Proceed, tl!("Full Screen"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .dont_show_again()
        .tag(PendingFullScreen {
            previous: app.ui.view.screen_mode,
            #[cfg(not(target_arch = "wasm32"))]
            waited_reply,
        });
    alerts::open_prompt(app, prompt)
}

pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(pending) = answer.take_tag::<PendingFullScreen>() else { return false };
    // The reset's tick is used once: a notice answered before the dialog pass fed it still consumes it.
    let _ = alerts::take_restored(app, PREF);
    let accepted = answer.choice == PromptChoice::Proceed && app.ui.view.screen_mode == pending.previous && !app.session.documents().is_empty();
    if accepted {
        // Pure view state: the shell follows the confirmed mode next pass without a document command or History step.
        app.ui.view.screen_mode = ScreenMode::FullScreen;
        if answer.skip {
            alerts::remember_skip(app, PREF);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(reply) = pending.waited_reply {
        let result = if accepted {
            serde_json::json!({"ok": true, "result": null})
        } else {
            let (error, error_code) = if answer.choice == PromptChoice::Cancel {
                ("Full Screen mode was cancelled", "cancelled")
            } else {
                ("Full Screen mode could not be applied because the view or document changed", "command_disabled")
            };
            serde_json::json!({"ok": false, "error": error, "errorCode": error_code})
        };
        let _ = reply.send(result);
    }
    true
}

#[cfg(test)]
#[path = "full_screen_notice_tests.rs"]
mod tests;
