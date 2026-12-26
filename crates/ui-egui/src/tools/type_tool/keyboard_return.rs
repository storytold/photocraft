//! Where the keys go after a control is clicked during a text edit (#33033). A click moves the key focus to the control
//! it lands on, and there the next letters are tool shortcuts. The text being edited keeps the keys instead, as in the
//! reference application: once the click is over and no dialog, list or menu is showing, the focus goes back to the
//! editor. A field takes typed letters, so it keeps the focus until it lets it go (Enter, Escape). A control reached with
//! Tab keeps it too, so the bar still works by keyboard.

use craft::ui::runtime::focus::{self, FocusTarget};
use craft::ui::runtime::overlay::{self, OpenFilter};

use crate::PhotocraftApp;

/// What is kept between frames.
#[derive(Clone, Copy, Debug, Default)]
struct Watch {
    /// The pointer was pressed, and where that left the focus is not settled yet.
    pressed: bool,
    /// The keys were asked back while nothing had the focus: not again until something has it, as an editor that is not
    /// shown cannot take them.
    asked: bool,
}

/// Gives the keys back to the open text edit, before the frame's own keys are routed. It reads the focus and the pointer
/// as the last pass left them, which holds for automation's input too: that joins a pass after the raw input stage.
pub(crate) fn return_keyboard(app: &PhotocraftApp, ctx: &egui::Context) {
    let key = egui::Id::unique("photocraft.type-editor-keyboard-watch");
    if app.ui.text_edit.is_none() {
        ctx.data_mut(|d| d.remove_temp::<Watch>(key));
        return;
    }
    let mut watch: Watch = ctx.data(|d| d.get_temp(key)).unwrap_or_default();
    let (pressed, down) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.any_down()));
    watch.pressed |= pressed || down;
    if !down && !overlay_open(app, ctx) {
        let editor = app.canvas_tools.type_tool.editor.is_some_and(|editor| focus::is_focused(ctx, editor));
        let give_back = if focus::has_any(ctx) {
            watch.asked = false;
            watch.pressed && !editor && !field_focused(ctx)
        } else {
            !std::mem::replace(&mut watch.asked, true)
        };
        if give_back {
            focus::request(ctx, FocusTarget::Doc(super::controls::TYPE_EDITOR));
        }
        watch.pressed = false;
    }
    ctx.data_mut(|d| d.insert_temp(key, watch));
}

/// Whether a dialog, list or menu is showing: it has the keys, and the focus settles once it closes. The flyout of a
/// collapsed panel is a popup too, but one that stays open during the edit, so it counts as a panel (#31459).
fn overlay_open(app: &PhotocraftApp, ctx: &egui::Context) -> bool {
    let flyout = crate::panel_docking::standing_flyout(app);
    app.dialog_open()
        || app.ui.palette.open
        || app.ui.tool_preset_picker
        || app.ui.canvas_tool_menu.is_some()
        || app.ui.brush_picker.is_some()
        || overlay::open_popups(ctx).iter().any(|(id, ..)| Some(*id) != flyout)
        || overlay::any_open(ctx, OpenFilter::AnyModal)
        || ctx.any_popup_open()
}

/// Whether the focus is on a field that takes typed letters.
fn field_focused(ctx: &egui::Context) -> bool {
    ctx.text_edit_focused() || focus::focused_rec(ctx).is_some_and(|rec| focus::takes_letters(&rec.stop.keys))
}
