//! The row of icon buttons that ends an adjustment layer's Properties (#18411): clip to the layer below, view the
//! previous state while held, reset, visibility and delete. The buttons run the commands the panel's switches and
//! Reset button ran before (`layer.setProps`, `layer.setAdjustment`, `layer.delete`). View previous state and Reset
//! are greyed until the layer changed while the panel showed it (Color Balance uses its current tone values);
//! holding View previous state shows the composite with
//! the layer's settings from when the panel started showing it, and records nothing.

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

/// The row under the layer's controls.
pub(crate) fn row(app: &mut PhotocraftApp, ui: &mut egui::Ui, id: LayerId, adj: &Adjustment) {
    let changed = follow(app, id);
    let enabled = match adj {
        Adjustment::ColorBalance { shadows, midtones, highlights, .. } => shadows.iter().chain(midtones).chain(highlights).any(|&v| v != 0.0),
        _ => changed,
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

        let reset = IconButton::new(IconId::new("reset"))
            .label(tl!("Reset to defaults"))
            .tooltip(tl!("Return this adjustment to its default settings."))
            .enabled(enabled)
            .show(ui);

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
        // Reset through the layer's adjustment command.
        let params = crate::adjust_editors::layer_reset(app, id, adj);
        let reset_result = app.run("layer.setAdjustment", params);
        app.live_adjust = None;
        if reset_result.is_ok()
            && matches!(adj, Adjustment::GradientMap { .. })
            && app.session.active().is_some_and(|s| s.doc.mode == photocraft_color::ColorMode::Rgb && s.doc.depth == photocraft_doc::SampleType::U8)
            && !app.session.tools.mask_targeted
        {
            app.adjust_previous = None;
        }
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
#[path = "posterize_layer_reset_buttons_tests.rs"]
mod posterize_layer_reset_buttons_tests;
