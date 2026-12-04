//! The frame's contextual task bar: Import or Replace Image and Fit Content to Frame. It shares the crop bar's
//! place, pin and Hide setting.

use super::{Target, report, select, selected, visible};
use crate::PhotocraftApp;
use crate::state::{TaskBarContext, Tool};
use craft::behavior::kurbo::Point;
use craft::ui::buttons::Button;
use craft::ui::canvas_controls::TaskBar;
use craft::ui::contract::{Bind, Show as _};
use photocraft_doc::Layer;
use serde_json::json;

/// Shows the bar under the selected frame inside `at` (the canvas rect), while [`wanted`] picks a frame and no
/// gesture, transform or dialog is running.
pub(crate) fn show(ui: &mut egui::Ui, app: &mut PhotocraftApp, at: egui::Rect) -> bool {
    if crate::canvas::tools::in_gesture(app)
        || app.ui.transform.is_some()
        || app.dialog_open()
        || !app.ui.panels.context_task_bar
        // Tab in Standard Screen Mode takes the task bar down with the chrome (#16841).
        || crate::view_cmds::chrome_hiding(app)
    {
        return false;
    }
    let Some(l) = wanted(app) else { return false };
    let (id, empty) = (l.id, l.children().is_none_or(|c| c.is_empty()));
    let Some(f) = &l.frame else { return false };
    let b = f.bounds();
    let (x0, y0, x1, y1) = (f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
    let anchor = [Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)];

    if let Some(doc) = app.session.active().map(|d| d.doc.id.0) {
        app.ui.enter_task_bar_context(TaskBarContext::Frame { doc, layer: id.0 });
    }
    let mut import = false;
    let mut fit = false;
    let shown = TaskBar::new(tl!("Frame"), &anchor, Bind::bound(&mut app.ui.panels.task_bar)).show(ui, at, |ui, _| {
        import |= Button::new(if empty { tl!("Import Image…") } else { tl!("Replace Image…") }).show(ui).clicks > 0;
        if !empty {
            fit |= Button::new(tl!("Fit Content to Frame")).show(ui).clicks > 0;
        }
    });
    let hide = shown.output.hide;
    if hide {
        app.ui.panels.context_task_bar = false;
    }
    if import {
        select(app, id, Target::Frame);
        let ctx = ui.ctx().clone();
        let r = crate::menus::invoke(app, &ctx, "file.placeEmbedded", json!({}));
        report(app, r);
    }
    if fit {
        let r = app.run("layer.frame.fit", json!({"layer":id.0,"mode":"contentToFrame"}));
        report(app, r);
    }
    true
}

/// The frame the bar is for (#19677). A rectangle frame at the top of the layer stack, as measured in the reference,
/// has its bar with every tool but Crop (which has its own bar), also while it is hidden, but only while it alone is
/// selected (not its content, not with other layers) and no selection is active. Other frames (other shapes, inside
/// a group or artboard) were not measured and keep the earlier rule: the Frame tool and a visible frame.
pub(crate) fn wanted(app: &PhotocraftApp) -> Option<&Layer> {
    let l = selected(app)?;
    let st = app.session.active()?;
    let measured = st.doc.path_of(l.id).is_some_and(|p| p.len() == 1) && l.frame.as_ref().is_some_and(|f| f.path == unit_rect());
    let shows = if measured {
        app.ui.tool != Tool::Crop && st.selected_layers() == [l.id] && st.doc.selection.is_none()
    } else {
        app.ui.tool == Tool::Frame && visible(app, l.id)
    };
    shows.then_some(l)
}

/// The outline a rectangle frame keeps: the unit square its transform scales to the frame.
fn unit_rect() -> photocraft_doc::Path {
    photocraft_engine::vector_cmds::shape_path(&json!({"kind":"rect","rect":[0, 0, 1, 1]})).unwrap_or_default()
}

#[cfg(test)]
#[path = "task_bar_visibility_tests.rs"]
mod task_bar_visibility_tests;
