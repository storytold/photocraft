//! The frame's contextual task bar: Import or Replace Image and Fit Content to Frame. It shares the crop bar's
//! place, pin and Hide setting.

use super::{Target, report, select, selected, visible};
use crate::PhotocraftApp;
use crate::state::{TaskBarContext, Tool};
use craft::behavior::kurbo::Point;
use craft::ui::buttons::Button;
use craft::ui::canvas_controls::{CanvasControlWords, TaskBar};
use craft::ui::contract::{Bind, Show as _};
use craft::ui::runtime::{access, env::Env};
use photocraft_doc::{Frame, Layer, LayerId};
use serde_json::json;

/// The widget last drawn for this viewport's selected frame, and the actions it showed.
#[derive(Clone)]
pub(crate) struct Shown {
    doc: u64,
    layer: LayerId,
    widget: egui::Id,
    pub(crate) empty: bool,
    pub(crate) buttons: Vec<String>,
}

fn shown_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("frame-task-bar-inspect", ctx.viewport_id()))
}

fn target(app: &PhotocraftApp) -> Option<(u64, &Layer, &Frame)> {
    if app.ui.tool != Tool::Frame
        || crate::canvas::tools::in_gesture(app)
        || app.ui.transform.is_some()
        || app.dialog_open()
        || !app.ui.panels.context_task_bar
        // Tab in Standard Screen Mode takes the task bar down with the chrome (#16841).
        || crate::view_cmds::chrome_hiding(app)
    {
        return None;
    }
    let layer = selected(app)?;
    let frame = layer.frame.as_deref()?;
    let doc = app.session.active()?.doc.id.0;
    visible(app, layer.id).then_some((doc, layer, frame))
}

fn empty(layer: &Layer) -> bool {
    layer.children().is_none_or(|children| children.is_empty())
}

/// The Frame bar's rect from the last finished viewport pass, while its target still matches.
pub(crate) fn shown(app: &PhotocraftApp, ctx: &egui::Context) -> Option<(egui::Rect, Shown)> {
    let (doc, layer, _) = target(app)?;
    let shown = ctx.data(|data| data.get_temp::<Shown>(shown_id(ctx)))?;
    if shown.doc != doc || shown.layer != layer.id || shown.empty != empty(layer) {
        return None;
    }
    // The widget rect exists on a memo replay too, but disappears when this viewport stops drawing the bar.
    Some((access::bounds(ctx, shown.widget)?, shown))
}

/// Shows the bar under the selected frame inside `at` (the canvas rect), while the Frame tool is active and no
/// frame drag, transform or dialog is running.
pub(crate) fn show(ui: &mut egui::Ui, app: &mut PhotocraftApp, at: egui::Rect) {
    let ctx = ui.ctx().clone();
    let record = shown_id(&ctx);
    let measuring = ui.is_sizing_pass();
    let Some((doc, layer, frame)) = target(app) else {
        if !measuring {
            ctx.data_mut(|data| data.remove::<Shown>(record));
        }
        return;
    };
    let (id, empty) = (layer.id, empty(layer));
    let b = frame.bounds();
    let (x0, y0, x1, y1) = (f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
    let anchor = [Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)];

    app.ui.enter_task_bar_context(TaskBarContext::Frame { doc, layer: id.0 });
    let place_image = if empty { tl!("Import Image…") } else { tl!("Replace Image…") };
    let fit_content = (!empty).then(|| tl!("Fit Content to Frame"));
    let mut import = false;
    let mut fit = false;
    let shown = TaskBar::new(tl!("Frame"), &anchor, Bind::bound(&mut app.ui.panels.task_bar)).show(ui, at, |ui, _| {
        import |= Button::new(place_image).show(ui).clicks > 0;
        if let Some(label) = fit_content {
            fit |= Button::new(label).show(ui).clicks > 0;
        }
    });
    let hide = shown.output.hide;
    if !measuring {
        let rect = shown.output.rect;
        if !hide && !shown.output.closed && rect.is_finite() && rect.is_positive() {
            let env = Env::of(ui);
            let words = env.words::<CanvasControlWords>();
            let more = env.view().resolve(&words.task_bar_more).as_str().to_owned();
            let buttons = std::iter::once(place_image.to_owned()).chain(fit_content.map(str::to_owned)).chain([more]).collect();
            ctx.data_mut(|data| data.insert_temp(record, Shown { doc, layer: id, widget: shown.output.response.id, empty, buttons }));
        } else {
            ctx.data_mut(|data| data.remove::<Shown>(record));
        }
    }
    if hide {
        app.ui.panels.context_task_bar = false;
    }
    if import {
        select(app, id, Target::Frame);
        let r = crate::menus::invoke(app, &ctx, "file.placeEmbedded", json!({}));
        report(app, r);
    }
    if fit {
        let r = app.run("layer.frame.fit", json!({"layer":id.0,"mode":"contentToFrame"}));
        report(app, r);
    }
}
