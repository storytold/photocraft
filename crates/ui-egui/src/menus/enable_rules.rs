//! Photoshop menu enablement the engine's per-command checks don't express: the Background layer
//! (no styles, masks, clipping, arranging, grouping, transforms without a selection), layer-kind
//! specific items (Rasterize ›, Combine Shapes ›), single-layer documents (Merge Visible,
//! Flatten Image, Load Selection without a saved selection), and filters on a locked layer.
//! Applied on top of `menus::is_enabled`, so menus, shortcuts and the Layers context menu grey the
//! same items Photoshop greys.

use photocraft_doc::{ColorMode, Document, Fill, Layer, LayerContent, LayerId, SampleType};

/// Filter items Photoshop greys while the layer's pixels are locked (measured in Photoshop
/// 28.0.0). Lock All and Lock Image Pixels grey every filter but Render's Flame, Picture Frame and
/// Tree, which keep their state; Lock Image Pixels also keeps Convert for Smart Filters. On a smart
/// object (which has no pixel lock) Lock All greys them all. Lighting Effects was not
/// measured by itself and follows the other filters. A lock held by a group, a targeted mask, channel
/// or Quick Mask, and type, shape or fill layers were not measured, so they keep their state; the
/// engine still refuses an edit of locked pixels.
pub(crate) fn locked_layer_blocks(id: &str, l: &Layer, target: &serde_json::Value) -> bool {
    if !id.starts_with("filter.") || !edits_pixels(target) {
        return false;
    }
    let drawing = is_locked_drawing(id);
    match l.content {
        LayerContent::Raster(_) if l.locks.all => !drawing,
        LayerContent::Raster(_) if l.locks.pixels => !drawing && id != "filter.convertForSmartFilters",
        LayerContent::Smart(_) => l.locks.all,
        _ => false,
    }
}

/// The paint target is the layer's own pixels (or a set of its colour channels), not a mask,
/// alpha channel or Quick Mask.
fn edits_pixels(target: &serde_json::Value) -> bool {
    target == "pixels" || target.as_object().is_some_and(|o| !o.contains_key("channel"))
}

/// Render's Flame, Picture Frame and Tree stay live on a locked pixel layer, but explain the lock
/// in an alert instead of opening their dialog.
fn is_locked_drawing(id: &str) -> bool {
    matches!(id, "filter.render.flame" | "filter.render.pictureFrame" | "filter.render.tree")
}

/// Tree and Picture Frame are greyed on a smart object (#32299, #31617). A targeted layer mask keeps its
/// previous state. Keep this separate from [`locked_layer_blocks`] so a shortcut does not report a lock.
fn smart_object_blocks_drawing(app: &crate::PhotocraftApp, id: &str) -> bool {
    if !matches!(id, "filter.render.tree" | photocraft_engine::render_cmds::PICTURE_FRAME) || crate::canvas::paint_target(app) == "mask" {
        return false;
    }
    let Some(st) = app.session.active() else { return false };
    st.active_layer.and_then(|a| st.doc.layer(a)).is_some_and(|l| matches!(l.content, LayerContent::Smart(_)))
}

/// Flame, Picture Frame and Tree are greyed on a group, as the rest of the Render submenu is (#30208). Only the menu
/// state: the commands draw on a new layer there, so scripts and `newLayer: true` still run. An artboard, and a targeted
/// mask, alpha channel or Quick Mask, were not measured and keep their state.
fn group_blocks_drawing(id: &str, l: &Layer, target: &serde_json::Value) -> bool {
    is_locked_drawing(id) && matches!(l.content, LayerContent::Group(_)) && l.artboard().is_none() && edits_pixels(target)
}

/// The alert `id` answers with instead of opening its dialog on the active layer: Flame, Picture
/// Frame or Tree on a pixel layer with Lock All or Lock Image Pixels.
pub(crate) fn locked_dialog_refusal(app: &crate::PhotocraftApp, id: &str) -> Option<String> {
    if !is_locked_drawing(id) {
        return None;
    }
    let st = app.session.active()?;
    let l = st.active_layer.and_then(|a| st.doc.layer(a))?;
    if !(matches!(l.content, LayerContent::Raster(_)) && (l.locks.all || l.locks.pixels) && edits_pixels(&crate::canvas::paint_target(app))) {
        return None;
    }
    let message = match id {
        "filter.render.flame" => tl!("Flame can't draw on this layer because the layer is locked."),
        "filter.render.pictureFrame" => tl!("Picture Frame can't draw on this layer because the layer is locked."),
        _ => tl!("Tree can't draw on this layer because the layer is locked."),
    };
    Some(message.to_owned())
}

/// Rows the marquee and lasso selection menus grey for the state of the active layer, on top of
/// `menus::is_enabled` (#19571, measured with a rectangular selection over a pixel layer):
/// - no layer selected: Select and Mask, Layer Via Copy and every row below;
/// - several layers selected with a type layer among them: Select and Mask, Layer Via Cut, Fill,
///   Stroke, Content-Aware Fill, Delete and Fill Selection and the filters;
/// - a type layer or smart object: Free Transform;
/// - a single shape layer that is shown (it and its groups visible) and unlocked (no lock of its own
///   or of a group), in an RGB 8 bit document, with the Rectangular Marquee or Lasso: Free Transform
///   (#27744);
/// - a hidden pixel layer: Select and Mask, Free Transform, Fill, Stroke, Content-Aware Fill and the
///   filters;
/// - a pixel layer with its own Lock All or lock pixels: Free Transform (the filters already grey
///   through [`locked_layer_blocks`]);
/// - a targeted layer mask: Layer Via Cut and Delete and Fill Selection.
///
/// The hidden, locked and kind rules apply while the layer's own pixels are the target. States not
/// measured keep their state: several pixel or shape layers, a hidden or locked shape layer (also
/// through a group), a shape layer in another colour mode or bit depth, a lock or visibility held by
/// a group for other layer kinds, a shape layer in the menus of the other marquee and lasso tools,
/// hidden type, smart or adjustment layers, and the menu bar.
pub(crate) fn selection_menu_layer_blocks(app: &crate::PhotocraftApp, tool: crate::state::Tool, id: &str) -> bool {
    const ROWS: [&str; 8] = [
        "select.selectAndMask",
        "layer.new.layerViaCopy",
        "layer.new.layerViaCut",
        "edit.freeTransform",
        "edit.fill",
        "edit.stroke",
        "edit.contentAwareFill",
        "edit.deleteAndFillSelection",
    ];
    let filter = id.starts_with("filter.");
    if !filter && !ROWS.contains(&id) {
        return false;
    }
    let Some(st) = app.session.active() else { return false };
    let Some(layer) = st.active_layer.and_then(|a| st.doc.layer(a)) else { return true };
    let selected = st.selected_layers();
    if selected.len() > 1 && selected.iter().any(|l| st.doc.layer(*l).is_some_and(|l| matches!(l.content, LayerContent::Text(_)))) {
        return filter || !matches!(id, "layer.new.layerViaCopy" | "edit.freeTransform");
    }
    let target = crate::canvas::paint_target(app);
    if target == "mask" {
        return matches!(id, "layer.new.layerViaCut" | "edit.deleteAndFillSelection");
    }
    if target != "pixels" {
        return false;
    }
    match &layer.content {
        LayerContent::Text(_) | LayerContent::Smart(_) => id == "edit.freeTransform",
        LayerContent::Raster(_) if !layer.visible => {
            filter || matches!(id, "select.selectAndMask" | "edit.freeTransform" | "edit.fill" | "edit.stroke" | "edit.contentAwareFill")
        }
        LayerContent::Raster(_) => (layer.locks.all || layer.locks.pixels) && id == "edit.freeTransform",
        LayerContent::Shape(_) => {
            matches!(tool, crate::state::Tool::RectMarquee | crate::state::Tool::Lasso)
                && id == "edit.freeTransform"
                && selected.len() == 1
                && st.doc.mode == ColorMode::Rgb
                && st.doc.depth == SampleType::U8
                && st.doc.path_of(layer.id).is_some_and(|p| st.doc.shown_at(&p))
                && st.doc.effective_locks(layer.id) == Default::default()
        }
        _ => false,
    }
}

/// The Layer Mask entries that work on the Background: they turn it into "Layer 0" with the mask (#30511). The engine
/// greys the two selection entries without a selection. Not in the modes without layers, with Lock All (the command
/// refuses) or in Quick Mask (not measured).
fn adds_mask_to_background(doc: &Document, background: &Layer, id: &str) -> bool {
    matches!(id, "layer.layerMask.revealAll" | "layer.layerMask.hideAll" | "layer.layerMask.revealSelection" | "layer.layerMask.hideSelection")
        && !matches!(doc.mode, ColorMode::Bitmap | ColorMode::Indexed | ColorMode::Multichannel)
        && !doc.effective_locks(background.id).all
        && doc.quick_mask.is_none()
}

/// Commands Photoshop greys while the Background layer is the active layer. [`adds_vector_mask_to_background`] has the
/// exception for two of the Vector Mask entries.
fn background_blocks(doc: &Document, background: &Layer, id: &str) -> bool {
    if id == "layer.maskAllObjects" {
        return doc.mode != ColorMode::Rgb;
    }
    if id.starts_with("layer.layerMask.") {
        return !adds_mask_to_background(doc, background, id);
    }
    let has_selection = doc.selection.is_some();
    let prefixes = ["layer.vectorMask.", "layer.arrange.", "layer.matting."];
    if prefixes.iter().any(|p| id.starts_with(p)) {
        return true;
    }
    if id.starts_with("layer.layerStyle.") {
        // Global Light and Hide / Show All Effects are document-wide (the engine greys Global Light when the
        // Background is the only layer, #14681).
        return !matches!(
            id,
            "layer.layerStyle.globalLight" | "layer.layerStyle.hideAllEffects" | "layer.layerStyle.showAllEffects" | "layer.layerStyle.copyLayerStyle"
        );
    }
    // Transforms and Content-Aware Scale need a selection on the Background (they then move the
    // selected pixels).
    if !has_selection && (matches!(id, "edit.freeTransform" | "edit.contentAwareScale") || (id.starts_with("edit.transform.") && id != "edit.transform.again"))
    {
        return true;
    }
    // So does Puppet Warp, which an Indexed Color Background never takes (#29674). Bitmap and Multichannel were not
    // measured and stay greyed.
    if id == "edit.puppetWarp" {
        return !has_selection || matches!(doc.mode, ColorMode::Indexed | ColorMode::Bitmap | ColorMode::Multichannel);
    }
    matches!(
        id,
        "layer.createClippingMask"
            | "layer.releaseClippingMask"
            | "layer.mergeDown"
            // The Background can't go into a group (#12866, measured on the canvas menu).
            | "layer.new.groupFromLayers"
            | "edit.perspectiveWarp"
    )
}

/// Layer › Vector Mask has nothing for a shape layer, whose path is its vector mask, nor for a solid colour fill layer
/// with a vector mask, which counts as one (#30656). Gradient and Pattern fills were not measured and keep their state.
fn shape_to_vector_mask_menu(l: &Layer) -> bool {
    match l.content {
        LayerContent::Shape(_) => true,
        LayerContent::Fill(Fill::Solid(_)) => l.vector_mask.is_some(),
        _ => false,
    }
}

/// The Vector Mask entries that work on the Background: they turn it into "Layer 0" with the mask (#30651). Not in Bitmap
/// and Indexed Color, which hold only a Background, with Lock All (the command refuses), or in Multichannel and Quick
/// Mask (not measured).
fn adds_vector_mask_to_background(doc: &Document, layer: &Layer, id: &str) -> bool {
    matches!(id, "layer.vectorMask.revealAll" | "layer.vectorMask.hideAll")
        && doc.is_background(layer.id)
        && layer.vector_mask.is_none()
        && !matches!(doc.mode, ColorMode::Bitmap | ColorMode::Indexed | ColorMode::Multichannel)
        && !doc.effective_locks(layer.id).all
        && doc.quick_mask.is_none()
}

/// Commands that only apply to some layer kinds.
fn kind_blocks(id: &str, l: &Layer) -> bool {
    if id.starts_with("layer.vectorMask.") && shape_to_vector_mask_menu(l) {
        return true;
    }
    let c = &l.content;
    match id {
        "layer.rasterize.type" | "layer.rasterize.rasterizeType" => !matches!(c, LayerContent::Text(_)),
        "layer.rasterize.shape" | "layer.rasterize.rasterizeShape" => !matches!(c, LayerContent::Shape(_)),
        "layer.rasterize.fillContent" => !matches!(c, LayerContent::Fill(_)),
        "layer.rasterize.smartObject" => !matches!(c, LayerContent::Smart(_)),
        // Vector Mask › Enable and Link are greyed with their labels (`items::name_vector_mask_rows`), Delete here (#30654).
        "layer.rasterize.vectorMask" | "layer.vectorMask.delete" => l.vector_mask.is_none(),
        // What the command converts: type, shape, fill, Smart Object and generative layers, and
        // vector masks ("all vector data"). Effects stay live: Rasterize › Layer Style bakes them.
        "layer.rasterize.layer" => {
            l.vector_mask.is_none()
                && l.generative.is_none()
                && !matches!(c, LayerContent::Text(_) | LayerContent::Shape(_) | LayerContent::Fill(_) | LayerContent::Smart(_))
        }
        "layer.rasterize.layerStyle" => !photocraft_engine::rasterize_style_cmds::can_bake(l),
        // Clear restores blending only on non-group layers. A group's
        // default Pass Through mode is not a style by itself.
        "layer.layerStyle.copyLayerStyle" | "layer.layerStyle.clear" => {
            l.effects.items.is_empty()
                && (l.is_group()
                    || (l.blend == photocraft_color::BlendMode::Normal
                        && l.opacity == 1.0
                        && l.fill_opacity == 1.0
                        && l.advanced.is_default()
                        && l.blend_if.is_default()
                        && l.excluded_channels == 0))
        }
        // The menu adds a vector mask only where there is none; it never replaces one (#30650).
        "layer.vectorMask.revealAll" | "layer.vectorMask.hideAll" | "layer.vectorMask.currentPath" | "layer.vectorMask.add" | "layer.vectorMask.fromPath" => {
            l.vector_mask.is_some()
        }
        // The four Combine Shapes operations are judged on the whole selection in [`disabled`] (#18450); Merge Shape
        // Components acts on one shape layer's own components, so the active layer decides it.
        _ => id == "layer.combineShapes.mergeShapeComponents" && !matches!(c, LayerContent::Shape(_)),
    }
}

/// Commands that cannot work on a mask, which the reference greys while the document is in Quick Mask: the Select
/// menu's image-based selections (#17794), and the colour, layer and whole-image commands of Image, Edit and
/// Layer (#31697).
fn quick_mask_blocks(doc: &Document, id: &str) -> bool {
    doc.quick_mask.is_some()
        && (["image.mode.", "layer.matting."].iter().any(|prefix| id.starts_with(prefix))
            || matches!(
                id,
                "select.colorRange"
                    | "select.focusArea"
                    | "select.subject"
                    | "select.sky"
                    | "image.autoColor"
                    | "image.applyImage"
                    | "image.calculations"
                    | "image.adjustments.exposure"
                    | "image.adjustments.vibrance"
                    | "image.adjustments.hueSaturation"
                    | "image.adjustments.colorBalance"
                    | "image.adjustments.blackWhite"
                    | "image.adjustments.photoFilter"
                    | "image.adjustments.channelMixer"
                    | "image.adjustments.colorLookup"
                    | "image.adjustments.gradientMap"
                    | "image.adjustments.selectiveColor"
                    | "image.adjustments.desaturate"
                    | "image.adjustments.matchColor"
                    | "edit.copyMerged"
                    | "edit.stroke"
                    | "edit.contentAwareScale"
                    | "edit.puppetWarp"
                    | "edit.perspectiveWarp"
                    | "layer.createClippingMask"
                    | "layer.mergeDown"
                    | "layer.mergeGroup"
                    | "layer.mergeLayers"
            ))
}

/// A document whose layers are only pixel layers, groups and adjustment layers without a vector mask, layer style,
/// video or generative data. Layer styles, video and generative layers were not measured, so they keep All Layers
/// enabled; so do filter layers.
fn nothing_to_rasterize(doc: &Document) -> bool {
    doc.walk().iter().all(|(_, _, l)| {
        matches!(l.content, LayerContent::Raster(_) | LayerContent::Group(_) | LayerContent::Adjustment(_))
            && l.vector_mask.is_none()
            && l.effects.items.is_empty()
            && l.video.is_none()
            && l.generative.is_none()
    })
}

/// Is `id` greyed in Photoshop for this document state, regardless of the engine's own check?
pub fn disabled_for(doc: &Document, active: Option<&Layer>, id: &str) -> bool {
    let only_background = doc.layers.len() == 1 && doc.layers.first().is_some_and(|b| crate::doc_props_ui::is_background(doc, b));
    if only_background && matches!(id, "layer.mergeVisible" | "layer.flattenImage" | "layer.mergeLayers" | "layer.rasterize.allLayers") {
        return true;
    }
    // Nothing in the document for All Layers to rasterize, in any group, whichever layer is selected (#30595).
    if id == "layer.rasterize.allLayers" && nothing_to_rasterize(doc) {
        return true;
    }
    // Hiding a lone Background would leave nothing to show (#30569). One that is hidden already can still be shown.
    if only_background && id == "layer.hideLayers" && doc.layers.iter().all(|l| l.visible) {
        return true;
    }
    // A lone Background has no transparency or mask to load: Load Selection waits for a saved
    // selection or Quick Mask (#13293). The command itself still loads the colour channels, as a
    // Ctrl-click on a channel does.
    if only_background && id == "select.loadSelection" && doc.channels.is_empty() && doc.quick_mask.is_none() {
        return true;
    }
    if id == "layer.delete.hiddenLayers" && doc.walk().iter().all(|(_, _, l)| l.visible) {
        return true;
    }
    if active.is_some_and(|l| adds_vector_mask_to_background(doc, l, id)) {
        return false;
    }
    if quick_mask_blocks(doc, id) {
        return true;
    }
    // Multichannel greys the selections that read a composite image; Color Range stays (#28417). Only the menu state:
    // the commands still run from a script or an action.
    if doc.mode == ColorMode::Multichannel && matches!(id, "select.focusArea" | "select.subject" | "select.sky" | "select.selectAndMask") {
        return true;
    }
    let Some(l) = active else { return false };
    if crate::doc_props_ui::is_background(doc, l) && background_blocks(doc, l, id) {
        return true;
    }
    kind_blocks(id, l)
}

/// How a command that acts on the whole layer selection decides it is available.
#[derive(Clone, Copy)]
enum Targets {
    /// Some selected layer can take it.
    Any,
    /// Some selected layer other than the lowest can (Create Clipping Mask clips every selected layer
    /// but the lowest, which becomes the base).
    AllButLowest,
    /// Some selected layer without a layer mask can take one. The command skips the Background among several layers.
    WithoutMask,
}

/// The commands that run on every selected layer, and so are judged by the selection and not by
/// the active layer (the same selection used to grey or enable them depending on which of its
/// layers happened to be active).
fn selection_targets(id: &str) -> Option<Targets> {
    Some(match id {
        "layer.rasterize.layer"
        | "layer.rasterize.layerStyle"
        | "layer.rasterize.type"
        | "layer.rasterize.shape"
        | "layer.rasterize.fillContent"
        | "layer.rasterize.smartObject" => Targets::Any,
        "layer.releaseClippingMask" | "layer.layerStyle.pasteLayerStyle" | "layer.layerStyle.clear" => Targets::Any,
        "layer.createClippingMask" => Targets::AllButLowest,
        "layer.layerMask.revealAll" | "layer.layerMask.hideAll" | "layer.layerMask.revealSelection" | "layer.layerMask.hideSelection" => Targets::WithoutMask,
        _ => return None,
    })
}

/// [`disabled_for`] with the layer selection in mind: with several layers selected, a command that
/// runs on all of them is greyed only when none of them can take it (the active layer alone must
/// not decide). Everything else, and a single selected layer, is judged by the active layer.
pub fn disabled_for_selection(doc: &Document, selected: &[LayerId], active: Option<&Layer>, id: &str) -> bool {
    // A type layer and a shape layer selected together grey Rasterize › Shape, whichever is active (#30596). Every other
    // mix isn't measured and follows the rule below.
    if id == "layer.rasterize.shape"
        && let [a, b] = selected
        && let (Some(a), Some(b)) = (doc.layer(*a), doc.layer(*b))
        && matches!((&a.content, &b.content), (LayerContent::Text(_), LayerContent::Shape(_)) | (LayerContent::Shape(_), LayerContent::Text(_)))
    {
        return true;
    }
    // The reference application refuses Group from Layers whenever the Background is among the
    // selected layers, not only when it is the active one.
    if id == "layer.new.groupFromLayers" && selected.iter().filter_map(|l| doc.layer(*l)).any(|l| crate::doc_props_ui::is_background(doc, l)) {
        return true;
    }
    let Some(rule) = selection_targets(id).filter(|_| selected.len() > 1) else {
        return disabled_for(doc, active, id) || active.is_some_and(|l| would_replace_mask(id, l));
    };
    let layers = selected.iter().filter_map(|l| doc.layer(*l));
    let can = |l: &Layer| !disabled_for(doc, Some(l), id) && (!matches!(rule, Targets::WithoutMask) || (l.mask.is_none() && !doc.is_background(l.id)));
    let any = match rule {
        Targets::AllButLowest => layers.skip(1).any(&can),
        Targets::Any | Targets::WithoutMask => layers.into_iter().any(can),
    };
    !any
}

/// The Layer Mask menu adds a mask only to a layer without one (#30510).
fn would_replace_mask(id: &str, layer: &Layer) -> bool {
    layer.mask.is_some()
        && matches!(
            id,
            "layer.layerMask.revealAll"
                | "layer.layerMask.hideAll"
                | "layer.layerMask.revealSelection"
                | "layer.layerMask.hideSelection"
                | "layer.layerMask.fromTransparency"
        )
}

/// Layer › Vector Mask works on one layer, and Lock All leaves only the toggles of a mask that is there (#30653). The
/// other locks grey nothing. A lock held by the layer's group was not measured, so only the layer's own counts.
fn vector_mask_menu_blocks(selected: &[LayerId], active: Option<&Layer>, id: &str) -> bool {
    id.starts_with("layer.vectorMask.")
        && (selected.len() > 1
            || active.is_some_and(|l| l.locks.all && (l.vector_mask.is_none() || !matches!(id, "layer.vectorMask.enabled" | "layer.vectorMask.linked"))))
}

/// Whether Layer › Layer Mask is greyed as a whole: with no layer selected, with several, and on a layer with a Lock All
/// of its own (#30512). A Lock All held by a group was not measured, so it keeps its state. Only the menu greys: scripts,
/// actions, shortcuts and the Layers panel go by [`crate::menus::can_run`], and still add a mask to every selected layer.
pub(crate) fn layer_mask_menu_blocks(app: &crate::PhotocraftApp, id: &str) -> bool {
    id.starts_with("layer.layerMask.")
        && app.session.active().is_some_and(|st| st.selected_layers().len() > 1 || st.active_layer.and_then(|a| st.doc.layer(a)).is_none_or(|l| l.locks.all))
}

/// Puppet Warp, Perspective Warp and Content-Aware Scale work on one layer: with two or more
/// layers selected the reference greys them, including layers inside a group (#18501, #20025), a
/// group plus a layer, and a layer with a linked partner.
const ONE_LAYER_DISTORTS: [&str; 3] = ["edit.puppetWarp", "edit.perspectiveWarp", "edit.contentAwareScale"];

fn several_layers_block(doc: &Document, selected: &[LayerId], id: &str) -> bool {
    ONE_LAYER_DISTORTS.contains(&id) && photocraft_engine::distort_cmds::several_layers_selected(doc, selected)
}

/// Rename Layer… is greyed in Indexed and Bitmap documents, and while the Background is the one selected layer (#30552).
/// The Background selected together with other layers isn't measured and keeps the entry.
fn rename_blocks(doc: &Document, selected: &[LayerId]) -> bool {
    matches!(doc.mode, photocraft_doc::ColorMode::Indexed | photocraft_doc::ColorMode::Bitmap) || matches!(selected, [one] if doc.is_background(*one))
}

/// Whether `id`, Free Transform or a Transform submenu item, acts on the path selected in the Paths panel instead of the
/// layer, whatever the tool: the items that open a box take a work or saved path (#29673), Rotate and Flip a work path
/// (#29734), Again none. Like the box items, Rotate and Flip count it only while the path has points: an empty work
/// path keeps the layer's rules (a hidden layer greys them) and is refused by the engine when run.
fn takes_panel_path(app: &crate::PhotocraftApp, id: &str) -> bool {
    if crate::transform_tool::preset_for_command(id).is_some() {
        return crate::vector_ui::selected_work_path(app).is_some_and(|path| path.control_bounds().is_some());
    }
    id != "edit.transform.again" && crate::vector_ui::panel_path(app).is_some()
}

/// Free Transform, every Transform submenu item (Again too), Puppet Warp and Perspective Warp are
/// greyed while the one active layer is a hidden pixel layer or smart object, as the reference greys
/// the whole Transform submenu there (#25398, #28115): they would open a box on, or transform, a
/// layer you cannot see.
/// Other hidden layer kinds and several selected layers keep today's state (not measured). An open
/// transform box is left alone so it can still be committed.
fn hidden_layer_blocks(app: &crate::PhotocraftApp, id: &str) -> bool {
    if !(id.starts_with("edit.transform.") || matches!(id, "edit.freeTransform" | "edit.puppetWarp" | "edit.perspectiveWarp")) {
        return false;
    }
    let Some(st) = app.session.active() else { return false };
    if app.ui.transform.is_some() || st.selected_layers().len() > 1 {
        return false;
    }
    // A targeted alpha channel, the Quick Mask or a path transforms instead of the layer, so a hidden layer is not
    // touched. A colour channel is the layer's own, and Again always repeats on the layer. The two warps always open on
    // the layer.
    if !matches!(id, "edit.puppetWarp" | "edit.perspectiveWarp") {
        let target = crate::canvas::paint_target(app);
        let opens_box = id != "edit.transform.again" && crate::transform_tool::preset_for_command(id).is_none();
        let path = takes_panel_path(app, id) || (opens_box && crate::vector_ui::tool_free_transform_path(app).is_some());
        if path || target.get("channel").is_some() || target == "quickMask" {
            return false;
        }
    }
    st.active_layer.and_then(|a| st.doc.layer(a)).is_some_and(photocraft_engine::transform_cmds::hidden_blocks_transform)
}

/// [`hidden_layer_blocks`] for a call with `params`: one that names the `layer` it works on is judged on that layer,
/// not the active one (#28115). The engine judges a warp that names its layer, and a flip or rotation that names its
/// layer or its `target` (an alpha channel turns instead of the hidden layer). The items that open a box take neither
/// and always open on the active layer.
fn hidden_layer_refuses(app: &crate::PhotocraftApp, id: &str, params: &serde_json::Value) -> bool {
    let given = |key: &str| params.get(key).is_some_and(|value| !value.is_null());
    let preset = crate::transform_tool::preset_for_command(id).is_some();
    if preset && (given("layer") || given("target")) {
        return false;
    }
    let names_layer = given("layer") && photocraft_engine::commands::find(id).is_some_and(|spec| spec.params.contains("\"layer\":id"));
    if !names_layer {
        return hidden_layer_blocks(app, id);
    }
    if id == "edit.transform.warp" {
        return false;
    }
    let named = photocraft_engine::cmd::explicit_layer(&app.session, params).ok().flatten();
    (id.starts_with("edit.transform.") || matches!(id, "edit.puppetWarp" | "edit.perspectiveWarp"))
        && named.and_then(|l| app.session.active()?.doc.layer(l)).is_some_and(photocraft_engine::transform_cmds::hidden_blocks_transform)
}

/// One smart object locked in place (Lock position or Lock all, its own or a group's): Free Transform refuses it
/// before a box opens, so the items are greyed rather than opening an alert. Lock image pixels alone keeps them.
/// On a pixel layer with a selection it is Lock image pixels or Lock all that refuses it, and Lock position as well
/// when the layer has a linked vector mask, whose path moves whole (#28136). Over several layers, linked ones included,
/// one such pixel layer is enough with a selection; without one they keep their alert. An open box keeps its own rules.
/// Without a selection, one pixel layer's own Lock all greys them too (#29665), and so does its Lock position while the
/// layer's pixels are the target (#29740); a lock its group holds was not measured.
///
/// A linked mask that `target` names and that moves by itself has its own rule
/// ([`photocraft_engine::transform_cmds::linked_mask_locked`]), the one the box and the command ask.
fn lock_blocks_transform(app: &crate::PhotocraftApp, target: &serde_json::Value) -> bool {
    let Some(st) = app.session.active() else { return false };
    if app.ui.transform.is_some() {
        return false;
    }
    let p = serde_json::json!({ "target": target });
    let lone = photocraft_engine::transform_cmds::selection_lone_target(st, None, &p).is_ok_and(|t| t.is_some());
    let moved = photocraft_engine::transform_cmds::box_targets(&st.doc, &photocraft_engine::transform_cmds::selection_targets(st));
    if !lone && moved.len() > 1 {
        let raster = |id: LayerId| st.doc.layer(id).is_some_and(|l| matches!(l.content, LayerContent::Raster(_)));
        return st.doc.selection.is_some() && moved.iter().any(|id| raster(*id) && photocraft_engine::transform_cmds::locked_for_transform(&st.doc, *id));
    }
    st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|layer| {
        // An item that takes the path selected in the Paths panel ([`takes_panel_path`]) doesn't ask this; the others act
        // on the layer then (#29673).
        let pixels =
            || crate::canvas::paint_target(app) == "pixels" && !app.vector_mask_targeted() && crate::vector_ui::tool_free_transform_path(app).is_none();
        let greys = match layer.content {
            LayerContent::Smart(_) => true,
            LayerContent::Raster(_) => st.doc.selection.is_some() || (!lone && (layer.locks.all || (layer.locks.position && pixels()))),
            _ => false,
        };
        greys
            && if lone {
                photocraft_engine::transform_cmds::linked_mask_locked(&st.doc, Some(layer.id), &p)
            } else {
                photocraft_engine::transform_cmds::locked_for_transform(&st.doc, layer.id)
            }
    })
}

/// Perspective Warp's measured lock rule (#31110): a pixel layer whose own Lock all or Lock position
/// is on is greyed, with no selection. Lock transparent pixels and Lock image pixels keep the entry;
/// on a smart object, a lock held by a group or with a selection today's state stays. The engine
/// skips the position lock when a colour channel is targeted, so Lock position greys only without
/// one: the call's own `target` when it has one, else the Channels panel's selection (`params` is
/// `Null` for the menu's state). The Background's own position lock does not grey it: the engine turns
/// the Background into a normal layer before it checks the locks, so the command runs on it. Lock all
/// greys in every case.
fn perspective_warp_locks_grey(app: &crate::PhotocraftApp, named: Option<photocraft_doc::LayerId>, params: &serde_json::Value) -> bool {
    let Some(st) = app.session.active() else { return false };
    if st.doc.selection.is_some() {
        return false;
    }
    named.or(st.active_layer).and_then(|id| st.doc.layer(id)).is_some_and(|l| {
        matches!(l.content, LayerContent::Raster(_))
            && (l.locks.all
                || (l.locks.position
                    && !st.doc.is_background(l.id)
                    && photocraft_engine::color_channels::target(&app.session, params).ok().flatten().is_none()))
    })
}

/// Content-Aware Scale and Puppet Warp work on the layer's pixels, so the reference greys them while the Paths panel has
/// a path selected (#29673). An open box or Puppet Warp is left alone so it can still be committed.
fn path_blocks(app: &crate::PhotocraftApp, id: &str) -> bool {
    matches!(id, "edit.contentAwareScale" | "edit.puppetWarp")
        && app.ui.transform.is_none()
        && app.distort.puppet.is_none()
        && crate::vector_ui::panel_path(app).is_some()
}

/// Free Transform of one targeted artboard is disabled. Transforming its contents,
/// a targeted path or channel, or a selection that includes other layers is separate.
fn free_transform_targets_one_artboard(app: &crate::PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    let Some(id) = st.active_layer else { return false };
    if app.ui.transform.is_some() || st.doc.selection.is_some() || !st.doc.layer(id).is_some_and(|layer| layer.artboard().is_some()) {
        return false;
    }
    if crate::canvas::paint_target(app) != "pixels" || crate::vector_ui::free_transform_path(app).is_some() {
        return false;
    }
    let targets = photocraft_engine::transform_cmds::selection_targets(st);
    targets == [id] && photocraft_engine::transform_cmds::box_targets(&st.doc, &targets) == [id]
}

/// Why [`pin_warp_blocks_edit`] refuses a command (English; shown translated).
pub(crate) const PIN_WARP_FIRST: &str = "Apply or cancel the pin warp first.";

/// Edits that would compete with an open pin warp for its layer or the canvas (#31220).
/// Undo and Redo keep following the session's own history.
pub(crate) fn pin_warp_blocks_edit(app: &crate::PhotocraftApp, id: &str) -> bool {
    app.distort.puppet.is_some()
        && (id.starts_with("edit.transform.")
            || id.starts_with("edit.pasteSpecial.")
            || matches!(
                id,
                "edit.fade"
                    | "edit.cut"
                    | "edit.copy"
                    | "edit.copyMerged"
                    | "edit.paste"
                    | "type.pasteTextAttributes"
                    | "edit.clear"
                    | "edit.checkSpelling"
                    | "edit.findAndReplaceText"
                    | "edit.fill"
                    | "edit.fillForeground"
                    | "edit.fillBackground"
                    | "edit.fillForegroundPreserve"
                    | "edit.fillBackgroundPreserve"
                    | "edit.fillHistory"
                    | "edit.stroke"
                    | "edit.contentAwareFill"
                    | "edit.generativeFill"
                    | "edit.contentAwareScale"
                    | "edit.puppetWarp"
                    | "edit.perspectiveWarp"
                    | "edit.freeTransform"
                    | "edit.freeTransformCopy"
            ))
}

/// Why a menu item that [`disabled`] greys for the layer selection is refused when it is invoked
/// anyway (a shortcut, the control channel's `ui.menu.invoke`), before any session opens. A
/// control call (`{"ui": …}`) for a Puppet Warp or Perspective Warp already open is not refused: it
/// commits, cancels or edits that session, opened on one layer, whatever is selected since.
pub fn refusal(app: &crate::PhotocraftApp, id: &str, params: &serde_json::Value) -> Option<String> {
    // A direct menu invocation must respect the same target as the Flame row before opening its dialog.
    if id == "filter.render.flame"
        && let Some(why) = app.session.disabled_reason_with(id, &app.with_mask_target(id, params.clone()))
    {
        // Spelled out as a literal, like Tree's below, so the i18n coverage tool lists it for translators.
        if why == "Flame isn't available on a Smart Object." {
            return Some(tl!("Flame isn't available on a Smart Object.").into());
        }
        return Some(tl!(&why).to_owned());
    }
    if id == "edit.freeTransform" && free_transform_targets_one_artboard(app) {
        return Some(tl!("Free Transform is unavailable for an artboard. Select a layer inside it to transform its contents.").into());
    }
    if smart_object_blocks_drawing(app, id)
        && params.get("newLayer").and_then(serde_json::Value::as_bool) != Some(true)
        && params.get("layer").is_none_or(serde_json::Value::is_null)
        && params.get("target").and_then(serde_json::Value::as_str) != Some("mask")
    {
        let reason = match id {
            photocraft_engine::render_cmds::PICTURE_FRAME => tl!("Picture Frame isn't available on a Smart Object."),
            _ => tl!("Tree isn't available on a Smart Object."),
        };
        return Some(reason.into());
    }
    let open = match id {
        "edit.puppetWarp" => app.distort.puppet.is_some(),
        "edit.perspectiveWarp" => app.distort.perspective.is_some(),
        _ => false,
    };
    if open && params.get("ui").is_some() {
        return None;
    }
    if pin_warp_blocks_edit(app, id) {
        return Some(tl!(PIN_WARP_FIRST).into());
    }
    let st = app.session.active()?;
    // The two fit rows take no params, so a request that passes some is refused as the bare one is (#32389).
    if matches!(id, "view.fitLayersOnScreen" | "view.fitArtboardOnScreen") && !crate::menus::is_enabled(app, id) {
        return Some(
            if id == "view.fitLayersOnScreen" {
                tl!("Fit Layer(s) on Screen needs a selected layer.")
            } else {
                tl!("Fit Artboard on Screen needs a selected artboard or a selected layer inside one.")
            }
            .into(),
        );
    }
    if hidden_layer_refuses(app, id, params) {
        return Some(tl!("This command is unavailable because the target layer is hidden.").into());
    }
    if id == "edit.perspectiveWarp" && app.distort.perspective.is_none() {
        let named = photocraft_engine::cmd::explicit_layer(&app.session, params).ok().flatten();
        if perspective_warp_locks_grey(app, named, params) {
            return Some(tl!("This command is unavailable because the layer is locked.").into());
        }
    }
    // A call that gives the scale or the pins works on the layer directly; one that would open the session is refused.
    let opens_session = params.as_object().is_none_or(|given| given.is_empty() || given.contains_key("ui"));
    if opens_session && path_blocks(app, id) {
        return Some(tl!("This command works on the layer's pixels. Deselect the path in the Paths panel first.").into());
    }
    // Quick Mask refuses what `disabled_for` greys in it.
    if quick_mask_blocks(&st.doc, id) {
        return Some(if id.starts_with("select.") {
            tl!("This selection isn't available in Quick Mask mode. Leave Quick Mask first.").into()
        } else {
            tl!("This command isn't available in Quick Mask mode. Leave Quick Mask first.").into()
        });
    }
    several_layers_block(&st.doc, st.selected_layers(), id).then(|| {
        let name = match id {
            "edit.puppetWarp" => "Puppet Warp",
            "edit.perspectiveWarp" => "Perspective Warp",
            _ => "Content-Aware Scale",
        };
        format!("{name} works on one layer at a time: select a single layer")
    })
}

/// Layer › Delete › Layer over a selection that holds every top-level layer, or Hidden Layers when it would remove every
/// top-level layer (each hidden, or clipped to a hidden base): no layer would remain, so the reference greys the entry (#30492), also for one group that holds
/// everything, whose layers Ungroup Layers keeps. The commands keep their own refusal for scripts. Artboards, Quick
/// Mask, an open transform box and a running type edit were not measured and keep their state.
pub(crate) fn deletes_every_layer(app: &crate::PhotocraftApp, id: &str) -> bool {
    if !matches!(id, "layer.delete" | "layer.delete.hiddenLayers") {
        return false;
    }
    let Some(st) = app.session.active() else { return false };
    if st.doc.quick_mask.is_some() || st.doc.has_artboards() || app.ui.transform.is_some() || editing_here(app) {
        return false;
    }
    let layers = &st.doc.layers;
    if id == "layer.delete.hiddenLayers" {
        // The command's own list: hidden layers and the visible ones clipped to a hidden base.
        let doomed: std::collections::HashSet<LayerId> = photocraft_engine::extra_cmds::hidden_layers(&st.doc).into_iter().collect();
        return !layers.is_empty() && layers.iter().all(|l| doomed.contains(&l.id));
    }
    let selected: std::collections::HashSet<LayerId> = st.selected_layers().iter().copied().collect();
    !layers.is_empty() && layers.iter().all(|l| selected.contains(&l.id))
}

/// Whether the Type tool's editing session is in the active document. A session records the
/// document it was opened in (none: the active one), so an edit left open in one document does not
/// grey commands in another.
pub(crate) fn editing_here(app: &crate::PhotocraftApp) -> bool {
    let active = app.session.active().map(|st| st.doc.id.0);
    app.ui.text_edit.as_ref().is_some_and(|edit| edit.document.is_none_or(|d| Some(d) == active))
}

/// Layer › Arrange is greyed while the Background is among the selected layers, whichever is active (#30465). Bring
/// Forward is also greyed as soon as the top layer of the document is among them, and Send to Back as soon as the lowest
/// is; Bring to Front and Send Backward only when that layer is the one selected layer, as measured. The end of a group
/// greys nothing. The ends of a document with artboards were not measured, so they grey nothing.
fn arrange_blocks(app: &crate::PhotocraftApp, id: &str) -> bool {
    let Some(entry) = id.strip_prefix("layer.arrange.") else { return false };
    let Some(st) = app.session.active() else { return false };
    let selected = st.selected_layers();
    let layers = &st.doc.layers;
    if selected.iter().any(|l| st.doc.is_background(*l)) {
        return true;
    }
    if st.doc.has_artboards() {
        return false;
    }
    let among = |end: Option<&Layer>| end.is_some_and(|l| selected.contains(&l.id));
    let top = || among(layers.last());
    let lowest = || among(layers.iter().find(|l| !st.doc.is_background(l.id)));
    match entry {
        "bringToFront" => selected.len() == 1 && top(),
        "bringForward" => top(),
        "sendBackward" => selected.len() == 1 && lowest(),
        "sendToBack" => lowest(),
        _ => false,
    }
}

/// The Layer menu rows and submenus the reference application greys while text is being edited (#32918). New, Layer
/// Style, Create Clipping Mask, Rasterize and New Layer Based Slice stay live there; the rows below Distribute were not
/// measured and keep their own rules. New Filter Layer, which only PhotoCraft has, goes with the other New … Layer menus.
const GREYED_WHILE_TYPING: [&str; 25] = [
    "layer.copyCSS",
    "layer.copySvg",
    "layer.duplicate",
    "layer.delete",
    "layer.quickExportAsPng",
    "layer.exportAs",
    "layer.renameLayer",
    "layer.smartFilter",
    "layer.newFillLayer",
    "layer.newAdjustmentLayer",
    "layer.newFilterLayer",
    "layer.blendIntoScene",
    "layer.layerContentOptions",
    "layer.layerMask",
    "layer.maskAllObjects",
    "layer.vectorMask",
    "layer.smartObjects",
    "layer.videoLayers",
    "layer.groupLayers",
    "layer.ungroupLayers",
    "layer.hideLayers",
    "layer.arrange",
    "layer.combineShapes",
    "layer.align",
    "layer.distribute",
];

/// Whether `id` is one of [`GREYED_WHILE_TYPING`] or a row of one of its submenus.
fn greyed_while_typing(id: &str) -> bool {
    GREYED_WHILE_TYPING.iter().any(|row| id.strip_prefix(row).is_some_and(|rest| rest.is_empty() || rest.starts_with('.')))
}

pub fn disabled(app: &crate::PhotocraftApp, id: &str) -> bool {
    if id == "edit.freeTransform" && free_transform_targets_one_artboard(app) {
        return true;
    }
    // Toggle Guides only changes how the open Warp grid is drawn, so no layer rule applies to it (#28970).
    // With no grid drawn there is nothing to toggle: the reference greys it over type, and a cylinder has its own editor.
    // While the Warp commits in the background its grid is hidden too, and this command is not held back by the commit gate.
    if id == "edit.transform.toggleWarpGuides" {
        let grid_drawn = app.ui.transform.as_ref().is_some_and(|t| t.session.warp().is_some_and(crate::state::SessionWarp::draws_grid));
        return !grid_drawn || crate::transform_tool::committing(app).is_some();
    }
    let Some(st) = app.session.active() else { return false };
    let active = st.active_layer.and_then(|a| st.doc.layer(a));
    // A filter on locked pixels would open and then refuse its OK, so it is greyed instead.
    if id.starts_with("filter.")
        && let Some(l) = active
    {
        let target = crate::canvas::paint_target(app);
        if locked_layer_blocks(id, l, &target) || group_blocks_drawing(id, l, &target) {
            return true;
        }
    }
    if smart_object_blocks_drawing(app, id) {
        return true;
    }
    // Both convert commands remake the layer's text shape, which an open editing session holds the
    // caret and the selected range in: Photoshop greys them while the Type tool is editing and
    // enables them again by layer kind once the edit is committed or cancelled (#18339). The other
    // Type menu entries stay enabled while editing, as they do there.
    if matches!(id, "type.convertToParagraphText" | "type.convertToPointText") && editing_here(app) {
        return true;
    }
    if greyed_while_typing(id) && editing_here(app) {
        return true;
    }
    // Current Path copies the path selected in the Paths panel or being drawn with the Pen, so it needs one (#30657).
    if id == "layer.vectorMask.currentPath" && crate::vector_ui::current_path_params(app).is_none() {
        return true;
    }
    // Layer Style › Copy Layer Style, Create Layer and Global Light… need a single selected layer: the first two would
    // act on the active one only (#30520). The commands themselves still take a named layer.
    if matches!(id, "layer.layerStyle.copyLayerStyle" | "layer.layerStyle.createLayer" | "layer.layerStyle.globalLight") && st.selected_layers().len() > 1 {
        return true;
    }
    // An adjustment layer on its own has nothing to export (#30550). With several layers selected the entry stays.
    if id == "layer.quickExportAsPng" && st.selected_layers().len() == 1 && active.is_some_and(|l| matches!(l.content, LayerContent::Adjustment(_))) {
        return true;
    }
    // Combine Shapes needs two or more selected shape layers and nothing else (#18450).
    if id.starts_with("layer.combineShapes.") && id != "layer.combineShapes.mergeShapeComponents" {
        let sel = st.selected_layers();
        return sel.len() < 2 || !sel.iter().all(|lid| st.doc.layer(*lid).is_some_and(|l| matches!(l.content, LayerContent::Shape(_))));
    }
    if several_layers_block(&st.doc, st.selected_layers(), id)
        || hidden_layer_blocks(app, id)
        || arrange_blocks(app, id)
        || path_blocks(app, id)
        || deletes_every_layer(app, id)
    {
        return true;
    }
    if vector_mask_menu_blocks(st.selected_layers(), active, id) {
        return true;
    }
    if id == "layer.renameLayer" && rename_blocks(&st.doc, st.selected_layers()) {
        return true;
    }
    // Perspective Warp is greyed on a pixel layer with Lock all or Lock position (#31110, measured):
    // the commit refuses those locks, so the session would open and only fail at Commit. The
    // Background's own Lock position is no such lock (the engine turns it into a normal layer
    // first; `disabled_for` greys the Background by its own rule). Lock transparent pixels and Lock
    // image pixels keep the entry enabled, and so does an open session, so it can still be
    // committed or cancelled.
    if id == "edit.perspectiveWarp" && app.distort.perspective.is_none() && perspective_warp_locks_grey(app, None, &serde_json::Value::Null) {
        return true;
    }
    // The split warps edit the open Warp box's grid: with none they are greyed, also on a smart
    // object with a stored warp, as the reference greys them there (#12494, #12942).
    if matches!(
        id,
        "edit.transform.splitWarpCrosswise"
            | "edit.transform.splitWarpHorizontally"
            | "edit.transform.splitWarpVertically"
            | "edit.transform.removeWarpSplit"
            | "edit.transform.convertWarpAnchorPoint"
    ) && !app.ui.transform.as_ref().is_some_and(|t| t.session.warp().is_some())
    {
        return true;
    }
    // Remove Warp Split takes out the split lines through the picked point: greyed until an inner
    // anchor is picked (#12942).
    if id == "edit.transform.removeWarpSplit" && !crate::transform_tool::picked_inner_anchor(app) {
        return true;
    }
    // Convert Warp Anchor Point takes a split point on the grid's edge too (#28381).
    if id == "edit.transform.convertWarpAnchorPoint" && !crate::transform_tool::picked_split_point(app) {
        return true;
    }
    // Free Transform Path works on the Background too: it moves the path, not the pixels.
    let transform = id == "edit.freeTransform" || (id.starts_with("edit.transform.") && id != "edit.transform.again");
    // An open box answers for what it holds, one still being prepared is a layer's (#29673).
    let on_path = || match &app.ui.transform {
        Some(open) => open.path.as_ref().is_some_and(|path| path["name"].is_string()),
        None if app.transform_preparing.is_some() => false,
        None => crate::vector_ui::tool_free_transform_path(app).is_some() || takes_panel_path(app, id),
    };
    if transform && on_path() {
        return false;
    }
    // So does a targeted alpha channel or the Quick Mask: it transforms instead of the layer (#2835).
    let target = crate::canvas::paint_target(app);
    if transform && (target.is_object() || target == "quickMask") {
        return false;
    }
    // Again repeats on the layer itself, also while its mask is targeted (#28136).
    if id == "edit.transform.again" && !target.is_object() && target != "quickMask" && lock_blocks_transform(app, &serde_json::Value::Null) {
        return true;
    }
    // Again needs a selection on the Background alone, as the other entries do (#29741). A targeted path was not measured.
    if id == "edit.transform.again"
        && target == "pixels"
        && st.doc.selection.is_none()
        && st.selected_layers().len() < 2
        && active.is_some_and(|l| st.doc.is_background(l.id))
        && crate::vector_ui::tool_free_transform_path(app).is_none()
    {
        return true;
    }
    // Rotate and Flip of a targeted vector mask turn its path alone, which only Lock all refuses (`path.transform`).
    let path_alone = app.vector_mask_targeted() && photocraft_engine::channel_cmds::follows_vector_mask_target(id);
    let locked = || lock_blocks_transform(app, &target) && (!path_alone || active.is_some_and(|l| st.doc.effective_locks(l.id).all));
    // Several layers selected: one box moves them all (#6501); with the Background among them it
    // refuses as locked when it opens (#11101). It doesn't warp, and doesn't distort while
    // editable type is among them.
    if transform {
        let targets = photocraft_engine::transform_cmds::selection_targets(st);
        // A box over the layer leaves a linked Background out, but the layer doesn't warp (#28320). An open box says
        // itself whether it warps (`transform_tool::is_enabled`): one over the selection outline still does.
        if id == "edit.transform.warp" && app.ui.transform.is_none() && photocraft_engine::warp_cmds::linked_to_others(&st.doc, &targets) {
            return true;
        }
        // Judged on the layers the box moves, linked ones included (#11217): one linked layer
        // selected is a box over its link group, which doesn't warp either.
        let targets = photocraft_engine::transform_cmds::box_targets(&st.doc, &targets);
        if targets.len() > 1 || targets.first() != st.active_layer.as_ref() {
            if locked() {
                return true;
            }
            let text = targets.iter().any(|t| st.doc.layer(*t).is_some_and(photocraft_engine::transform_cmds::holds_type));
            return match id {
                "edit.transform.warp"
                | "edit.transform.splitWarpCrosswise"
                | "edit.transform.splitWarpHorizontally"
                | "edit.transform.splitWarpVertically"
                | "edit.transform.removeWarpSplit"
                | "edit.transform.convertWarpAnchorPoint" => true,
                "edit.transform.distort" | "edit.transform.perspective" => text,
                _ => false,
            };
        }
        // A pixel selection on a standalone Pattern fill has no transformable content (#19712).
        if app.ui.transform.is_none()
            && target == "pixels"
            && st.doc.mode == ColorMode::Rgb
            && st.doc.selection.is_some()
            && active.is_some_and(|layer| {
                if layer.clipped || !matches!(layer.content, LayerContent::Fill(Fill::Pattern { .. })) {
                    return false;
                }
                match st.doc.layers.index().path(layer.id) {
                    Some([index]) => !st.doc.layers.get(*index + 1).is_some_and(|above| above.clipped),
                    _ => false,
                }
            })
        {
            return true;
        }
        // A linked mask or a filter mask transforms with its layer, so the lock refuses it there too; an unlinked mask
        // transforms by itself.
        let unlinked_mask = target == "mask" && active.and_then(|l| l.mask.as_ref()).is_some_and(|m| !m.linked);
        if !unlinked_mask && locked() {
            return true;
        }
        // Before a box opens, Warp already refuses an ordinary group. A separately targeted mask
        // still follows its own rule.
        if id == "edit.transform.warp"
            && app.ui.transform.is_none()
            && active.is_some_and(|layer| layer.is_group())
            && photocraft_engine::transform_cmds::lone_target(&st.doc, st.active_layer, &serde_json::json!({"target": target}))
                .is_ok_and(|target| target.is_none())
        {
            return true;
        }
    }
    // Editable type can be scaled, rotated and skewed but not distorted (#2630): Photoshop greys
    // Distort and Perspective until the type is rasterized, and the split warps (Warp on type
    // offers only the warp styles, #3004). A targeted unlinked mask or channel of the type layer
    // is pixels, and can be. A group holding type moves that type too, so it's greyed as well (#6069).
    if matches!(
        id,
        "edit.transform.distort"
            | "edit.transform.perspective"
            | "edit.transform.splitWarpCrosswise"
            | "edit.transform.splitWarpHorizontally"
            | "edit.transform.splitWarpVertically"
            | "edit.transform.removeWarpSplit"
            | "edit.transform.convertWarpAnchorPoint"
    ) && active.is_some_and(photocraft_engine::transform_cmds::holds_type)
        && photocraft_engine::transform_cmds::lone_target(&st.doc, st.active_layer, &serde_json::json!({ "target": crate::canvas::paint_target(app) }))
            .is_ok_and(|t| t.is_none())
    {
        return true;
    }
    // The Vector Mask entries that convert the Background work on it alone; several selected layers were not measured.
    if st.selected_layers().len() > 1 && active.is_some_and(|l| adds_vector_mask_to_background(&st.doc, l, id)) {
        return true;
    }
    // One point type layer with a pixel selection in an RGB 8-bit document: the reference greys Free Transform and the
    // whole Transform submenu, Again included (#29669), as the right-click selection menus already do. Only that was
    // measured, for the type itself, so paragraph type, other modes and depths, a targeted mask, channel or path, several
    // selected layers (a group and the type in it too) and a type layer linked to others keep their own rules. A box
    // already open can still be committed or cancelled.
    if (id == "edit.freeTransform" || id.starts_with("edit.transform."))
        && app.ui.transform.is_none()
        && st.doc.mode == ColorMode::Rgb
        && st.doc.depth == photocraft_doc::SampleType::U8
        && st.doc.selection.is_some()
        && active.is_some_and(|l| matches!(&l.content, LayerContent::Text(t) if matches!(t.shape, photocraft_doc::text::TextShape::Point)))
        && target == "pixels"
        && !app.vector_mask_targeted()
        && crate::vector_ui::free_transform_path(app).is_none()
        && st.selected_layers().len() == 1
        && photocraft_engine::layer_multi_cmds::move_targets(&st.doc, st.selected_layers()) == st.selected_layers()
    {
        return true;
    }
    // Only these commands depend on the selection; skip walking the layers for the rest.
    if selection_targets(id).is_some() || matches!(id, "layer.new.groupFromLayers" | "layer.layerMask.fromTransparency") {
        return disabled_for_selection(&st.doc, st.selected_layers(), active, id);
    }
    disabled_for(&st.doc, active, id)
}

#[cfg(test)]
#[path = "fill_layer_transform_greying_tests.rs"]
mod fill_layer_transform_greying_tests;

#[cfg(test)]
#[path = "free_transform_artboard_tests.rs"]
mod free_transform_artboard_tests;

#[cfg(test)]
#[path = "shape_selection_menu_greying_tests.rs"]
mod shape_selection_menu_greying_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn session() -> photocraft_engine::Session {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        s
    }

    type Setup = fn(&mut photocraft_engine::Session);

    fn layer_of(r: serde_json::Value) -> LayerId {
        LayerId(r["layer"].as_u64().unwrap())
    }

    fn lone_background(_: &mut photocraft_engine::Session) {}

    fn background_with_selection(s: &mut photocraft_engine::Session) {
        s.execute("select.all", json!({})).unwrap();
    }

    /// A targeted alpha channel transforms instead of the Background (#2835).
    fn background_with_alpha_target(s: &mut photocraft_engine::Session) {
        s.execute("channel.new", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": 0})).unwrap();
    }

    fn plain_layer(s: &mut photocraft_engine::Session) {
        s.execute("layer.new.layer", json!({})).unwrap();
    }

    /// A type layer and a raster layer selected, the raster layer active.
    fn type_and_raster(s: &mut photocraft_engine::Session) {
        let raster = layer_of(s.execute("layer.new.layer", json!({})).unwrap());
        let text = layer_of(s.execute("type.create", json!({"text": "Hi", "size": 12, "x": 2, "y": 12})).unwrap());
        s.execute("layer.select", json!({"layer": text.0})).unwrap();
        s.execute("layer.select", json!({"layer": raster.0, "mode": "add"})).unwrap();
    }

    fn background_and_raster(s: &mut photocraft_engine::Session) {
        let bg = s.active().unwrap().doc.layers[0].id;
        let raster = layer_of(s.execute("layer.new.layer", json!({})).unwrap());
        s.execute("layer.select", json!({"layer": bg.0})).unwrap();
        s.execute("layer.select", json!({"layer": raster.0, "mode": "add"})).unwrap();
    }

    /// Three layers, the first two linked, the first selected (#11217).
    fn linked_layer_selected(s: &mut photocraft_engine::Session) -> LayerId {
        let a = layer_of(s.execute("layer.new.layer", json!({})).unwrap());
        let b = layer_of(s.execute("layer.new.layer", json!({})).unwrap());
        let c = layer_of(s.execute("layer.new.layer", json!({})).unwrap());
        s.execute("layer.select", json!({"layer": a.0})).unwrap();
        s.execute("layer.select", json!({"layer": b.0, "mode": "add"})).unwrap();
        assert_eq!(s.execute("layer.linkLayers", json!({})).unwrap()["linked"], true);
        s.execute("layer.select", json!({"layer": a.0})).unwrap();
        c
    }

    fn linked_partner(s: &mut photocraft_engine::Session) {
        linked_layer_selected(s);
    }

    fn unlinked_layer(s: &mut photocraft_engine::Session) {
        let c = linked_layer_selected(s);
        s.execute("layer.select", json!({"layer": c.0})).unwrap();
    }

    /// Document state → command → greyed, through the menu's own `disabled`.
    #[test]
    fn enable_rules_follow_the_document() {
        type Case<'a> = (&'a str, Setup, &'a [(&'a str, bool)]);
        let cases: &[Case<'_>] = &[
            (
                "a lone Background greys styles, arranging, merges and transforms",
                lone_background,
                &[
                    ("layer.layerStyle.dropShadow", true),
                    ("layer.layerMask.revealAll", false), // it becomes a layer with the mask (#30511)
                    ("layer.arrange.bringForward", true),
                    ("layer.mergeDown", true),
                    ("edit.freeTransform", true),
                    ("edit.transform.scale", true),
                    ("edit.contentAwareScale", true),
                    ("layer.flattenImage", true),
                    ("layer.mergeVisible", true),
                    ("layer.createClippingMask", true),
                    ("layer.rasterize.layer", true),
                    ("layer.combineShapes.unite", true),
                    ("layer.delete.hiddenLayers", true),
                    ("layer.layerStyle.globalLight", false), // no Background rule of its own; the engine greys it (#14681)
                ],
            ),
            ("a selection frees the Background's transforms", background_with_selection, &[("edit.freeTransform", false), ("edit.contentAwareScale", false)]),
            (
                "a targeted alpha channel transforms instead of the Background",
                background_with_alpha_target,
                &[("edit.freeTransform", false), ("edit.transform.flipHorizontal", false)],
            ),
            ("a normal layer takes Content-Aware Scale without a selection", plain_layer, &[("edit.contentAwareScale", false)]),
            (
                "Rasterize follows the whole selection, not the active layer",
                type_and_raster,
                &[("layer.rasterize.layer", false), ("layer.rasterize.type", false), ("layer.rasterize.shape", true), ("layer.rasterize.smartObject", true)],
            ),
            ("nothing selected can be rasterized", background_and_raster, &[("layer.rasterize.layer", true)]),
            (
                "a layer with linked partners does not warp",
                linked_partner,
                &[("edit.transform.warp", true), ("edit.freeTransform", false), ("edit.transform.distort", false)],
            ),
            ("an unlinked layer warps", unlinked_layer, &[("edit.transform.warp", false)]),
            (
                "an ordinary layer keeps its items",
                plain_layer,
                &[
                    ("layer.layerStyle.dropShadow", false),
                    ("layer.layerMask.revealAll", false),
                    ("layer.mergeDown", false),
                    ("edit.freeTransform", false),
                    ("layer.flattenImage", false),
                    ("layer.rasterize.type", true),
                    ("layer.layerStyle.copyLayerStyle", true),
                ],
            ),
        ];
        for (name, setup, wants) in cases {
            let mut s = session();
            setup(&mut s);
            let app = crate::PhotocraftApp::new(s, crate::Services::default());
            for (id, greyed) in *wants {
                assert_eq!(disabled(&app, id), *greyed, "{name}: {id}");
            }
        }
    }

    /// The layered document shared by the selection and clipboard cases.
    fn world_source() -> (Document, std::collections::HashMap<&'static str, LayerId>) {
        let mut s = session();
        let mut ids = std::collections::HashMap::new();
        ids.insert("BG", s.active().unwrap().doc.layers[0].id);
        ids.insert("R1", layer_of(s.execute("layer.new.layer", json!({"name": "R1"})).unwrap()));
        ids.insert("R2", layer_of(s.execute("layer.new.layer", json!({"name": "R2"})).unwrap()));
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        ids.insert("V", layer_of(s.execute("layer.new.layer", json!({"name": "V"})).unwrap()));
        s.execute("layer.vectorMask.revealAll", json!({})).unwrap();
        ids.insert("T", layer_of(s.execute("type.create", json!({"text": "T", "size": 12, "x": 2, "y": 12})).unwrap()));
        ids.insert("S", layer_of(s.execute("shape.create", json!({"kind": "rect", "rect": [4, 4, 6, 6]})).unwrap()));
        s.execute("layer.new.layer", json!({"name": "M"})).unwrap();
        s.execute("paint.stroke", json!({"points": [[10, 10]], "size": 4})).unwrap();
        ids.insert("M", layer_of(s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()));
        ids.insert("A", layer_of(s.execute("layer.newAdjustmentLayer.hueSaturation", json!({"hue": 10})).unwrap()));
        ids.insert("FX", layer_of(s.execute("layer.new.layer", json!({"name": "FX"})).unwrap()));
        s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
        ((*s.active().unwrap().doc).clone(), ids)
    }

    /// Open a fresh copy, then set this case's clipboard and selection.
    fn world(source: &Document, ids: &std::collections::HashMap<&str, LayerId>, select: &[&str], copied: bool) -> photocraft_engine::Session {
        let mut s = photocraft_engine::Session::new();
        s.add_document(source.clone(), None);
        if copied {
            s.execute("layer.layerStyle.copyLayerStyle", json!({"layer": ids["FX"].0})).unwrap();
        }
        s.execute("layer.select", json!({"layer": ids[select[0]].0})).unwrap();
        for name in &select[1..] {
            s.execute("layer.select", json!({"layer": ids[name].0, "mode": "add"})).unwrap();
        }
        s
    }

    /// What a layer command can change: kind, clipping, masks and style of every layer.
    fn fingerprint(s: &photocraft_engine::Session) -> Vec<String> {
        s.active()
            .unwrap()
            .doc
            .walk()
            .iter()
            .map(|(_, _, l)| {
                format!("{:?}|{}|{}|{}|{}", std::mem::discriminant(&l.content), l.clipped, l.mask.is_some(), l.vector_mask.is_some(), l.effects.items.len())
            })
            .collect()
    }

    /// The menu item (for Layer Mask `can_run`, which the Layers panel's row menu asks: the Layer menu greys that entry for
    /// several layers, #30512) and the command agree for every selection, whichever of its layers is active:
    /// an enabled item runs, a greyed one would have changed nothing. (The same selection used to be
    /// greyed or not depending on which layer was active, and Rasterize Layer was enabled for layers
    /// it then refused.)
    #[test]
    fn enabled_commands_run_and_greyed_ones_would_do_nothing() {
        // (command, an enabled item must really change something)
        let commands = [
            ("layer.rasterize.layer", true),
            ("layer.rasterize.layerStyle", true),
            ("layer.createClippingMask", true),
            ("layer.layerMask.revealAll", true),
            ("layer.layerMask.hideAll", true),
            ("layer.layerStyle.pasteLayerStyle", true),
            ("layer.layerStyle.clear", true),
            ("layer.releaseClippingMask", false),
        ];
        let selections: &[&[&str]] = &[
            &["R1", "R2"],
            &["R2", "R1"],
            &["BG", "R1"],
            &["R1", "BG"],
            &["T", "S"],
            &["S", "T"],
            &["M", "R1"],
            &["R1", "M"],
            &["BG", "R1", "M", "A"],
            &["R1", "A"],
            &["A", "R1"],
            &["FX", "R1"],
            &["R1", "FX"],
            &["BG", "FX", "T", "S", "M", "A"],
            &["R2", "A"],
            &["BG", "R2"],
            &["T"],
            &["R1"],
            &["BG"],
            &["FX"],
            &["V", "R1"],
            &["R1", "V"],
            &["V"],
            &["V", "FX", "T"],
        ];
        let (source, ids) = world_source();
        let mut checked = 0;
        for sel in selections {
            for copied in [false, true] {
                // `is_enabled` only reads the app, so one app per world answers for every command; each command then
                // runs on a world of its own. A copied style is read by Paste Layer Style alone (the engine's
                // `style_clipboard`), so the other commands run without it only (#15652).
                let app = crate::PhotocraftApp::new(world(&source, &ids, sel, copied), crate::Services::default());
                for (cmd, must_change) in commands {
                    if copied && cmd != "layer.layerStyle.pasteLayerStyle" {
                        continue;
                    }
                    let state = if cmd.starts_with("layer.layerMask.") { crate::menus::can_run } else { crate::menus::is_enabled };
                    let enabled = state(&app, cmd);
                    let mut s = world(&source, &ids, sel, copied);
                    let before = fingerprint(&s);
                    let r = s.execute(cmd, json!({}));
                    let changed = fingerprint(&s) != before;
                    let what = format!(
                        "{cmd} for {sel:?} (copied style: {copied}), enabled={enabled}, result={:?}",
                        r.as_ref().map(|_| ()).map_err(|e| e.to_string())
                    );
                    if enabled {
                        assert!(r.is_ok(), "an enabled item must run: {what}");
                        assert!(changed || !must_change || sel.len() < 2, "an enabled item must do something: {what}");
                    } else if sel.len() > 1 {
                        // For one layer the greying is the menu's own policy (the engine, for instance,
                        // lets a script clip the Background); several layers must be exact.
                        assert!(r.is_err() || !changed, "a greyed item would have changed something: {what}");
                    }
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, selections.len() * (commands.len() + 1));
    }

    /// #13293: on a lone Background, Group from Layers… and Load Selection… are greyed, as in the
    /// reference. A pixel selection doesn't change that; a saved selection enables Load Selection….
    #[test]
    fn a_lone_background_greys_group_from_layers_and_load_selection() {
        let mut app = crate::PhotocraftApp::new(session(), crate::Services::default());
        for id in ["layer.new.groupFromLayers", "select.loadSelection"] {
            assert!(!crate::menus::is_enabled(&app, id), "{id} is greyed on a lone Background");
        }
        app.session.execute("select.rect", json!({"x": 2, "y": 2, "width": 8, "height": 8})).unwrap();
        for id in ["layer.new.groupFromLayers", "select.loadSelection"] {
            assert!(!crate::menus::is_enabled(&app, id), "{id} is greyed with a pixel selection");
        }
        app.session.execute("select.saveSelection", json!({"name": "Keep"})).unwrap();
        app.session.execute("select.deselect", json!({})).unwrap();
        assert!(crate::menus::is_enabled(&app, "select.loadSelection"), "a saved selection can be loaded");
        assert!(!crate::menus::is_enabled(&app, "layer.new.groupFromLayers"), "the Background still can't be grouped");
        // The command itself still loads, as a Ctrl-click on a channel does.
        let mut s = session();
        s.execute("select.loadSelection", json!({"channel": "red"})).unwrap();
    }

    /// #13293: where they apply, both rows stay live: a plain layer, and a document with more than
    /// the Background or with Quick Mask on. Group from Layers… stays greyed whenever the Background
    /// is among the selected layers (#12866).
    #[test]
    fn group_from_layers_and_load_selection_stay_live_where_they_apply() {
        let mut s = session();
        let bg = s.active().unwrap().doc.layers[0].id;
        let layer = photocraft_doc::LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
        let mut app = crate::PhotocraftApp::new(s, crate::Services::default());
        let on = |app: &crate::PhotocraftApp, id: &str| crate::menus::is_enabled(app, id);
        assert!(on(&app, "layer.new.groupFromLayers") && on(&app, "select.loadSelection"), "a plain layer");
        app.session.execute("layer.select", json!({"layer": bg.0, "mode": "add"})).unwrap();
        assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
        assert!(!on(&app, "layer.new.groupFromLayers"), "the Background with another layer selected (#12866)");
        app.session.execute("layer.select", json!({"layer": bg.0})).unwrap();
        assert!(!on(&app, "layer.new.groupFromLayers"), "the Background alone");
        assert!(on(&app, "select.loadSelection"), "another layer's transparency can be loaded");
        app.session.execute("layer.select", json!({"layer": layer.0})).unwrap();
        app.session.execute("layer.delete", json!({})).unwrap();
        assert!(!on(&app, "select.loadSelection"));
        app.session.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        assert!(on(&app, "select.loadSelection"), "Quick Mask keeps today's state");
    }
}

#[cfg(test)]
#[path = "warp_linked_background_tests.rs"]
mod warp_linked_background_tests;

#[cfg(test)]
#[path = "warp_split_enable_tests.rs"]
mod warp_split_enable_tests;

#[cfg(test)]
#[path = "quick_mask_menus_greyed_tests.rs"]
mod quick_mask_menus_greyed_tests;

#[cfg(test)]
#[path = "quick_mask_select_menu_tests.rs"]
mod quick_mask_select_menu_tests;

#[cfg(test)]
#[path = "../vector_mask_shape_layer_menu_tests.rs"]
mod vector_mask_shape_layer_menu_tests;

#[cfg(test)]
#[path = "quick_export_adjustment_tests.rs"]
mod quick_export_adjustment_tests;

#[cfg(test)]
#[path = "layer_style_multi_select_tests.rs"]
mod layer_style_multi_select_tests;

#[cfg(test)]
#[path = "select_menu_multichannel_tests.rs"]
mod select_menu_multichannel_tests;

#[cfg(test)]
#[path = "hide_flat_document_tests.rs"]
mod hide_flat_document_tests;

#[cfg(test)]
#[path = "locked_layer_filter_enable_tests.rs"]
mod locked_layer_filter_enable_tests;

#[cfg(test)]
#[path = "filter_locked_group_tests.rs"]
mod filter_locked_group_tests;

#[cfg(test)]
#[path = "fill_several_layers_greyed_tests.rs"]
mod fill_several_layers_greyed_tests;

#[cfg(test)]
#[path = "hidden_layer_edits_greyed_tests.rs"]
mod hidden_layer_edits_greyed_tests;

#[cfg(test)]
#[path = "pin_warp_session_greying_tests.rs"]
mod pin_warp_session_greying_tests;

#[cfg(test)]
#[path = "several_layers_distort_greyed_tests.rs"]
mod several_layers_distort_greyed_tests;

#[cfg(test)]
#[path = "../vector_mask_add_enabled_tests.rs"]
mod vector_mask_add_enabled_tests;

#[cfg(test)]
#[path = "targeted_path_transform_items_tests.rs"]
mod targeted_path_transform_items_tests;

#[cfg(test)]
#[path = "../vector_mask_locked_multi_tests.rs"]
mod vector_mask_locked_multi_tests;

#[cfg(test)]
#[path = "../vector_mask_current_path_tests.rs"]
mod vector_mask_current_path_tests;

#[cfg(test)]
#[path = "../vector_mask_delete_enabled_tests.rs"]
mod vector_mask_delete_enabled_tests;

#[cfg(test)]
#[path = "transform_hidden_layer_enabled_tests.rs"]
mod transform_hidden_layer_enabled_tests;

#[cfg(test)]
#[path = "transform_locked_smart_object_enabled_tests.rs"]
mod transform_locked_smart_object_enabled_tests;

#[cfg(test)]
#[path = "../vector_mask_background_tests.rs"]
mod vector_mask_background_tests;

#[cfg(test)]
#[path = "transform_again_background_tests.rs"]
mod transform_again_background_tests;

#[cfg(test)]
#[path = "transform_locked_selection_enabled_tests.rs"]
mod transform_locked_selection_enabled_tests;

#[cfg(test)]
#[path = "transform_items_locked_hidden_tests.rs"]
mod transform_items_locked_hidden_tests;

#[cfg(test)]
#[path = "puppet_background_selection_tests.rs"]
mod puppet_background_selection_tests;

#[cfg(test)]
#[path = "transform_position_locked_pixel_layer_tests.rs"]
mod transform_position_locked_pixel_layer_tests;

#[cfg(test)]
#[path = "layer_arrange_enabled_tests.rs"]
mod layer_arrange_enabled_tests;

#[cfg(test)]
#[path = "combine_shapes_enabled_states_tests.rs"]
mod combine_shapes_enabled_states_tests;

#[cfg(test)]
#[path = "perspective_warp_locked_tests.rs"]
mod perspective_warp_locked_tests;

#[cfg(test)]
#[path = "layer_mask_existing_tests.rs"]
mod layer_mask_existing_tests;

#[cfg(test)]
#[path = "picture_frame_enable_tests.rs"]
mod picture_frame_enable_tests;

#[cfg(test)]
#[path = "tree_smart_object_tests.rs"]
mod tree_smart_object_tests;

#[cfg(test)]
#[path = "layer_mask_background_tests.rs"]
mod layer_mask_background_tests;

#[cfg(test)]
#[path = "layer_mask_locked_multi_tests.rs"]
mod layer_mask_locked_multi_tests;

#[cfg(test)]
#[path = "layer_style_blending_only_tests.rs"]
mod layer_style_blending_only_tests;

#[cfg(test)]
#[path = "rename_background_tests.rs"]
mod rename_background_tests;

#[cfg(test)]
#[path = "mask_all_objects_state_tests.rs"]
mod mask_all_objects_state_tests;

#[cfg(test)]
#[path = "layer_delete_enabled_tests.rs"]
mod layer_delete_enabled_tests;

#[cfg(test)]
#[path = "flame_enable_tests.rs"]
mod flame_enable_tests;
