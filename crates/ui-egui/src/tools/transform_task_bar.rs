//! Free Transform's contextual task bar, using the framework's shared `TaskBar`. The box Transform On Drop puts on a
//! dropped patch (`cam_transform`) has the same bar (#33101).
//! Presets edit the open box; Cancel and Done use the existing session actions.
//! Content-Aware Scale has the same bar with the rotate and flip icons greyed (#30936).
//! Crop, Warp, Transform Selection and Frame keep their controls.
//! As in the reference application the bar has no More menu (Window > Contextual Task Bar hides it) (#16756)
//! and hangs centred under the box (#28378).

use craft::behavior::IconId;
use craft::behavior::kurbo::Point;
use craft::behavior::overlay::{Align, Side};
use craft::draw::ui::transform::TransformPhase;
use craft::theme::Variant;
use craft::ui::buttons::{Button, IconButton};
use craft::ui::canvas_controls::TaskBar;
use craft::ui::contract::{Bind, Props as _, Show as _};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::{FreeTransform, TaskBarContext, Tool};

enum Action {
    Preset(&'static str),
    Cancel,
    Done,
}

/// The open box the bar hangs under: which one it is, and its corners in document points.
struct OpenBox {
    context: TaskBarContext,
    corners: [Point; 4],
    /// Content-Aware Scale: Rotate and Flip do nothing in this session, so the icons are greyed.
    content_aware: bool,
}

#[derive(Clone, Copy)]
struct ShownRect {
    context: TaskBarContext,
    rect: [f32; 4],
}

fn shown_id() -> egui::Id {
    egui::Id::unique("free-transform-task-bar-rect")
}

fn open_box(app: &PhotocraftApp, chrome_hides_bar: bool) -> Option<OpenBox> {
    // Tab hides the editor chrome and Shift+Tab hides the dock while keeping the tool controls.
    if !app.ui.panels.context_task_bar || app.ui.tool == Tool::Crop || app.dialog_open() || chrome_hides_bar {
        return None;
    }
    if app.ui.transform.is_none()
        && let Some(t) = crate::cam_transform::current(app)
    {
        let context = TaskBarContext::DroppedPatch { doc: t.document, session: t.id };
        return Some(OpenBox { context, corners: t.session.quad(), content_aware: false });
    }
    let doc = app.session.active()?.doc.id.0;
    let t = free_transform(app)?;
    Some(OpenBox { context: TaskBarContext::Transform { doc, session: t.id }, corners: t.session.quad(), content_aware: t.content_aware.is_some() })
}

fn free_transform(app: &PhotocraftApp) -> Option<&FreeTransform> {
    let active = app.session.active()?;
    let preview = app.transform_preview.as_ref()?;
    if preview.doc.id != active.doc.id || crate::transform_tool::committing(app).is_some() {
        return None;
    }
    app.ui.transform.as_ref().filter(|t| {
        t.session.phase() == TransformPhase::Box
            && !t.selection
            // Main's Frame tool has its own task bar and must keep it.
            && !crate::frame_tool::frame_transform(t)
    })
}

pub fn eligible(app: &PhotocraftApp) -> bool {
    open_box(app, crate::view_cmds::chrome_hiding(app)).is_some()
}

pub(crate) fn shown_rect(app: &PhotocraftApp, ctx: &egui::Context) -> Option<[f32; 4]> {
    let context = open_box(app, crate::view_cmds::chrome_hiding(app))?.context;
    let shown = ctx.data(|data| data.get_temp::<ShownRect>(shown_id()))?;
    (shown.context == context).then_some(shown.rect)
}

/// Called on the document's primary canvas, where the framework shows its transform, and on its front view for the box
/// of a dropped patch.
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, area: egui::Rect) -> bool {
    let hidden = crate::view_cmds::chrome_hiding_in(app, ui);
    // The canvas run that shows the bar records where; a replay of that run shows it there still.
    let Some(OpenBox { context, corners, content_aware }) = open_box(app, hidden) else {
        ui.ctx().data_mut(|data| data.remove::<ShownRect>(shown_id()));
        return false;
    };
    let dropped_patch = matches!(context, TaskBarContext::DroppedPatch { .. });
    app.ui.enter_task_bar_context(context);
    let ctx = ui.ctx().clone();
    let mut place = app.ui.panels.task_bar;
    let shown = TaskBar::new(tl!("Contextual Task Bar"), &corners, Bind::bound(&mut place)).more_menu(false).side(Side::Below, Align::Center).show(
        ui,
        area,
        |ui, _| {
            let mut action = None;
            for (icon, label, id) in [
                ("rotate_ccw", tl!("Rotate 90° Counter Clockwise"), "edit.transform.rotate90Ccw"),
                ("rotate_cw", tl!("Rotate 90° Clockwise"), "edit.transform.rotate90Cw"),
                ("flip_horizontal", tl!("Flip Horizontal"), "edit.transform.flipHorizontal"),
                ("flip_vertical", tl!("Flip Vertical"), "edit.transform.flipVertical"),
            ] {
                if IconButton::new(IconId::new(icon)).label(label).enabled(!content_aware).show(ui).clicked() {
                    action = Some(Action::Preset(id));
                }
            }
            if Button::new(tl!("Cancel")).variant(Variant::GHOST).show(ui).clicked() {
                action = Some(Action::Cancel);
            }
            if Button::new(tl!("Done")).variant(Variant::SECONDARY).show(ui).clicked() {
                action = Some(Action::Done);
            }
            action
        },
    );
    app.ui.panels.task_bar = place;
    match shown.inner.flatten() {
        // The menu's Rotate and Flip commands act on the layer here, not on the dropped patch's box.
        Some(Action::Preset(id)) if dropped_patch => {
            if let Some(preset) = crate::transform_tool::preset_for_command(id) {
                crate::cam_transform::apply_preset(app, preset);
            }
        }
        Some(Action::Cancel) if dropped_patch => crate::cam_transform::cancel(app),
        Some(Action::Done) if dropped_patch => crate::cam_transform::commit(app),
        Some(Action::Preset(id)) => {
            if let Err(error) = crate::menus::invoke(app, &ctx, id, json!({ crate::transform_tool::TASK_BAR_CLICK: true })) {
                app.ui.status = error;
                app.ui.status_error = true;
            }
        }
        Some(Action::Cancel) => crate::transform_tool::cancel(app),
        Some(Action::Done) => crate::transform_tool::apply_box(app),
        None => {}
    }
    if open_box(app, hidden).is_some_and(|open| open.context == context) {
        let r = shown.output.rect;
        ctx.data_mut(|data| data.insert_temp(shown_id(), ShownRect { context, rect: [r.min.x, r.min.y, r.max.x, r.max.y] }));
    } else {
        ctx.data_mut(|data| data.remove::<ShownRect>(shown_id()));
    }
    true
}

#[cfg(test)]
#[path = "../task_bar_free_transform_controls_tests.rs"]
mod task_bar_free_transform_controls_tests;

#[cfg(test)]
#[path = "cas_task_bar_tests.rs"]
mod cas_task_bar_tests;

#[cfg(test)]
#[path = "task_bar_shift_tab_hide_tests.rs"]
mod task_bar_shift_tab_hide_tests;

#[cfg(test)]
#[path = "task_bar_centred_tests.rs"]
mod task_bar_centred_tests;
