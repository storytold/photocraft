//! The row of icon buttons that ends an adjustment layer's Properties (#18411): clip to the layer below, view the
//! previous state while held, reset, visibility and delete. The buttons run the commands the panel's switches and
//! Reset button ran before (`layer.setProps`, `layer.setAdjustment`, `layer.delete`). View previous state and Reset
//! are greyed until the layer changed while the panel showed it (Color Balance uses its current tone values);
//! holding View previous state shows the composite with
//! the layer's settings from when the panel started showing it, and records nothing. Vibrance's Reset is enabled
//! while one of its four values is not 0; it first returns to the settings the panel found, then to the defaults, and
//! its name and tooltip say which of the two the click does.

use std::sync::Arc;

use craft::behavior::IconId;
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Props as _, Show as _};
use photocraft_doc::{Adjustment, DocId, Document, LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;

/// Preview keys (`canvas::display_doc`) are `BASE` plus a hash of the revision and the layer.
const BASE: u64 = 1 << 38;

/// What the row keeps for the adjustment layer the panel shows; started anew when another layer, document or a pass
/// that showed no adjustment layer comes between, or the layer's adjustment changes kind.
pub(crate) struct PreviousState {
    doc: DocId,
    layer: LayerId,
    /// `PhotocraftApp::properties_hidden` when the record started.
    hidden: u64,
    /// The layer's settings when the panel started showing it.
    found: Adjustment,
    /// The document revision the settings were last compared at.
    seen: u64,
    /// Whether the settings changed since the record started or a Posterize or Threshold layer was reset.
    changed: bool,
    /// Posterize and Threshold: the settings to compare with after Reset. Holding View previous still uses `found`.
    reset_to: Option<Adjustment>,
    /// The frame View previous state was last held in; `None` while it is not held.
    held: Option<u64>,
    /// The document shown while held, with its key.
    shown: Option<(u64, Arc<Document>)>,
}

/// The settings layer `layer` of document `doc` had when the panel started showing it, while that record is current;
/// the Properties menu's Reset Photo Filters restores them (#25851).
pub(crate) fn found(app: &PhotocraftApp, doc: DocId, layer: LayerId) -> Option<&Adjustment> {
    app.adjust_previous.as_ref().filter(|p| p.doc == doc && p.layer == layer && p.hidden == app.properties_hidden).map(|p| &p.found)
}

/// Whether the panel's current `PreviousState` record for `id` has seen a change since it opened (or was reset).
/// `None` when the panel has not yet recorded a starting state for `id`.
pub(crate) fn changed(app: &PhotocraftApp, id: LayerId) -> Option<bool> {
    let st = app.session.active()?;
    let LayerContent::Adjustment(adj) = &st.doc.layer(id)?.content else { return None };
    let p = app
        .adjust_previous
        .as_ref()
        .filter(|p| p.doc == st.doc.id && p.layer == id && p.hidden == app.properties_hidden && same_kind(&p.found, adj))?;
    Some(p.changed || (p.seen != st.revision && p.reset_to.as_ref().unwrap_or(&p.found) != adj))
}

/// Resets a Gradient Map layer through `layer.setAdjustment` (`adjust_editors::layer_reset`),
/// merging into the open `"Modify Gradient Map Layer"` history state and clearing the previous-state
/// change mark so Reset greys again until the next edit.
pub(crate) fn reset_gradient_map(app: &mut PhotocraftApp, id: LayerId, adj: &Adjustment) -> Result<(), String> {
    let params = crate::adjust_editors::layer_reset(app, id, adj);
    let reset_result = app.run("layer.setAdjustment", params);
    app.live_adjust = None;
    if reset_result.is_ok() {
        if app.session.active().is_some_and(|s| s.doc.mode == photocraft_color::ColorMode::Rgb && s.doc.depth == photocraft_doc::SampleType::U8)
            && !app.session.tools.mask_targeted
        {
            app.adjust_previous = None;
        } else if let Some(st) = app.session.active()
            && let Some(LayerContent::Adjustment(now @ Adjustment::GradientMap { .. })) = st.doc.layer(id).map(|l| &l.content)
            && let Some(p) = app.adjust_previous.as_mut().filter(|p| p.doc == st.doc.id && p.layer == id && p.hidden == app.properties_hidden)
        {
            p.reset_to = Some(now.clone());
            p.seen = st.revision;
            p.changed = false;
        }
    }
    reset_result.map(drop)
}

/// After a successful Reset of a Posterize or Threshold layer from outside the row (the Properties menu): compares
/// later edits with the settings the layer has now, as the row's Reset to defaults does, and keeps `found` so View
/// previous state can still show the opening settings.
pub(crate) fn reset_done(app: &mut PhotocraftApp, doc: DocId, id: LayerId) {
    let now = app.session.active().filter(|s| s.doc.id == doc).and_then(|s| s.doc.layer(id)).and_then(|l| match &l.content {
        LayerContent::Adjustment(now @ (Adjustment::Posterize { .. } | Adjustment::Threshold { .. })) => Some(now.clone()),
        _ => None,
    });
    if let Some(now) = now
        && let Some(p) = app.adjust_previous.as_mut().filter(|p| p.doc == doc && p.layer == id && p.hidden == app.properties_hidden)
    {
        p.reset_to = Some(now);
        p.changed = false;
    }
}

/// Whether `a` and `b` are one kind of adjustment: `layer.replaceAdjustment` changes a layer's kind and keeps its id.
fn same_kind(a: &Adjustment, b: &Adjustment) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// Follows the layer the panel shows and remembers the first change from its starting settings.
fn follow(app: &mut PhotocraftApp, id: LayerId) -> bool {
    let hidden = app.properties_hidden;
    let Some(st) = app.session.active() else { return false };
    let (doc, revision) = (st.doc.id, st.revision);
    let Some(LayerContent::Adjustment(adj)) = st.doc.layer(id).map(|l| &l.content) else { return false };
    match app.adjust_previous.as_mut().filter(|p| p.doc == doc && p.layer == id && p.hidden == hidden && same_kind(&p.found, adj)) {
        Some(p) => {
            if p.seen != revision {
                p.seen = revision;
                p.changed |= p.reset_to.as_ref().unwrap_or(&p.found) != adj;
            }
            p.changed
        }
        None => {
            let found = adj.clone();
            app.adjust_previous =
                Some(PreviousState { doc, layer: id, hidden, found, seen: revision, changed: false, reset_to: None, held: None, shown: None });
            false
        }
    }
}

/// Whether `adj` is a Vibrance with one of its four values set.
fn vibrance_set(adj: &Adjustment) -> bool {
    matches!(adj, Adjustment::Vibrance { vibrance, saturation, temperature, tint, .. }
        if [vibrance, saturation, temperature, tint].into_iter().any(|&v| v != 0.0))
}

/// The settings the first Reset of a Vibrance layer returns to (#28971): those the panel found, while the layer
/// differs from them and one of their values is set and all four are finite, while the layer still is a Vibrance (a layer replaced by another
/// kind keeps its id and the record) with one of its own values set, so that Reset is enabled. `None` for every other
/// Reset, which goes to the defaults.
pub(crate) fn vibrance_found<'a>(app: &'a PhotocraftApp, id: LayerId, adj: &Adjustment) -> Option<&'a Adjustment> {
    if !vibrance_set(adj) {
        return None;
    }
    let doc = app.session.active()?.doc.id;
    let p = app.adjust_previous.as_ref().filter(|p| p.doc == doc && p.layer == id && p.hidden == app.properties_hidden)?;
    (p.found != *adj && vibrance_set(&p.found) && vibrance_finite(&p.found)).then_some(&p.found)
}

/// Whether `adj` is a Vibrance whose four values are all finite. A damaged file can hold NaN, which `to_params` sends
/// as `null`, so the command would keep the layer's value instead of setting it.
fn vibrance_finite(adj: &Adjustment) -> bool {
    matches!(adj, Adjustment::Vibrance { vibrance, saturation, temperature, tint, .. }
        if [vibrance, saturation, temperature, tint].into_iter().all(|v| v.is_finite()))
}

/// The row under the layer's controls.
pub(crate) fn row(app: &mut PhotocraftApp, ui: &mut egui::Ui, id: LayerId, adj: &Adjustment) {
    let changed = follow(app, id);
    let enabled = match adj {
        Adjustment::ColorBalance { shadows, midtones, highlights, .. } => shadows.iter().chain(midtones).chain(highlights).any(|&v| v != 0.0),
        _ => changed,
    };
    let reset_enabled = match adj {
        Adjustment::Vibrance { .. } => vibrance_set(adj),
        _ => enabled,
    };
    let Some((clipped, visible)) = app.session.active().and_then(|s| s.doc.layer(id).map(|l| (l.clipped, l.visible))) else { return };
    let reset = ui.horizontal(|ui| {
        let clip_tip = if clipped {
            tl!("Changes only the layer below. Click to change all layers below.")
        } else {
            tl!("Changes all layers below. Click to change only the layer below.")
        };
        let clip = IconButton::new(IconId::new("clip_below")).label(tl!("Clip to layer below")).tooltip(clip_tip).selected(clipped).show(ui);
        if clip.clicked() {
            let _ = app.run("layer.setProps", json!({"layer": id.0, "clipped": !clipped}));
        }

        let previous = IconButton::new(IconId::new("undo_2"))
            .label(tl!("View previous state"))
            .tooltip(tl!("Hold to see the image without this layer's latest changes."))
            .enabled(enabled)
            .show(ui);
        // Held by the pointer, or by Space while the button has the keyboard focus.
        let by_key = previous.response.has_focus() && ui.input(|i| i.key_down(egui::Key::Space));
        hold(app, enabled && (previous.held || by_key));

        // The first click of a Vibrance layer edited since the panel opened it returns to the opened settings.
        let to_opened = vibrance_found(app, id, adj).is_some();
        let reset_tip = if to_opened {
            tl!("Return this adjustment to its settings from when the panel opened the layer. The next click returns it to its default settings.")
        } else {
            tl!("Return this adjustment to its default settings.")
        };
        // The accessible name says what this click does, as the tooltip does.
        let reset_name = if to_opened { tl!("Reset to opened settings") } else { tl!("Reset to defaults") };
        let reset = IconButton::new(IconId::new("reset")).label(reset_name).tooltip(reset_tip).enabled(reset_enabled).show(ui);

        let eye = IconId::new(if visible { "eye" } else { "eye_off" });
        let visibility = IconButton::new(eye).label(tl!("Layer visibility")).tooltip(tl!("Show or hide this adjustment layer.")).selected(visible).show(ui);
        if visibility.clicked() {
            let _ = app.run("layer.setProps", json!({"layer": id.0, "visible": !visible}));
        }

        let delete = IconButton::new(IconId::new("trash")).label(tl!("Delete layer")).tooltip(tl!("Delete this adjustment layer.")).show(ui);
        if delete.clicked() {
            // Asks first, as the Layers panel's trash button does, unless the user turned that off.
            let _ = app.run("layer.delete", json!({"layer": id.0, "__trash": true}));
        }
        reset.clicked()
    });
    // Outside the row: Black & White keeps its Custom mark under the panel's id.
    if reset.inner {
        if matches!(adj, Adjustment::GradientMap { .. }) {
            let _ = reset_gradient_map(app, id, adj);
            return;
        }
        // Reset through the layer's adjustment command.
        let params = crate::adjust_editors::layer_reset(app, id, adj);
        let reset_result = app.run("layer.setAdjustment", params);
        app.live_adjust = None;
        if matches!(adj, Adjustment::BlackWhite { .. }) {
            crate::adjust_editors::black_white_presets::clear_custom(ui);
        }
        if reset_result.is_ok()
            && let Some(layer) = app.session.active().and_then(|s| s.doc.layer(id))
            && let LayerContent::Adjustment(now @ (Adjustment::Posterize { .. } | Adjustment::Threshold { .. })) = &layer.content
            && let Some(p) = app.adjust_previous.as_mut()
        {
            p.reset_to = Some(now.clone());
            p.changed = false;
        }
    }
}

/// What the canvas shows of View previous state (`region_versions::canvas`): the layer whose previous state is held,
/// `None` while it is not held, also once its row is no longer drawn.
pub(crate) fn canvas_key(app: &PhotocraftApp) -> Option<u64> {
    app.adjust_previous.as_ref().filter(|p| p.held.is_some_and(|f| f + 1 >= app.frame)).map(|p| p.layer.0)
}

/// Starts or ends showing the previous state.
fn hold(app: &mut PhotocraftApp, held: bool) {
    let frame = app.frame;
    if let Some(p) = app.adjust_previous.as_mut() {
        p.held = held.then_some(frame);
        if !held {
            p.shown = None;
        }
    }
}

/// The document to show while View previous state is held in document `idx` (`canvas::display_doc`): the layer with
/// the settings the panel found. A row no longer drawn shows nothing.
pub(crate) fn display_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    let frame = app.frame;
    let st = app.session.documents().get(idx)?;
    let p = app.adjust_previous.as_mut().filter(|p| p.doc == st.doc.id)?;
    // A hold whose row is no longer drawn ends here, with the document it kept.
    if p.held.is_some_and(|f| f + 1 < frame) {
        (p.held, p.shown) = (None, None);
    }
    p.held?;
    let key = preview_key(st.revision, p.layer);
    if let Some((k, shown)) = &p.shown
        && *k == key
    {
        return Some((shown.clone(), key));
    }
    let mut doc = (*st.doc).clone();
    match doc.layer_mut(p.layer).map(|l| &mut l.content) {
        Some(LayerContent::Adjustment(adj)) if *adj != p.found && same_kind(adj, &p.found) => *adj = p.found.clone(),
        _ => return None,
    }
    // Duotone documents display through their inks.
    let doc = Arc::new(photocraft_engine::mode_cmds::display_document(&doc).unwrap_or(doc));
    p.shown = Some((key, doc.clone()));
    Some((doc, key))
}

fn preview_key(revision: u64, layer: LayerId) -> u64 {
    let h = revision.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_mul(0x100_0000_01b3) ^ layer.0;
    (h & (BASE - 1)) | BASE
}

#[cfg(test)]
#[path = "threshold_layer_reset_buttons_tests.rs"]
mod threshold_layer_reset_buttons_tests;

#[cfg(test)]
#[path = "adjustment_vibrance_reset_steps_tests.rs"]
mod adjustment_vibrance_reset_steps_tests;

#[cfg(test)]
#[path = "posterize_layer_reset_buttons_tests.rs"]
mod posterize_layer_reset_buttons_tests;
