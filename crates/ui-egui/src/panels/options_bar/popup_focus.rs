//! Where the keys go after a popup of the options bar's own buttons closes (#31209). The tool preset picker, the tool
//! icon's right-click menu and the workspace switcher hand the key focus back to the button they opened from, as every
//! popup does. A button the pointer pressed has no more use for the keys: Enter and Space would open the popup again
//! and Escape would not reach the crop or the text on the canvas. So the keys go back to the canvas, or to the text
//! being edited. A popup opened and closed with the keyboard leaves the focus on its button, so Tab goes on from there.

use craft::ui::runtime::focus::{self, FocusTarget};
use craft::ui::runtime::overlay;

use crate::PhotocraftApp;

/// The bar's buttons whose popups hand the keys back.
#[derive(Clone, Copy, Debug)]
pub(super) enum Opener {
    /// The tool icon: the tool preset picker and the Reset Tool menu.
    Tool,
    /// The workspace switcher.
    Workspace,
}

impl Opener {
    const ALL: [Opener; 2] = [Opener::Tool, Opener::Workspace];

    fn key(self) -> egui::Id {
        egui::Id::unique("photocraft.options-bar.popup-opener").with(self as u8)
    }

    /// Notes the button shown for this opener.
    pub(super) fn note(self, button: &egui::Response) {
        button.ctx.data_mut(|d| d.insert_temp(self.key(), button.id));
    }

    /// Whether this opener's button has the key focus.
    fn focused(self, ctx: &egui::Context) -> bool {
        ctx.data(|d| d.get_temp::<egui::Id>(self.key())).is_some_and(|button| focus::has(ctx, button))
    }
}

/// What is kept between frames to tell when a popup closed and whether the pointer was in use.
#[derive(Clone, Copy, Debug, Default)]
struct Watch {
    /// The last press was the pointer's, not a key's.
    pointer: bool,
    /// A popup or dialog was open in the last frame.
    open: bool,
    /// The pointer opened it.
    by_pointer: bool,
}

/// Gives the keys back once the popup of one of the [`Opener`]s has closed, before the frame's own keys are routed. A
/// dialog a row of the popup opened counts as the popup still being open: it returns the focus to the button as well.
pub(crate) fn hand_back(app: &PhotocraftApp, ctx: &egui::Context, raw: &egui::RawInput) {
    let id = egui::Id::unique("photocraft.options-bar.popup-focus");
    let mut watch: Watch = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let open = app.ui.tool_preset_picker || app.dialog_open() || !overlay::open_popups(ctx).is_empty();
    if open && !watch.open {
        watch.by_pointer = watch.pointer;
    } else if !open && watch.open && (watch.by_pointer || watch.pointer) && Opener::ALL.iter().any(|opener| opener.focused(ctx)) {
        release(app, ctx);
    }
    watch.open = open;
    let last = raw.events.iter().rev().find_map(|event| match event {
        egui::Event::PointerButton { pressed: true, .. } => Some(true),
        egui::Event::Key { pressed: true, .. } => Some(false),
        _ => None,
    });
    watch.pointer = last.unwrap_or(watch.pointer);
    ctx.data_mut(|d| d.insert_temp(id, watch));
}

/// Moves the key focus from the button to the text being edited, else to nothing, where the keys are the canvas's.
fn release(app: &PhotocraftApp, ctx: &egui::Context) {
    if app.ui.text_edit.is_some()
        && let Some(editor) = app.canvas_tools.type_tool.editor()
    {
        focus::request(ctx, FocusTarget::Id(editor));
    } else if let Some(button) = ctx.memory(|m| m.focused()) {
        ctx.memory_mut(|m| m.surrender_focus(button));
    }
}
