//! The Layers panel's right-click menu entries in Photoshop's order. Items are command ids from the
//! menu catalog; the panel greys unavailable ones with the main menus' enablement and runs them as
//! menu invocations, so dialogs open like in the menu bar.

use photocraft_doc::text::TextShape;
use photocraft_doc::{ColorMode, LabelColor, Layer, LayerContent};

/// One entry: label, command id. `None` = separator.
pub type Entry = Option<(&'static str, &'static str)>;

/// English action key; each menu translates it using its existing display context.
pub(crate) fn mask_toggle_label(enabled: bool) -> &'static str {
    if enabled { "Disable Layer Mask" } else { "Enable Layer Mask" }
}

/// The command behind "Add Layer Mask" (the panel button and this menu). Like Photoshop, an active
/// selection becomes the mask; ⌥ inverts it (Hide Selection, or Hide All without a selection).
pub fn add_mask_command(has_selection: bool, alt: bool) -> &'static str {
    match (has_selection, alt) {
        (true, false) => "layer.layerMask.revealSelection",
        (true, true) => "layer.layerMask.hideSelection",
        (false, false) => "layer.layerMask.revealAll",
        (false, true) => "layer.layerMask.hideAll",
    }
}

/// What the Layers panel "Add a mask" button does for `layer` (#2075). Like Photoshop it never
/// replaces a mask: a layer without a layer mask gets one ([`add_mask_command`]); a layer that
/// already has one gets a vector mask instead (⌥: Hide All); a layer with both (or a shape layer,
/// whose path is already its vector mask, with a layer mask) gets nothing (`None`).
pub fn mask_button_command(layer: Option<&Layer>, has_selection: bool, alt: bool) -> Option<&'static str> {
    let l = layer?;
    if l.mask.is_none() {
        Some(add_mask_command(has_selection, alt))
    } else if l.vector_mask.is_none() && !matches!(l.content, LayerContent::Shape(_)) {
        Some(if alt { "layer.vectorMask.hideAll" } else { "layer.vectorMask.revealAll" })
    } else {
        None
    }
}

/// Commands that act on the active layer only and have no sensible meaning for a selection: Blending
/// Options (one dialog), Copy Layer Style (copy from which layer?) and the per-layer mask items.
/// With several layers selected they would hit whichever layer is active, not the one that was
/// right-clicked, so the menu greys them. Adding a mask, Paste/Clear Layer Style, Rasterize and
/// Export As (one file per layer, #3629) run on every selected layer instead.
pub fn single_layer_only(id: &str) -> bool {
    let adds_mask = matches!(id, "layer.layerMask.revealAll" | "layer.layerMask.hideAll" | "layer.layerMask.revealSelection" | "layer.layerMask.hideSelection");
    matches!(id, "layer.layerStyle.blendingOptions" | "layer.layerStyle.copyLayerStyle") || (id.starts_with("layer.layerMask.") && !adds_mask)
}

/// The untranslated label of a layer row that names one layer or several: Duplicate, Delete and
/// Rasterize act on every selected layer, so with several selected (`multi`) they read in the
/// plural, as in Photoshop. `None` for other commands. Shared by this menu and the canvas tools'
/// layer menu (#12358).
pub(crate) fn layer_count_label(command: &str, multi: bool) -> Option<&'static str> {
    let (one, several) = match command {
        "layer.duplicate" => ("Duplicate Layer…", "Duplicate Layers…"),
        "layer.delete" => ("Delete Layer", "Delete Layers"),
        "layer.rasterize.layer" => ("Rasterize Layer", "Rasterize Layers"),
        _ => return None,
    };
    Some(if multi { several } else { one })
}

/// The context menu entries for a layer's row: [`entries`], led on the Background's row
/// (`background`, [`photocraft_doc::Document::is_background`]) by Layer from Background… and a
/// separator, the Layer › New entry (#16764), except for Bitmap and Multichannel's short menus
/// (#18165). A multi-selection keeps the plain entries. The base of a clip group
/// (`clip_base`, [`photocraft_engine::layer_multi_cmds::merges_clipping_mask`]) reads Merge Clipping Mask in place of
/// Merge Down (#18481).
pub fn row_entries(l: &Layer, multi: bool, has_selection: bool, background: bool, clip_base: bool, mode: ColorMode) -> Vec<Entry> {
    // #18165 measured these single Background rows only; other rows and multi-selections
    // retain the ordinary menu, including the existing command routing.
    if short_background_menu(mode, background, multi) {
        let mut v = Vec::new();
        if mode == ColorMode::Bitmap {
            v.push(Some((tl!("Quick Export as PNG"), "layer.quickExportAsPng")));
            v.push(Some((tl!("Export As…"), "layer.exportAs")));
            v.push(None);
        }
        v.push(Some((tl!("Artboard from Layers…"), "layer.new.artboardFromLayers")));
        return v;
    }
    let mut v: Vec<Entry> = Vec::new();
    if background && !multi {
        v.push(Some((tl!("Layer from Background…"), "layer.new.layerFromBackground")));
        v.push(None);
    }
    v.extend(entries(l, multi, has_selection));
    if clip_base
        && !multi
        && let Some(merge) = v.iter_mut().flatten().find(|e| e.1 == "layer.mergeDown")
    {
        *merge = (tl!("Merge Clipping Mask"), "layer.mergeLayers");
    }
    v
}

/// The measured short row menu excludes the host's Rename and Label Color additions too.
pub(crate) fn short_background_menu(mode: ColorMode, background: bool, multi: bool) -> bool {
    background && !multi && matches!(mode, ColorMode::Bitmap | ColorMode::Multichannel)
}

/// Frame, artboard and video rows were not measured for the common entries (#18483); they keep today's menu.
fn keeps_today_common_menu(l: &Layer) -> bool {
    l.artboard().is_some() || l.frame.is_some() || l.video.is_some()
}

/// The context menu entries for a layer (Photoshop 2026 order, trimmed to the layer kind).
pub fn entries(l: &Layer, multi: bool, has_selection: bool) -> Vec<Entry> {
    // #18483: single rows (except frames, artboards and video) gain New Layer/Group, Collapse All
    // Groups, New Artboard, Lock/Hide and (on some kinds) Mask All Objects.
    let common = !multi && !keeps_today_common_menu(l);
    let mut v: Vec<Entry> = vec![Some((tl!("Blending Options…"), "layer.layerStyle.blendingOptions"))];
    v.push(None);
    if common {
        v.push(Some((tl!("New Layer…"), "layer.new.layer")));
        v.push(Some((tl!("New Group…"), "layer.new.group")));
    }
    for id in ["layer.duplicate", "layer.delete"] {
        if let Some(label) = layer_count_label(id, multi) {
            v.push(Some((tl!(label), id)));
        }
    }
    // Groups the clicked layer, or the whole selection when several layers are selected, after
    // Photoshop's New Group dialog.
    v.push(Some((tl!("Group from Layers…"), "layer.new.groupFromLayers")));
    v.push(None);
    v.push(Some((tl!("Quick Export as PNG"), "layer.quickExportAsPng")));
    v.push(Some((tl!("Export As…"), "layer.exportAs")));
    v.push(None);
    // A group's row leads the artboard block with New Artboard and Artboard from Group (#14566); the
    // right-click selected the row, so both act on the clicked group. Other measured single rows
    // get New Artboard… before Artboard from Layers… (#18483). Artboards, frames, video and a
    // multi-selection keep the block as it was.
    if !multi && l.is_group() && l.artboard().is_none() && l.frame.is_none() && l.video.is_none() {
        v.push(Some((tl!("New Artboard"), "layer.new.artboard")));
        v.push(Some((tl!("Artboard from Group"), "layer.new.artboardFromGroup")));
    } else if common && !l.is_group() {
        v.push(Some((tl!("New Artboard…"), "layer.new.artboard")));
    }
    v.push(Some((tl!("Artboard from Layers…"), "layer.new.artboardFromLayers")));
    // One frame entry, as in the reference (#17327): type and shape rows convert to a frame,
    // other rows make one from the layers.
    if !multi && matches!(l.content, LayerContent::Shape(_) | LayerContent::Text(_)) {
        // No dialog from the row, so no ellipsis; the catalogs have the "…" form only.
        v.push(Some((tl!("Convert to Frame…").trim_end_matches('…'), "layer.frame.convert")));
    } else {
        v.push(Some((tl!("Frame from Layers…"), "layer.new.frameFromLayers")));
    }
    v.push(None);
    v.push(Some((tl!("Convert to Smart Object"), "layer.smartObjects.convertToSmartObject")));
    if multi {
        // One item for the whole selection, whatever the clicked layer is: Rasterize acts on every
        // selected layer. Edit Contents and Convert to Layers work on one layer, so they are not
        // offered here.
        let id = "layer.rasterize.layer";
        if let Some(label) = layer_count_label(id, multi) {
            v.push(Some((label, id)));
        }
    } else {
        match &l.content {
            LayerContent::Text(_) => {}
            LayerContent::Shape(_) => v.push(Some(("Rasterize Layer", "layer.rasterize.shape"))),
            LayerContent::Smart(_) => {
                v.push(Some((tl!("Edit Contents"), "layer.smartObjects.editContents")));
                v.push(Some((tl!("Reset Transform"), "layer.smartObjects.resetTransform")));
                v.push(Some((tl!("Replace Contents…"), "layer.smartObjects.replaceContents")));
                v.push(Some((tl!("Relink to File…"), "layer.smartObjects.relinkToFile")));
                v.push(Some((tl!("Convert to Layers"), "layer.smartObjects.convertToLayers")));
                v.push(Some(("Rasterize Layer", "layer.rasterize.smartObject")));
            }
            LayerContent::Fill(_) => v.push(Some(("Rasterize Layer", "layer.rasterize.fillContent"))),
            _ => v.push(Some(("Rasterize Layer", "layer.rasterize.layer"))),
        }
    }
    // Photoshop offers it under Rasterize Layer for a layer with a style (it bakes the effects).
    if multi || (!matches!(l.content, LayerContent::Text(_)) && !l.effects.items.is_empty()) {
        v.push(Some(("Rasterize Layer Style", "layer.rasterize.layerStyle")));
    }
    // After the smart-object block on pixel, smart object, adjustment and Background rows (#18483).
    if common && matches!(l.content, LayerContent::Raster(_) | LayerContent::Smart(_) | LayerContent::Adjustment(_)) {
        v.push(Some((tl!("Mask All Objects"), "layer.maskAllObjects")));
    }
    v.push(None);
    // A selection has no single mask to toggle, apply or delete, so its menu offers Add Layer Mask only.
    if let Some(mask) = l.mask.as_ref().filter(|_| !multi) {
        v.push(Some((tl!(mask_toggle_label(mask.enabled)), "layer.layerMask.enabled")));
        v.push(Some((tl!("Apply Layer Mask"), "layer.layerMask.apply")));
        v.push(Some((tl!("Delete Layer Mask"), "layer.layerMask.delete")));
    } else {
        v.push(Some((tl!("Add Layer Mask"), add_mask_command(has_selection, false))));
    }
    v.push(Some((
        if l.clipped { tl!("Release Clipping Mask") } else { tl!("Create Clipping Mask") },
        if l.clipped { "layer.releaseClippingMask" } else { "layer.createClippingMask" },
    )));
    if !multi && let LayerContent::Text(text) = &l.content {
        v.push(None);
        match text.shape {
            TextShape::Point => v.push(Some(("Convert to Paragraph Text", "type.convertToParagraphText"))),
            TextShape::Box { .. } => v.push(Some(("Convert to Point Text", "type.convertToPointText"))),
            TextShape::Path { .. } | TextShape::Area { .. } => {}
        }
        v.push(Some(("Warp Text…", "type.warpText")));
        v.push(None);
        v.push(Some((tl!("Create Work Path"), "type.createWorkPath")));
        v.push(Some((tl!("Convert to Shape"), "type.convertToShape")));
        v.push(None);
        v.push(Some(("Rasterize Type", "layer.rasterize.type")));
        if !l.effects.items.is_empty() {
            v.push(Some(("Rasterize Layer Style", "layer.rasterize.layerStyle")));
        }
    }
    v.push(None);
    v.push(Some((tl!("Link Layers"), "layer.linkLayers")));
    v.push(Some((tl!("Select Linked Layers"), "layer.selectLinkedLayers")));
    v.push(None);
    v.push(Some((tl!("Copy Layer Style"), "layer.layerStyle.copyLayerStyle")));
    v.push(Some((tl!("Paste Layer Style"), "layer.layerStyle.pasteLayerStyle")));
    v.push(Some((tl!("Clear Layer Style"), "layer.layerStyle.clear")));
    v.push(None);
    if multi {
        v.push(Some((tl!("Merge Layers"), "layer.mergeLayers")));
    } else if matches!(l.content, LayerContent::Group(_)) {
        // Photoshop's Merge Group: a group merges itself, not into the layer below (#3832).
        v.push(Some((tl!("Merge Group"), "layer.mergeGroup")));
    } else {
        v.push(Some((tl!("Merge Down"), "layer.mergeDown")));
    }
    v.push(Some((tl!("Merge Visible"), "layer.mergeVisible")));
    v.push(Some((tl!("Flatten Image"), "layer.flattenImage")));
    // Lock / Hide with Rename Layer… between them in `layers_tree::row_menu` (#18483).
    if common {
        v.push(None);
        v.push(Some((tl!("Lock Layers…"), "layer.lockLayers")));
        v.push(Some((if l.visible { tl!("Hide Layers") } else { tl!("Show Layers") }, if l.visible { "layer.hideLayers" } else { "layer.showLayers" })));
    }
    v
}

/// The layer style menu of an effect row ("Effects" or one effect) under a layer (#2846), in
/// Photoshop's order. It acts on that layer, like Layer ▸ Layer Style.
pub fn effects_entries() -> Vec<Entry> {
    vec![
        Some((tl!("Blending Options…"), "layer.layerStyle.blendingOptions")),
        None,
        Some((tl!("Copy Layer Style"), "layer.layerStyle.copyLayerStyle")),
        Some((tl!("Paste Layer Style"), "layer.layerStyle.pasteLayerStyle")),
        Some((tl!("Clear Layer Style"), "layer.layerStyle.clear")),
        None,
        Some((tl!("Global Light…"), "layer.layerStyle.globalLight")),
        Some((tl!("Create Layer"), "layer.layerStyle.createLayer")),
        Some((tl!("Hide All Effects"), "layer.layerStyle.hideAllEffects")),
        Some((tl!("Scale Effects…"), "layer.layerStyle.scaleEffects")),
    ]
}

pub(crate) fn color_name(color: LabelColor) -> &'static str {
    crate::i18n::tr_ctx(crate::i18n::current(), "layerLabel", color.label())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "layer_menu_artboard_group_tests.rs"]
mod layer_menu_artboard_group_tests;

#[cfg(test)]
#[path = "layer_menu_frame_entry_tests.rs"]
mod layer_menu_frame_entry_tests;

#[cfg(test)]
#[path = "background_row_menu_tests.rs"]
mod background_row_menu_tests;

#[cfg(test)]
#[path = "background_row_menu_special_modes_tests.rs"]
mod background_row_menu_special_modes_tests;

#[cfg(test)]
#[path = "layers_row_menu_common_entries_tests.rs"]
mod layers_row_menu_common_entries_tests;
