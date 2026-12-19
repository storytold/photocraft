//! The frame's contextual task bar: Import or Replace Image, fitting actions, and the selected frame's stroke
//! swatch, width and alignment (#19676). It shares the crop bar's place, pin and Hide setting. Its ⋯ menu starts with
//! More Properties, which brings the Properties panel forward on the frame (#19679).

use super::{Target, report, select, selected, stroke, visible};
use crate::PhotocraftApp;
use crate::state::{TaskBarContext, Tool};
use craft::behavior::{IconId, kurbo::Point};
use craft::ui::buttons::{Button, IconButton, PopupMark};
use craft::ui::canvas_controls::{CanvasControlWords, TaskBar};
use craft::ui::contract::{Bind, Entry, PopupKind, Props as _, Show as _, Trigger};
use craft::ui::menu::Menu;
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
    target_with(app, crate::view_cmds::chrome_hiding(app))
}

/// [`target`] with whether the shell hides the task bars, as the caller read it.
fn target_with(app: &PhotocraftApp, chrome_hiding: bool) -> Option<(u64, &Layer, &Frame)> {
    if crate::canvas::tools::in_gesture(app)
        || app.ui.transform.is_some()
        || app.dialog_open()
        || !app.ui.panels.context_task_bar
        // Tab in Standard Screen Mode takes the task bar down with the chrome (#16841), Shift+Tab with the dock.
        || chrome_hiding
    {
        return None;
    }
    let layer = wanted(app)?;
    let frame = layer.frame.as_deref()?;
    Some((app.session.active()?.doc.id.0, layer, frame))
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

/// Shows the bar under the selected frame inside `at` (the canvas rect), while [`wanted`] picks a frame and no
/// gesture, transform or dialog is running.
pub(crate) fn show(ui: &mut egui::Ui, app: &mut PhotocraftApp, at: egui::Rect) -> bool {
    let ctx = ui.ctx().clone();
    let record = shown_id(&ctx);
    let measuring = ui.is_sizing_pass();
    let Some((doc, layer, f)) = target_with(app, crate::view_cmds::chrome_hiding_in(app, ui)) else {
        if !measuring {
            ctx.data_mut(|data| data.remove::<Shown>(record));
        }
        return false;
    };
    let (id, empty) = (layer.id, empty(layer));
    let image_fit = app.session.active().is_some_and(|st| st.doc.selection.is_none()) && photocraft_engine::frame_cmds::has_image_fit_menu(layer);
    let frame_stroke = f.stroke.clone();
    let locked = app.session.active().is_some_and(|st| {
        let locks = st.doc.effective_locks(id);
        locks.all || locks.position
    });
    let b = f.bounds();
    let (x0, y0, x1, y1) = (f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
    let anchor = [Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)];

    app.ui.enter_task_bar_context(TaskBarContext::Frame { doc, layer: id.0 });
    let place_image = if empty { tl!("Import Image…") } else { tl!("Replace Image…") };
    let fit_content =
        (!empty).then(|| if image_fit { tl!("Decide how the frame and its content fit in relation to each other") } else { tl!("Fit Content to Frame") });
    let mut import = false;
    let mut fit = None;
    let mut edit = None;
    let mut place = app.ui.panels.task_bar;
    let key = format!("frame-task-bar:{}:stroke", id.0);
    let shown = TaskBar::new(tl!("Frame"), &anchor, Bind::bound(&mut place)).leading_more_action(tl!("More Properties")).show(ui, at, |ui, _| {
        import |= Button::new(place_image).show(ui).clicks > 0;
        if let Some(label) = fit_content {
            if image_fit {
                if let Some(mode) = fit_menu(ui, doc, id.0, label) {
                    fit = Some(mode);
                }
            } else if Button::new(label).show(ui).clicks > 0 {
                fit = Some("contentToFrame");
            }
        }
        edit = stroke::bar_cells(app, ui, frame_stroke.as_ref(), locked, &key);
    });
    app.ui.panels.task_bar = place;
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
    // More Properties: the frame selected, the Properties panel shown and brought forward.
    if shown.output.leading_action {
        select(app, id, Target::Frame);
        let r = crate::menus::invoke(app, &ctx, "window.panel.properties", json!({"show": true}));
        report(app, r);
    }
    if import {
        select(app, id, Target::Frame);
        let r = crate::menus::invoke(app, &ctx, "file.placeEmbedded", json!({}));
        report(app, r);
    }
    if let Some(mode) = fit {
        let r = app.run("layer.frame.fit", json!({"layer":id.0,"mode":mode}));
        report(app, r);
    }
    // Only the selected frame's stroke changes, not the Frame tool's options, one "Set Frame Stroke" step a change.
    if let Some(e) = edit {
        let mut p = json!({"layer":id.0,"stroke":stroke::param(&e.stroke),"historyName":photocraft_engine::frame_cmds::SET_FRAME_STROKE});
        if let Some(k) = e.change.coalesce {
            p["coalesce"] = json!(k);
        }
        let r = app.run("layer.frame.set", p);
        report(app, r);
    }
    true
}

fn fit_menu(ui: &mut egui::Ui, doc: u64, layer: u64, tip: &'static str) -> Option<&'static str> {
    let opener = IconButton::new(IconId::new("scale_horizontal"))
        .id_salt(("frame-fit", doc, layer))
        .label(tip)
        .tooltip(tip)
        .popup(PopupKind::Menu)
        .popup_mark(PopupMark::Menu)
        .show(ui);
    let entries = [
        Entry::new("contentToFrame", tl!("Fill Frame Proportionally")),
        Entry::new("frameToContent", tl!("Fit Frame to Content")),
        Entry::new("centerContent", tl!("Center Content in Frame")),
    ];
    Menu::new(tip).opened_by(&opener.response, Trigger::Click).pick(ui, &entries).picked
}

/// The frame the bar is for (#19677). A rectangle frame at the top of the layer stack, as measured in the reference,
/// has its bar with every tool but Crop (which has its own bar), also while it is hidden, but only while it alone is
/// selected (not its content, not with other layers) and no selection is active. Other frames (other shapes, inside
/// a group or artboard) were not measured and keep the earlier rule: the Frame tool and a visible frame.
pub(crate) fn wanted(app: &PhotocraftApp) -> Option<&Layer> {
    let l = selected(app)?;
    let st = app.session.active()?;
    let measured = st.doc.path_of(l.id).is_some_and(|p| p.len() == 1) && l.frame.as_ref().is_some_and(|f| photocraft_engine::frame_cmds::is_rectangle(f));
    let shows = if measured {
        app.ui.tool != Tool::Crop && st.selected_layers() == [l.id] && st.doc.selection.is_none()
    } else {
        app.ui.tool == Tool::Frame && visible(app, l.id)
    };
    shows.then_some(l)
}

#[cfg(test)]
#[path = "task_bar_more_menu_tests.rs"]
mod task_bar_more_menu_tests;

#[cfg(test)]
#[path = "task_bar_visibility_tests.rs"]
mod task_bar_visibility_tests;

#[cfg(test)]
#[path = "frame_fit_popup_tests.rs"]
mod frame_fit_popup_tests;
