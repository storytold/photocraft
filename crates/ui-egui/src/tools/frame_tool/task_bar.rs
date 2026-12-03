//! The frame's contextual task bar: Import or Replace Image and Fit Content to Frame. It shares the crop bar's
//! place, pin and Hide setting.

use super::{Target, report, select, selected, visible};
use crate::PhotocraftApp;
use crate::state::{TaskBarContext, Tool};
use craft::behavior::{IconId, kurbo::Point};
use craft::ui::buttons::{Button, IconButton, PopupMark};
use craft::ui::canvas_controls::TaskBar;
use craft::ui::contract::{Bind, Entry, PopupKind, Props as _, Show as _, Trigger};
use craft::ui::menu::Menu;
use photocraft_doc::Layer;
use serde_json::json;

/// Shows the bar under the selected frame inside `at` (the canvas rect), while [`wanted`] picks a frame and no
/// gesture, transform or dialog is running.
pub(crate) fn show(ui: &mut egui::Ui, app: &mut PhotocraftApp, at: egui::Rect) {
    if crate::canvas::tools::in_gesture(app)
        || app.ui.transform.is_some()
        || app.dialog_open()
        || !app.ui.panels.context_task_bar
        // Tab in Standard Screen Mode takes the task bar down with the chrome (#16841).
        || crate::view_cmds::chrome_hiding(app)
    {
        return;
    }
    let Some(l) = wanted(app) else { return };
    let (id, empty) = (l.id, l.children().is_none_or(|c| c.is_empty()));
    let image_fit = photocraft_engine::frame_cmds::has_image_fit_menu(l);
    let Some(f) = &l.frame else { return };
    let b = f.bounds();
    let (x0, y0, x1, y1) = (f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
    let anchor = [Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)];

    let Some(doc) = app.session.active().map(|d| d.doc.id.0) else { return };
    app.ui.enter_task_bar_context(TaskBarContext::Frame { doc, layer: id.0 });
    let mut import = false;
    let mut fit = None;
    let shown = TaskBar::new(tl!("Frame"), &anchor, Bind::bound(&mut app.ui.panels.task_bar)).show(ui, at, |ui, _| {
        import |= Button::new(if empty { tl!("Import Image…") } else { tl!("Replace Image…") }).show(ui).clicks > 0;
        if image_fit {
            if let Some(mode) = fit_menu(ui, doc, id.0) {
                fit = Some(mode);
            }
        } else if !empty && Button::new(tl!("Fit Content to Frame")).show(ui).clicks > 0 {
            fit = Some("contentToFrame");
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
    if let Some(mode) = fit {
        let r = app.run("layer.frame.fit", json!({"layer":id.0,"mode":mode}));
        report(app, r);
    }
}

fn fit_menu(ui: &mut egui::Ui, doc: u64, layer: u64) -> Option<&'static str> {
    let tip = tl!("Decide how the frame and its content fit in relation to each other");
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
#[path = "task_bar_visibility_tests.rs"]
mod task_bar_visibility_tests;

#[cfg(test)]
#[path = "frame_fit_popup_tests.rs"]
mod frame_fit_popup_tests;
