//! Where the keys go after a control is clicked during a text edit (#33033, #33844). A click moves the key focus to
//! the control it lands on, and there the next letters are tool shortcuts. The text being edited keeps the keys instead,
//! as in the reference application: once the click is over and no dialog, list or menu is showing, the focus goes back
//! to the editor (and, when the click was in a floating panel's own window, OS window focus returns to the editor's
//! window). A field takes typed letters, so it keeps the focus until it lets it go (Enter, Escape). A control reached
//! with Tab keeps it too, so panels and the bar still work by keyboard.

use craft::ui::runtime::focus::{self, FocusTarget};
use craft::ui::runtime::overlay::{self, OpenFilter};

use crate::PhotocraftApp;

/// App-level state shared with non-root viewports ([`WindowReturnKeyboard`]).
#[derive(Clone, Copy, Debug, Default)]
struct Shared {
    text_edit: bool,
    overlay: bool,
    editor: Option<egui::Id>,
    flyout: Option<egui::Id>,
}

impl Shared {
    fn of(app: &PhotocraftApp) -> Self {
        let overlay =
            app.dialog_open() || app.ui.palette.open || app.ui.tool_preset_picker || app.ui.canvas_tool_menu.is_some() || app.ui.brush_picker.is_some();
        Self { text_edit: app.ui.text_edit.is_some(), overlay, editor: app.canvas_tools.type_tool.editor, flyout: crate::panel_docking::standing_flyout(app) }
    }
}

fn shared_key() -> egui::Id {
    egui::Id::unique("photocraft.type-editor-keyboard-shared")
}

/// Records the app's open-edit and overlay state for floating panel and document windows (`note_text_edit_open`).
pub(super) fn note_shared(app: &PhotocraftApp, ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(shared_key(), Shared::of(app)));
}

fn tab_key(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("photocraft.type-editor-keyboard-tab", viewport))
}

/// Records Tab presses in non-root viewports ahead of the runtime's plugin, which removes Tab from `RawInput` (#33844).
pub(crate) struct WindowTabWatch;

impl egui::Plugin for WindowTabWatch {
    fn debug_name(&self) -> &'static str {
        "photocraft.window_tab_watch"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if input.viewport_id != egui::ViewportId::ROOT
            && input.events.iter().any(|event| matches!(event, egui::Event::Key { key: egui::Key::Tab, pressed: true, .. }))
        {
            ctx.data_mut(|d| d.insert_temp(tab_key(input.viewport_id), true));
        }
    }
}

/// Returns keyboard and OS window focus after a click in a floating panel's or document's own window (#33844).
/// Must be registered after the runtime plugin so `focus::end` and `overlay::end_pass` have settled the pass.
pub(crate) struct WindowReturnKeyboard;

impl egui::Plugin for WindowReturnKeyboard {
    fn debug_name(&self) -> &'static str {
        "photocraft.window_return_keyboard"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        let viewport = ctx.viewport_id();
        if viewport == egui::ViewportId::ROOT || ui.is_sizing_pass() || ctx.will_discard() {
            return;
        }
        let shared = ctx.data(|d| d.get_temp::<Shared>(shared_key())).unwrap_or_default();
        let tab = ctx.data_mut(|d| d.remove_temp::<bool>(tab_key(viewport))).unwrap_or(false);
        let (pressed, down, window_focused) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.any_down(), i.focused));
        step(ctx, viewport, &shared, tab, window_focused, pressed, down);
    }
}

/// What is kept between frames, per viewport.
#[derive(Clone, Copy, Debug, Default)]
struct Watch {
    /// The pointer was pressed, and where that left the focus is not settled yet.
    pressed: bool,
    /// A Tab press cancelled return while the pointer was down; ignore the rest of that press until release.
    tab_cancelled_press: bool,
    /// The keys were asked back while nothing had the focus: not again until something has it, as an editor that is not
    /// shown cannot take them.
    asked: bool,
    /// A text field in another window than the editor's had focus: when it gives it up, the editor gets the keys back.
    had_field_focus: bool,
}

/// Gives the keys back to the open text edit, before the frame's own keys are routed. It reads the focus and the pointer
/// as the last pass left them, which holds for automation's input too: that joins a pass after the raw input stage.
pub(crate) fn return_keyboard(app: &PhotocraftApp, ctx: &egui::Context, raw: &egui::RawInput) {
    let shared = Shared::of(app);
    ctx.data_mut(|d| d.insert_temp(shared_key(), shared));
    let tab = raw.events.iter().any(|event| matches!(event, egui::Event::Key { key: egui::Key::Tab, pressed: true, .. }));
    let (pressed, down) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.any_down()));
    step(ctx, egui::ViewportId::ROOT, &shared, tab, raw.focused, pressed, down);
}

fn step(ctx: &egui::Context, viewport: egui::ViewportId, shared: &Shared, tab: bool, window_focused: bool, pressed: bool, down: bool) {
    let key = egui::Id::unique(("photocraft.type-editor-keyboard-watch", viewport));
    if !shared.text_edit || (viewport != egui::ViewportId::ROOT && super::editing::editor_viewport(ctx).is_none()) {
        ctx.data_mut(|d| d.remove_temp::<Watch>(key));
        return;
    }
    let mut watch: Watch = ctx.data(|d| d.get_temp(key)).unwrap_or_default();
    if tab {
        watch.pressed = false;
        watch.had_field_focus = false;
        watch.tab_cancelled_press = down;
    }
    if watch.tab_cancelled_press {
        if !down {
            watch.tab_cancelled_press = false;
        }
    } else {
        watch.pressed |= pressed || down;
    }
    if !down && !overlay_open(shared, ctx) {
        let editor_vp = super::editing::editor_viewport(ctx).unwrap_or(egui::ViewportId::ROOT);
        if viewport == editor_vp {
            let editor = shared.editor.is_some_and(|editor| focus::is_focused(ctx, editor));
            let give_back = if focus::has_any(ctx) {
                watch.asked = false;
                watch.pressed && !editor && !field_focused(ctx)
            } else {
                !std::mem::replace(&mut watch.asked, true)
            };
            if give_back {
                focus::request(ctx, FocusTarget::Doc(super::controls::TYPE_EDITOR));
            }
        } else {
            let has_focus = focus::has_any(ctx);
            let is_field = has_focus && field_focused(ctx);
            let give_back = if has_focus { watch.pressed && !is_field } else { watch.pressed || std::mem::take(&mut watch.had_field_focus) };
            if is_field {
                watch.had_field_focus = true;
            } else if !has_focus {
                watch.had_field_focus = false;
            }
            if give_back {
                if let Some(focused) = ctx.memory(|m| m.focused()) {
                    ctx.memory_mut(|m| m.surrender_focus(focused));
                }
                super::editing::focus_editor(ctx);
                if window_focused {
                    ctx.send_viewport_cmd_to(editor_vp, egui::ViewportCommand::Focus);
                }
                ctx.request_repaint_of(editor_vp);
            }
        }
        watch.pressed = false;
    }
    ctx.data_mut(|d| d.insert_temp(key, watch));
}

/// Whether a dialog, list or menu is showing: it has the keys, and the focus settles once it closes. The flyout of a
/// collapsed panel is a popup too, but one that stays open during the edit, so it counts as a panel (#31459).
fn overlay_open(shared: &Shared, ctx: &egui::Context) -> bool {
    shared.overlay
        || overlay::open_popups(ctx).iter().any(|(id, ..)| Some(*id) != shared.flyout)
        || overlay::any_open(ctx, OpenFilter::AnyModal)
        || ctx.any_popup_open()
}

/// Whether the focus is on a field that takes typed letters.
fn field_focused(ctx: &egui::Context) -> bool {
    ctx.text_edit_focused() || focus::focused_rec(ctx).is_some_and(|rec| focus::takes_letters(&rec.stop.keys))
}
