//! Where the keys go after a popup of the options bar's own buttons closes (#31209). The tool preset picker, the tool
//! icon's right-click menu and the workspace switcher hand the key focus back to the button they opened from, as every
//! popup does. A button the pointer pressed has no more use for the keys: Enter and Space would open the popup again
//! and Escape would not reach the crop or the text on the canvas. So the keys go back to the canvas, or to the text
//! being edited. A popup used with the keyboard alone leaves the focus on its button, so Tab goes on from there.

use craft::ui::runtime::focus::{self, FocusTarget};
use craft::ui::runtime::overlay;

use crate::PhotocraftApp;
use crate::tools::type_tool;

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
        button.ctx.data_mut(|d| d.insert_temp(self.key(), (button.id, button.rect)));
    }

    /// The button as last shown, and where.
    fn button(self, ctx: &egui::Context) -> Option<(egui::Id, egui::Rect)> {
        ctx.data(|d| d.get_temp(self.key()))
    }

    /// Whether this opener's button has the key focus.
    fn focused(self, ctx: &egui::Context) -> bool {
        self.button(ctx).is_some_and(|(id, _)| focus::has(ctx, id))
    }

    /// Whether a popup that hangs from `anchor` is this opener's: at its button, or at the point right-clicked on it.
    fn opened(self, ctx: &egui::Context, anchor: egui::Rect) -> bool {
        self.button(ctx).is_some_and(|(_, rect)| rect.contains(anchor.center()))
    }
}

/// What is kept between frames to tell whether a popup of the bar closed and whether the pointer was in use.
#[derive(Clone, Copy, Debug, Default)]
struct Watch {
    /// The last press was the pointer's, not a key's or assistive technology's.
    pointer: bool,
    /// A popup of an [`Opener`] was open in the last frame, or the dialog one of its rows opened.
    open: bool,
    /// The pointer opened it, or was pressed while it was open.
    by_pointer: bool,
    /// The last [`hand_back`] asked for the focus to go to the text being edited, which it takes at the next pass.
    editor_asked: bool,
}

/// Whether the last [`hand_back`] asked for the key focus to go to the text being edited, which has it only from the
/// next pass: the keypad Enter of this frame is still the editor's (`keypad_enter_commits`).
pub(crate) fn editor_asked(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Watch>(watch_id())).is_some_and(|watch| watch.editor_asked)
}

fn watch_id() -> egui::Id {
    egui::Id::unique("photocraft.options-bar.popup-focus")
}

/// Gives the keys back once the popup of one of the [`Opener`]s has closed, before the frame's own keys are routed. A
/// dialog a row of the popup opened counts as the popup still being open: it returns the focus to the button as well.
/// A popup, flyout or dialog that is not the bar's neither starts nor prolongs the wait.
pub(crate) fn hand_back(app: &PhotocraftApp, ctx: &egui::Context, raw: &egui::RawInput) {
    let id = watch_id();
    let mut watch: Watch = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    watch.editor_asked = false;
    let ours = app.ui.tool_preset_picker || overlay::open_popups(ctx).iter().any(|(_, anchor, _)| Opener::ALL.iter().any(|opener| opener.opened(ctx, *anchor)));
    if ours || (watch.open && app.dialog_open()) {
        if !watch.open {
            watch = Watch { open: true, by_pointer: watch.pointer, ..watch };
        }
        watch.by_pointer |= raw.events.iter().any(|event| matches!(event, egui::Event::PointerButton { pressed: true, .. }));
    } else if std::mem::take(&mut watch.open) && watch.by_pointer && Opener::ALL.iter().any(|opener| opener.focused(ctx)) {
        watch.editor_asked = release(app, ctx);
    }
    let last = raw.events.iter().rev().find_map(|event| match event {
        egui::Event::PointerButton { pressed: true, .. } => Some(true),
        egui::Event::Key { pressed: true, .. } | egui::Event::AccessKitActionRequest(_) => Some(false),
        _ => None,
    });
    watch.pointer = last.unwrap_or(watch.pointer);
    ctx.data_mut(|d| d.insert_temp(id, watch));
}

/// Moves the key focus from the button to the text being edited in the shown document, else to nothing, where the keys are the canvas's.
/// Whether it asked for the text being edited.
fn release(app: &PhotocraftApp, ctx: &egui::Context) -> bool {
    if type_tool::active_edit(app).is_some()
        && let Some(editor) = app.canvas_tools.type_tool.editor()
    {
        focus::request(ctx, FocusTarget::Id(editor));
        true
    } else {
        if let Some(button) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(button));
        }
        false
    }
}
