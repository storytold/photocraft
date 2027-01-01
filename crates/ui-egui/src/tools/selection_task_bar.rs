//! The selection's contextual task bar (#16752): while a pixel selection is active, a bar centred under
//! the selection's bottom edge (#28378), so under the canvas when the selection covers all of it.
//! Left to right:
//!
//! 1. the grip (the bar's);
//! 2. Modify selection: an icon menu of Transform Selection, Select Border, Smooth Selection, Expand Selection,
//!    Contract Selection, Feather Selection and Select and Mask, which run the Select menu's commands;
//! 3. Invert selection (Select › Inverse);
//! 4. Create mask from selection (Layer › Layer Mask › Reveal Selection), live on the Background too, which becomes
//!    Layer 0 (#29027);
//! 5. Fill selection: a menu of fills (#29038), three that open Edit › Fill on their contents and five that fill at once;
//! 6. New adjustment layer: brings the Adjustments panel to the front (`window.panel.adjustments`, shown);
//! 7. the ••• menu (the bar's: Hide, Reset and Pin);
//! 8. Deselect (Select › Deselect).
//!
//! The reference's generative buttons are left out. The bar steps aside for the Crop tool, a Free Transform box, a
//! text edit and the bars of type layers, frames and the Adjustment Brush; it takes the place of the image layer bar
//! and of the shape layer bar (#29026).

use craft::behavior::IconId;
use craft::behavior::kurbo::Point;
use craft::behavior::overlay::{Align, Side};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::canvas_controls::TaskBar;
use craft::ui::contract::{Bind, Entry, PopupKind, Props as _, Show as _, Trigger};
use craft::ui::menu::Menu;
use photocraft_color::ColorMode;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::{TaskBarContext, Tool};

/// Modify selection's entries, top to bottom, with their commands.
const MODIFY: [(&str, &str); 7] = [
    ("Transform Selection", "select.transformSelection"),
    ("Select Border…", "select.modify.border"),
    ("Smooth Selection…", "select.modify.smooth"),
    ("Expand Selection…", "select.modify.expand"),
    ("Contract Selection…", "select.modify.contract"),
    ("Feather Selection…", "select.modify.feather"),
    ("Select and Mask…", "select.selectAndMask"),
];

/// Fill selection's entries, top to bottom, with the `edit.fill` contents each fills with (#29038).
const FILLS: [(&str, &str); 8] = [
    ("Content-Aware Fill…", "contentAware"),
    ("Fill Color…", "color"),
    ("Fill Pattern…", "pattern"),
    ("Foreground Color", "foreground"),
    ("Background Color", "background"),
    ("Black", "black"),
    ("White", "white"),
    ("50% Gray", "gray"),
];

/// Runs Fill selection's entry for `contents`: the first three open Edit › Fill on it, the others fill at once.
fn fill_with(app: &mut PhotocraftApp, ctx: &egui::Context, contents: &'static str) {
    if matches!(contents, "contentAware" | "color" | "pattern") {
        crate::fill_ui::open_on(app, contents);
        return;
    }
    let params = crate::fill_ui::params_for(app, contents);
    if let Err(e) = crate::menus::invoke(app, ctx, crate::fill_ui::COMMAND, params) {
        crate::notices::error(app, e);
    }
}

/// New adjustment layer's command. The bar runs it with `show`, so a panel already in front stays open.
const ADJUSTMENTS_PANEL: &str = "window.panel.adjustments";

/// The bar shows: Window › Contextual Task Bar ticked, no dialog, the chrome not hidden by Tab, no Free Transform
/// box, not the Crop tool, no text edit, and no other bar that has the canvas.
fn wanted(app: &PhotocraftApp) -> bool {
    app.ui.panels.context_task_bar
        && !app.dialog_open()
        && !crate::view_cmds::chrome_hiding(app)
        && app.ui.transform.is_none()
        && app.ui.tool != Tool::Crop
        && app.ui.text_edit.is_none()
        && !crate::transform_task_bar::eligible(app)
        && !crate::tools::type_tool::task_bar::eligible(app)
        && crate::frame_tool::task_bar::wanted(app).is_none()
        && !crate::tools::adjustment_brush::task_bar_eligible(app)
}

/// Create mask from selection's command.
const MASK: &str = "layer.layerMask.revealSelection";

/// Whether Create mask from selection is live on the Background, as the Layer menu's row is (#30511): it is the one selected
/// layer. The command turns it into Layer 0 with the mask (#29027), as the Layers panel's mask button does. Not in the
/// modes that have no layers to mask, nor with Lock All on it: the command refuses a locked layer before it converts it.
fn masks_background(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    let [layer] = st.selected_layers() else { return false };
    st.active_layer == Some(*layer)
        && st.doc.is_background(*layer)
        && !st.doc.effective_locks(*layer).all
        && !matches!(st.doc.mode, ColorMode::Bitmap | ColorMode::Indexed | ColorMode::Multichannel)
        && app.session.is_enabled(MASK)
        && !crate::crop_ui::blocks(app, MASK)
}

/// The cache key of document `doc`'s selection bounds, the one the selection outline uses.
pub(crate) fn bounds_key(doc: u64) -> u64 {
    u64::MAX - doc
}

/// The part of `selection` on the canvas: the whole canvas for a selection whose pixels past its tiles are selected
/// (an inverted selection), else its pixels' bounds clipped to the canvas.
fn on_canvas(selection: &photocraft_raster::Surface, bounds: photocraft_geom::Rect, canvas: photocraft_geom::Rect) -> photocraft_geom::Rect {
    if selection.default_pixel().first().is_some_and(|v| *v > 0.0) { canvas } else { bounds.intersect(&canvas) }
}

/// Whether the bar can show now: [`wanted`] and a pixel selection with pixels on the canvas. `ui.inspect` checks it,
/// so a bar that can no longer show does not report last frame's rect.
pub fn eligible(app: &PhotocraftApp) -> bool {
    wanted(app) && selected_on_canvas(app)
}

/// Whether the active document has a pixel selection with pixels on the canvas, one this bar can sit under. The
/// shape layer's bar steps aside for it.
pub(crate) fn selected_on_canvas(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    let Some(selection) = st.doc.selection.as_ref() else { return false };
    !on_canvas(selection, app.known_bounds(bounds_key(st.doc.id.0), selection), st.doc.bounds()).is_empty()
}

/// Caches the active selection's bounds for [`selected_on_canvas`], which can only read the cache: a bar that asks it
/// each frame calls this first, or a selection off the canvas is scanned every time.
pub(crate) fn cache_selection_bounds(app: &mut PhotocraftApp) {
    let _ = anchor(app);
}

/// The active document's id and the selection's part on its canvas.
fn anchor(app: &mut PhotocraftApp) -> Option<(u64, photocraft_geom::Rect)> {
    let st = app.session.active()?;
    let (doc, canvas) = (st.doc.id.0, st.doc.bounds());
    let selection = st.doc.selection.clone()?;
    let bounds = on_canvas(&selection, app.cached_bounds(bounds_key(doc), &selection), canvas);
    (!bounds.is_empty()).then_some((doc, bounds))
}

/// Whether the layer selection lets Create mask from selection be live, on top of the command's own state: at most one
/// layer selected, with no Lock all of its own or of a group around it, which the command would refuse (#29093). The
/// Layer menu's row has its own rule, which does not look at a lock held by a group.
fn one_unlocked_layer(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.selected_layers().len() < 2 && !st.active_layer.is_some_and(|l| st.doc.effective_locks(l).all))
}

/// Shows the bar under the active document's selection, inside `area` (the canvas body's rect). Returns whether it
/// showed, so the image layer bar steps aside.
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, area: egui::Rect) -> bool {
    // Shift+Tab hides the dock in this pass: the stored shell state lags a pass behind (#20092).
    if !wanted(app) || crate::view_cmds::chrome_hiding_in(app, ui) {
        return false;
    }
    let Some((doc, b)) = anchor(app) else { return false };
    let (x0, y0, x1, y1) = (f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
    let corners = [Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)];
    // A new or changed selection is a new context: an unpinned bar that was moved goes back under it.
    app.ui.enter_task_bar_context(TaskBarContext::Selection { doc, bounds: [b.x0, b.y0, b.x1, b.y1] });
    let enabled = |id: &str| crate::menus::is_enabled(app, id);
    let modify: Vec<Entry<&'static str>> = MODIFY.iter().map(|(label, id)| Entry::new(*id, tl!(label).to_string()).enabled(enabled(id))).collect();
    let [invert, fill, deselect] = ["select.inverse", "edit.fill", "select.deselect"].map(enabled);
    let mask = enabled(MASK) || masks_background(app);
    let greyed = crate::fill_ui::greyed_contents(app);
    let fills: Vec<Entry<&'static str>> =
        FILLS.iter().map(|(label, contents)| Entry::new(*contents, tl!(label).to_string()).enabled(fill && !greyed.contains(contents))).collect();
    let mut fill_picked = None;
    let mut place = app.ui.panels.task_bar;
    let mask = mask && one_unlocked_layer(app);
    let shown = TaskBar::new(tl!("Contextual Task Bar"), &corners, Bind::bound(&mut place)).side(Side::Below, Align::Center).show(ui, area, |ui, cx| {
        let mut picked = None;
        let menu = IconButton::new(IconId::new("brush")).label(tl!("Modify selection")).popup(PopupKind::Menu).show(ui);
        picked = Menu::new(tl!("Modify selection").to_string()).opened_by(&menu, Trigger::Click).pick(ui, &modify).picked.or(picked);
        for (icon, label, id, on) in
            [("adjustment_invert", tl!("Invert selection"), "select.inverse", invert), ("layer_mask", tl!("Create mask from selection"), MASK, mask)]
        {
            if IconButton::new(IconId::new(icon)).label(label).enabled(on).show(ui).clicked() {
                picked = Some(id);
            }
        }
        let menu = IconButton::new(IconId::new("paint_bucket")).label(tl!("Fill selection")).enabled(fill).popup(PopupKind::Menu).show(ui);
        fill_picked = Menu::new(tl!("Fill selection").to_string()).opened_by(&menu, Trigger::Click).pick(ui, &fills).picked;
        if IconButton::new(IconId::new("adjustment_layer")).label(tl!("New adjustment layer")).show(ui).clicked() {
            picked = Some(ADJUSTMENTS_PANEL);
        }
        cx.more_menu(ui);
        if Button::new(tl!("Deselect")).enabled(deselect).show(ui).clicked() {
            picked = Some("select.deselect");
        }
        picked
    });
    app.ui.panels.task_bar = place;
    if shown.output.hide {
        app.ui.panels.context_task_bar = false;
        return true;
    }
    let r = shown.output.rect;
    app.ui.task_bar_shown = Some([r.min.x, r.min.y, r.max.x, r.max.y]);
    if let Some(contents) = fill_picked {
        let ctx = ui.ctx().clone();
        fill_with(app, &ctx, contents);
    }
    if let Some(id) = shown.inner.flatten() {
        let ctx = ui.ctx().clone();
        let params = if id == ADJUSTMENTS_PANEL { json!({"show": true}) } else { json!({}) };
        if let Err(e) = crate::menus::invoke(app, &ctx, id, params) {
            crate::notices::error(app, e);
        }
    }
    true
}

#[cfg(test)]
#[path = "../task_bar_selection_fill_tests.rs"]
mod task_bar_selection_fill_tests;
