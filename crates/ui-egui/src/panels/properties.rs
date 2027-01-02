//! The Properties panel: an `Inspector` over the active layer (or the document), whose body is the
//! controls of what is targeted: a mask, the document, an adjustment, an artboard, a frame or a layer.
//! An adjustment with no editable settings can show a brief note while retaining its header and actions.

use craft::behavior::IconId;
use craft::behavior::{DisplayOrder, ItemSource, SelectionChange};
use craft::ui::contract::{CollectionEvent, ShowCollection as _};
use craft::ui::menu::PanelRow;
use craft::ui::patterns::panels::Inspector;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::commands::CommandRef;
use craft::ui::runtime::env::{Label, ThemeScope};
use craft::ui::style::StyleCx;
use craft::ui::tabs::{Tab, TabKind, TabStrip};
use std::borrow::Cow;
use std::sync::Arc;

use photocraft_algo::transform::Homography;
use photocraft_doc::{Layer, LayerContent, LayerId};
#[cfg(test)]
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::SourceStates;

pub(super) mod adjustments;

#[path = "properties_masks_flyout.rs"]
pub(super) mod masks_flyout;

#[cfg(test)]
#[path = "color_balance_layer_flyout_tests.rs"]
mod color_balance_layer_flyout_tests;

#[cfg(test)]
#[path = "photo_filter_layer_flyout_tests.rs"]
mod photo_filter_layer_flyout_tests;

#[cfg(test)]
#[path = "posterize_layer_properties_flyout_tests.rs"]
mod posterize_layer_properties_flyout_tests;

/// The Properties panel menu's own rows, before the dock's: the mask entries while a pixel mask is targeted, else the
/// entries of a Levels (#25709), Vibrance (#19661), Color Balance (#25611), Photo Filter (#25851) or Posterize (#25890) layer.
pub(super) fn flyout_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    let rows = masks_flyout::panel_rows(app);
    if rows.is_empty() { adjustments::flyout_rows(app) } else { rows }
}

/// The menu's entries of every selection state, for the shortcut list: the mask entries, then the adjustment layers'.
pub(super) fn shortcut_rows() -> Vec<PanelRow> {
    let mut rows = masks_flyout::shortcut_rows();
    rows.extend(adjustments::shortcut_rows());
    rows
}

/// The states of the menu's own entries.
pub(super) fn flyout_states(app: &PhotocraftApp, name: &'static str) -> Arc<SourceStates> {
    adjustments::source_states(app, name)
}

/// Runs a fired entry of the menu; `false` for another command.
pub(super) fn run_flyout(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    masks_flyout::run_fired(app, ctx, command) || adjustments::run_fired(app, ctx, command)
}

#[cfg(test)]
mod combine_shapes_tests;
#[cfg(test)]
mod smart_interpolation_tests;

#[cfg(test)]
#[path = "embedded_smart_object_header_tests.rs"]
mod embedded_smart_object_header_tests;

#[cfg(test)]
#[path = "properties_frame_header_tests.rs"]
mod frame_header_tests;

#[cfg(test)]
#[path = "properties_combine_shapes_visibility_tests.rs"]
mod combine_shapes_visibility_tests;

#[cfg(test)]
#[path = "properties_transform_union_tests.rs"]
mod transform_union_tests;

#[cfg(test)]
#[path = "properties_mixed_selection_page_tests.rs"]
mod mixed_selection_page_tests;

#[cfg(test)]
#[path = "properties_type_size_in_box_tests.rs"]
mod type_size_in_box_tests;

#[cfg(test)]
#[path = "properties_type_size_typed_box_tests.rs"]
mod type_size_typed_box_tests;

/// The page a selection of several layers shows (#25385).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MixedPage {
    /// The active layer's page, as for one layer.
    Active,
    /// No Properties.
    Empty,
    /// The page of this layer alone, not the active one.
    Layer(LayerId),
}

/// The page for `selected`, the pairs the reference application was measured on: two smart objects, a smart object
/// beside a pixel layer and a type layer beside a pixel layer show none; a live shape beside a pixel layer shows the
/// shape's own page. Other selections (more layers, a hidden layer, the Background, a group) keep the active layer's page.
fn mixed_page(doc: &photocraft_doc::Document, selected: &[LayerId]) -> MixedPage {
    if selected.len() != 2 {
        return MixedPage::Active;
    }
    let (mut raster, mut text, mut smart, mut live) = (0, 0, 0, Vec::new());
    for id in selected {
        let Some(l) = doc.layer(*id) else { return MixedPage::Active };
        if !doc.path_of(*id).is_some_and(|p| doc.shown_at(&p)) || l.frame.is_some() || l.artboard().is_some() || doc.is_background(*id) {
            return MixedPage::Active;
        }
        match &l.content {
            LayerContent::Raster(_) => raster += 1,
            LayerContent::Text(_) => text += 1,
            LayerContent::Smart(_) => smart += 1,
            LayerContent::Shape(sh) if sh.live.is_some() => live.push(*id),
            _ => return MixedPage::Active,
        }
    }
    match (raster, text, smart, live.as_slice()) {
        (0, 0, 2, []) | (1, 0, 1, []) | (1, 1, 0, []) => MixedPage::Empty,
        (1, 0, 0, [shape]) => MixedPage::Layer(*shape),
        _ => MixedPage::Active,
    }
}

#[cfg(test)]
#[path = "properties_flyout_vibrance_tests.rs"]
mod properties_flyout_vibrance_tests;

/// What the panel's body shows, from what is targeted.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Body {
    /// The active layer's pixel mask.
    Mask,
    /// The active layer's vector mask.
    VectorMask,
    /// The document: nothing, or the Background layer, is active.
    Document,
    /// The active layer.
    Layer,
    /// The mask page with no mask selected ([`Page::Mask`] while the layer is the target).
    NoMask,
}

/// The two pages of an adjustment layer whose Properties have Adjustment and Mask tabs ([`tabbed_title`]).
struct InvertPages;

impl DisplayOrder<usize> for InvertPages {
    fn len(&self) -> usize {
        2
    }
    fn key(&self, at: usize) -> usize {
        at
    }
    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < 2).then_some(*key)
    }
    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(invert_tab_face(at).0))
    }
}

impl ItemSource<usize> for InvertPages {}

/// The Properties title of an adjustment layer shown with Adjustment and Mask tabs, as in the reference application:
/// the kind's name, never the layer's (Invert #25677, Posterize #25888). `None` for every other layer.
fn tabbed_title(content: &LayerContent) -> Option<&'static str> {
    match content {
        LayerContent::Adjustment(photocraft_doc::Adjustment::Invert) => Some(tl!("Invert")),
        LayerContent::Adjustment(photocraft_doc::Adjustment::Posterize { .. }) => Some(tl!("Posterize")),
        _ => None,
    }
}

/// Icon for a layer kind (the same glyphs as the Layers panel's kind filter).
fn kind_icon(layer: &Layer) -> IconId {
    if layer.frame.is_some() {
        return IconId::new("frame_placeholder");
    }
    match &layer.content {
        LayerContent::Adjustment(_) | LayerContent::Filter(_) => IconId::new("adjustments"),
        LayerContent::Group(_) => IconId::new("folder"),
        LayerContent::Fill(_) => IconId::new("paint_bucket"),
        LayerContent::Text(_) => IconId::new("type"),
        LayerContent::Shape(_) => IconId::new("vector-shape"),
        LayerContent::Smart(_) => IconId::new("app_window"),
        LayerContent::Raster(_) => IconId::new("image"),
    }
}

/// "Type Layer", "Curves", "Artboard"…
fn kind_label(layer: &Layer, metadata: &photocraft_doc::Metadata) -> String {
    if layer.frame.is_some() {
        return tl!("Frame").into();
    }
    match &layer.content {
        LayerContent::Adjustment(a) => a.layer_label().to_string(),
        LayerContent::Group(g) if g.artboard.is_some() => "Artboard".to_string(),
        LayerContent::Smart(smart) if photocraft_io::linked::is_embedded(metadata, &smart.source) => "Embedded Smart Object".into(),
        other => format!("{} Layer", other.kind_name()),
    }
}

/// The Properties panel body: the document and layer properties, mask properties when a mask
/// thumbnail is targeted, and an adjustment layer's controls. The target (document, active layer,
/// mask targets, the layer the panel was opened for) keys the inspector, so a field's typing or
/// scrub state stays with its layer.
pub(super) fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    // A run that shows no adjustment layer's controls ends the Reset session kept (`PhotocraftApp::properties_hidden`).
    // What the run shows decides, not whether the controls' code ran: a pass that reuses the inspector's measurement
    // runs none of its content.
    if !body(app, ui) {
        app.properties_hidden = app.properties_hidden.saturating_add(2);
        // A selection made while a mask, the document or another layer kind shows is not Auto-Select Parameter's to
        // answer later, when a Vibrance editor next draws (#19661).
        adjustments::answer_selection(app, ui.ctx());
    }
}

/// Before the frame's passes: the Properties panel has not been asked for yet (see [`shown`]).
pub(crate) fn frame_start(ctx: &egui::Context) {
    adjustments::set_shown(ctx, false);
}

/// The dock asked for the Properties panel's body in a pass of this frame: it is in front, and no dock the shell hides
/// holds it. The body itself may replay (it is a memoized view) or be measured, so this is not the body's own run.
pub(crate) fn shown(ctx: &egui::Context) {
    adjustments::set_shown(ctx, true);
}

/// After the frame's passes: when no pass asked for the Properties panel (another tab is in front, Home is up, or the
/// shell hid its dock: Tab, Shift+Tab, Full Screen), a selection made now is answered without a focus move, as a later
/// reopening of the panel is not a selection (#19661). A dock the shell reveals for the pointer at the window edge asks
/// for the panel, so a selection made there still moves the focus.
pub(crate) fn frame_end(app: &PhotocraftApp, ctx: &egui::Context) {
    if !adjustments::was_shown(ctx) {
        adjustments::answer_selection(app, ctx);
        track_pages(app, ctx);
    }
}

/// What the panel's run does to the page memory, for a frame in which it did not run (#31686, #31385): a mask that was
/// targeted and un-targeted behind another tab still leaves the mask page with no mask selected.
fn track_pages(app: &PhotocraftApp, ctx: &egui::Context) {
    let Some(st) = app.session.active() else { return };
    let selected = st.selected_layers();
    let (page, layer) = page_layer(app, &st.doc, st.active_layer, selected);
    match layer.filter(|l| page != MixedPage::Empty && page_buttons_for(&st.doc, l, selected.len())) {
        Some(l) => {
            page_of(app, ctx, st.doc.id, l, false);
        }
        None => forget_pages(ctx),
    }
}

/// A layer without page buttons, or a selection without Properties, hands no page on: the next layer with buttons
/// opens on the page of its target.
fn forget_pages(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<PageMemory>(page_memory_id()));
}

/// The kind of page the selection shows and the layer whose page it is: the active one, or a live shape beside a pixel
/// layer.
fn page_layer<'a>(app: &PhotocraftApp, doc: &'a photocraft_doc::Document, active: Option<LayerId>, selected: &[LayerId]) -> (MixedPage, Option<&'a Layer>) {
    // The Layers panel's mask targets belong to the active layer: while one of its masks is targeted, the panel shows
    // that mask as before, not another layer's page (a selection with a mask targeted was not measured).
    let mask_targeted =
        active.and_then(|id| doc.layer(id)).is_some_and(|l| crate::mask_props_ui::targeted(app, l) || crate::mask_props_ui::vector_targeted(app, l));
    let page = if mask_targeted { MixedPage::Active } else { mixed_page(doc, selected) };
    let layer = match page {
        MixedPage::Layer(id) => doc.layer(id),
        _ => active.and_then(|id| doc.layer(id)),
    };
    (page, layer)
}

/// Pixel, type and smart object layers: a selection of only these has nothing for Combine Shapes to act on.
fn is_plain_kind(content: &LayerContent) -> bool {
    matches!(content, LayerContent::Raster(_) | LayerContent::Text(_) | LayerContent::Smart(_))
}

/// The panel's inspector; whether it shows an adjustment layer's controls.
fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui) -> bool {
    let inspector = Inspector::new(tl!("Properties")).empty(tl!("No properties"));
    let Some((st, kind_label)) = app.session.active().map(|st| (st, move |layer: &Layer| self::kind_label(layer, &st.doc.metadata))) else {
        inspector.show(ui, |_, _| {});
        return false;
    };
    // While the Pattern Fill dialog for a new layer is open, the panel shows that layer, as the reference application
    // does (#25825). It exists only at OK, so its page has no controls to edit until then.
    if let Some(listed) = crate::pattern_fill_ui::listed(app).filter(|l| l.doc.id == st.doc.id)
        && let Some(l) = listed.doc.layer(listed.layer)
    {
        // The page memory goes on following the targets while the dialog shows its own layer.
        track_pages(app, ui.ctx());
        let target = (st.doc.id, Some(l.id), app.ui.mask_target, app.ui.vector_mask_target, app.ui.properties_layer, Some(l.id));
        inspector.target(target).header(l.name.clone()).icon(IconSpec::svg(kind_icon(l))).kind(tl!(&kind_label(l)).to_string()).show(ui, |_, _| {});
        return false;
    }
    let doc = st.doc.clone();
    let active = st.active_layer;
    let selected = st.selected_layers().len();
    let (page, layer) = page_layer(app, &doc, active, st.selected_layers());
    if page == MixedPage::Empty {
        // Path components selected with Path Selection keep their Transform: the paths they belong to do not depend on
        // the layers (#13296). The inspector draws its body only with a target; without one it says No properties.
        forget_pages(ui.ctx());
        let inspector = if crate::layer_props_ui::component_box(app).is_some() { inspector.target(doc.id) } else { inspector };
        inspector.show(ui, |ui, _| {
            crate::layer_props_ui::components_transform(app, ui);
        });
        return false;
    }
    let combine = selected > 1 && st.selected_layers().iter().any(|id| doc.layer(*id).is_none_or(|l| !is_plain_kind(&l.content)));
    // The shown layer keys the inspector too: it is not the active one on a live shape's page, and a value typed there must not carry over to another shape.
    let target = (doc.id, active, app.ui.mask_target, app.ui.vector_mask_target, app.ui.properties_layer, layer.map(|l| l.id));
    // The page the header's buttons chose does not key the inspector: the buttons sit in its header, and a new key gives them
    // new widget ids, which drops the keyboard focus from the button just pressed. The pages draw different widgets.
    let pages = layer.filter(|l| page_buttons_for(&doc, l, selected)).map(|l| page_of(app, ui.ctx(), doc.id, l, true));
    if pages.is_none() {
        forget_pages(ui.ctx());
    }
    // Photoshop shows the Document properties when nothing or the Background layer is selected,
    // with Align and Distribute above them when the Background is one of several (#4608).
    let shown = match layer {
        // The header's buttons chose the page (#31686): the layer's while a mask is targeted, or the mask page with
        // no mask targeted, which edits a vector mask that never lost its target (#31385) and else selects none.
        Some(_) if pages.is_some_and(|p| p.page == Page::Layer) => Body::Layer,
        Some(l) if pages.is_some_and(|p| p.page == Page::Mask) && !crate::mask_props_ui::targeted(app, l) && !crate::mask_props_ui::vector_targeted(app, l) => {
            if pages.is_some_and(|p| p.fresh) && l.mask.is_none() {
                Body::VectorMask
            } else {
                Body::NoMask
            }
        }
        Some(l) if crate::mask_props_ui::targeted(app, l) => Body::Mask,
        // New Invert and Posterize layers open on Adjustment even if creation supplied a vector mask.
        Some(l) if tabbed_title(&l.content).is_some() && app.ui.properties_layer == Some(l.id.0) => Body::Layer,
        Some(l) if crate::mask_props_ui::vector_targeted(app, l) => Body::VectorMask,
        _ if crate::doc_props_ui::shows_document(&doc, active) => Body::Document,
        _ => Body::Layer,
    };
    let adjustment = shown == Body::Layer && layer.is_some_and(|l| matches!(l.content, LayerContent::Adjustment(_)));
    let mut inspector = inspector.target(target);
    // The Document properties are headed by the document, as production's panel is.
    inspector = match layer {
        Some(l) if shown != Body::Document && tabbed_title(&l.content).is_some() => {
            inspector.header(tabbed_title(&l.content).unwrap_or_default()).icon(IconSpec::svg(kind_icon(l))).kind(tl!("Adjustment"))
        }
        Some(l) if shown != Body::Document => inspector.header(l.name.clone()).icon(IconSpec::svg(kind_icon(l))).kind(tl!(&kind_label(l)).to_string()),
        _ => inspector.header(tl!("Document")).icon(IconSpec::svg(IconId::new("file"))),
    };
    // An Invert layer's two pages: their tabs stand in the header row, beside the title (#25754). The page is kept
    // by the inspector's target, as the body's own state is: another target of the same layer opens on Adjustment.
    let page_id = egui::Id::unique(("invert-properties-tabs", target));
    if shown == Body::Layer && layer.is_some_and(|l| matches!(l.content, LayerContent::Adjustment(photocraft_doc::Adjustment::Invert))) {
        inspector = inspector.title_room(invert_tabs_room(ui)).title_control(move |ui, _, room| invert_tabs(ui, room, page_id));
    }
    // A pixel layer's page buttons stand there too, and the header names the page shown (#31686).
    if let (Some(l), Some(pages)) = (layer, pages) {
        let tabs = PageTabs { layer: tl!(&kind_label(l)).to_string(), icon: kind_icon(l), mask: l.mask.is_some() || l.vector_mask.is_some() };
        inspector = inspector.title_room(invert_tabs_room(ui)).title_control(move |ui, _, room| page_tabs(ui, room, &tabs, pages.page));
        if pages.page == Page::Mask {
            inspector = inspector.kind(tl!("Masks"));
        }
    }
    inspector.show(ui, |ui, _| {
        if combine && matches!(shown, Body::Document | Body::Layer) {
            crate::layer_props_ui::combine_shapes(app, ui);
        }
        // Path components selected with Path Selection: their Transform comes first, whatever the body below is, as
        // the saved and work paths they may belong to do not depend on the active layer (#13296).
        let components = crate::layer_props_ui::components_transform(app, ui);
        let Some(layer) = layer else {
            if shown == Body::Document {
                document_body(app, ui, selected);
            }
            return;
        };
        match shown {
            Body::Mask if layer.frame.is_some() => crate::frame_tool::properties(app, ui, layer),
            Body::Mask => crate::mask_props_ui::properties(app, ui, layer),
            Body::VectorMask => crate::mask_props_ui::vector_properties(app, ui, layer),
            Body::NoMask => crate::mask_props_ui::no_mask_properties(ui, layer),
            Body::Document => document_body(app, ui, selected),
            Body::Layer => {
                let several = if page == MixedPage::Active { several_layers_box(app) } else { None };
                layer_body(app, ui, layer, components, several, page_id);
            }
        }
    });
    adjustment
}

/// The document's properties, with Align and Distribute above them while several layers are selected.
fn document_body(app: &mut PhotocraftApp, ui: &mut egui::Ui, selected: usize) {
    if selected > 1 {
        crate::layer_props_ui::selection_align(app, ui);
    }
    crate::doc_props_ui::properties(app, ui);
}

/// The upright box around `corners`; `None` without any, or when one is not finite.
fn corners_box(corners: impl IntoIterator<Item = (f64, f64)>) -> Option<[f64; 4]> {
    // `f64::min` and `f64::max` skip a NaN, so each corner is checked before it joins the box: a mapping that does
    // not hold (a collapsed box) shows the box's own bounds, not the zero-size remainder of the corners that did.
    corners
        .into_iter()
        .map(|(x, y)| (x.is_finite() && y.is_finite()).then_some([x, y, x, y]))
        .try_fold(None, |acc: Option<[f64; 4]>, c| {
            let c = c?;
            Some(Some(acc.map_or(c, |a| [a[0].min(c[0]), a[1].min(c[1]), a[2].max(c[2]), a[3].max(c[3])])))
        })
        .flatten()
}

/// The frames of what a transform of `layer` moves: its own, or those of the layers in a group, whose joined frame may
/// have corners that hold no layer, as [x0, y0, x1, y1]. A pixel selection limits only a layer moved by itself: a group
/// moves whole. A layer moved by itself has the frame its own Transform section shows (a shape's path, without the
/// pixels its stroke adds), so opening the box changes no value before a drag; the layers in a group keep their pixels'
/// bounds, as the closed readout of a group does.
fn leaf_frames(doc: &photocraft_doc::Document, layer: &Layer, in_group: bool, out: &mut Vec<[f64; 4]>) {
    use photocraft_engine::transform_cmds as tc;
    match layer.children().filter(|_| layer.frame.is_none()) {
        Some(children) => children.iter().for_each(|child| leaf_frames(doc, child, true, out)),
        None if in_group => {
            let b = tc::whole_layer_bounds(doc, layer);
            out.extend((!b.is_empty()).then(|| [b.x0, b.y0, b.x1, b.y1].map(f64::from)));
        }
        None => {
            let b = tc::transform_bounds(doc, layer);
            let f = if layer.surface().is_some() { crate::layer_props_ui::frame(layer, b) } else { [b.x0, b.y0, b.x1, b.y1].map(f64::from) };
            out.extend(Some(f).filter(|f| f[2] > f[0] && f[3] > f[1]));
        }
    }
}

/// The box the Transform section shows while several layers are selected (#17862), [x0, y0, x1, y1]: with a transform
/// box open over them, the whole-pixel bounds of the layers as the box places them now, so the values follow a drag
/// and leave out corners of the box that hold no layer (#19064); this maps their frames and resamples nothing. Otherwise
/// the frames of the layers one box would move joined, the box Free Transform opens on them. `None` with one layer
/// selected, which shows its own frame as before, and when the layers have nothing to frame.
fn several_layers_box(app: &mut PhotocraftApp) -> Option<[f64; 4]> {
    use photocraft_engine::transform_cmds as tc;
    let st = app.session.active()?;
    if st.selected_layers().len() < 2 {
        return None;
    }
    if let Some(t) = app.ui.transform.as_ref()
        && !t.layers.is_empty()
        && !t.selection
        && t.target.is_none()
        && t.path.is_none()
    {
        let quad = t.quad_array();
        let content = Homography::rect_to_quad(t.rect_array(), quad).and_then(|h| {
            let mut frames = Vec::new();
            t.layers.iter().filter_map(|&id| st.doc.layer(LayerId(id))).for_each(|l| leaf_frames(&st.doc, l, false, &mut frames));
            let corners: Vec<_> = frames.iter().flat_map(|&[x0, y0, x1, y1]| [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]).collect();
            // A corner behind the horizon of a box dragged inside out maps far off or mirrored: the box's bounds show then.
            let side = h.front_side(t.rect_array());
            if corners.iter().any(|&(x, y)| h.w(x, y) * side <= 0.0) {
                return None;
            }
            corners_box(corners.into_iter().map(|(x, y)| h.apply(x, y)))
        });
        return content.or_else(|| corners_box(quad.into_iter().map(|[x, y]| (x, y)))).map(|b| b.map(f64::round));
    }
    let doc = st.doc.clone();
    let ids = tc::box_targets(&doc, &tc::selection_targets(st));
    let mut joined: Option<[f64; 4]> = None;
    for id in ids {
        let Some(layer) = doc.layer(id) else { continue };
        // A layer with pixels: the frame its own Transform section shows (a shape's path, a soft shape's frame);
        // a group: what it holds.
        let bb = match layer.surface() {
            Some(_) => crate::layer_props_ui::current_frame(app, id),
            None => {
                let r = tc::whole_layer_bounds(&doc, layer);
                (!r.is_empty()).then(|| [r.x0, r.y0, r.x1, r.y1].map(f64::from))
            }
        };
        let Some(bb) = bb.filter(|b| b[2] > b[0] && b[3] > b[1]) else { continue };
        joined = Some(joined.map_or(bb, |j| [j[0].min(bb[0]), j[1].min(bb[1]), j[2].max(bb[2]), j[3].max(bb[3])]));
    }
    joined
}

/// The controls of the active layer by kind. A frame comes before the kind sections. `components`: the Transform
/// of selected path components is already shown, in place of the layer's. `several`: [`several_layers_box`].
/// `invert_page`: where the header's tabs keep an Invert layer's page.
fn layer_body(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer, components: bool, several: Option<[f64; 4]>, invert_page: egui::Id) {
    if let LayerContent::Adjustment(adj) = &layer.content {
        if matches!(adj, photocraft_doc::Adjustment::Invert) {
            invert_properties(app, ui, layer, adj, invert_page);
        } else if tabbed_title(&layer.content).is_some() {
            tabbed_adjustment_properties(app, ui, layer, adj);
        } else {
            adjustment_controls(app, ui, layer.id, adj);
        }
    } else if layer.artboard().is_some() {
        crate::artboard_ui::properties(app, ui, layer);
    } else if layer.frame.is_some() {
        crate::frame_tool::properties(app, ui, layer);
    } else {
        // Transform, Align, the kind's sections and Quick Actions.
        crate::layer_props_ui::properties(app, ui, layer, components, several);
    }
}

/// The page of an Invert layer's Properties: 0, its adjustment page, until the Mask tab is picked.
fn invert_page(ctx: &egui::Context, id: egui::Id) -> usize {
    ctx.data(|data| data.get_temp::<usize>(id)).unwrap_or(0).min(1)
}

/// The width the header's title row keeps for an Invert layer's two icon tabs: a tool button's face, the control
/// height the interface font may have grown, and the tight gap each, the most an icon tab's pitch takes.
fn invert_tabs_room(ui: &egui::Ui) -> f32 {
    StyleCx::with_scoped(ui, &ThemeScope::new(), |cx| 2.0 * (cx.control().height + cx.tokens.space.gap.tight))
}

/// The name and the icon of an Invert layer's tab for `page`: its adjustment page, or its mask page.
fn invert_tab_face(page: usize) -> (&'static str, IconId) {
    if page == 0 { (tl!("Adjustment"), IconId::new("adjustments")) } else { (tl!("Mask"), IconId::new("layer_mask")) }
}

/// An Invert layer's Adjustment and Mask tabs, as icon tabs in `room`, the room the header's title row keeps beside
/// the title (#25754), centred in the row's height. The tabs keep their names for assistive technology and as tooltips.
fn invert_tabs(ui: &mut egui::Ui, room: egui::Rect, page_id: egui::Id) {
    let mut page = invert_page(ui.ctx(), page_id);
    // A strip starts at the top of its room and is one control high: a rect of that height, centred in the row.
    let height = StyleCx::with_scoped(ui, &ThemeScope::new(), |cx| cx.control().height);
    let rect = egui::Rect::from_center_size(room.center(), egui::vec2(room.width(), height));
    // A child of the row: the strip takes no room in the header's flow.
    let mut strip_ui = ui.new_child(egui::UiBuilder::new().id_salt(page_id).max_rect(rect));
    let strip = TabStrip::new(Label::from(tl!("Invert properties"))).kind(TabKind::Icon).shown(page).show_items(&mut strip_ui, &InvertPages, &mut |key, _| {
        let (label, icon) = invert_tab_face(*key);
        Tab::new(Label::from(label)).icon(icon)
    });
    for event in strip.response.events {
        if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
            && let Some(key) = keys.into_iter().last()
        {
            page = key.min(1);
        }
    }
    ui.ctx().data_mut(|data| data.insert_temp(page_id, page));
}

/// Invert's adjustment page has no controls, while its mask page reuses the regular mask editor. The header's tabs
/// ([`invert_tabs`]) pick the page, kept at `page_id`.
fn invert_properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer, adj: &photocraft_doc::Adjustment, page_id: egui::Id) {
    let page = invert_page(ui.ctx(), page_id);
    // These layers' editors are no Vibrance editor: a selection made while one shows is not Auto-Select Parameter's.
    adjustments::answer_selection(app, ui.ctx());
    if page == 0 {
        crate::adjust_editors::layer_editor(app, ui, layer.id, adj);
    } else if layer.mask.is_none() && layer.vector_mask.is_some() {
        crate::mask_props_ui::vector_properties(app, ui, layer);
    } else {
        crate::mask_props_ui::properties(app, ui, layer);
    }
    ui.add_space(6.0);
    super::adjustment_bottom_row::row(app, ui, layer.id, adj);
}

/// The Adjustment and Mask tabs of a Posterize layer: the Adjustment page is the kind's editor, the Mask page the regular
/// mask editor.
fn tabbed_adjustment_properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer, adj: &photocraft_doc::Adjustment) {
    let tab_id = ui.scope_id().with(("posterize-properties-tabs", layer.id.0));
    let mut page = ui.ctx().data(|data| data.get_temp::<usize>(tab_id)).unwrap_or(0).min(1);
    let strip = TabStrip::new(Label::from(tl!("Posterize properties")))
        .kind(TabKind::Text)
        .shown(page)
        .show_items(ui, &InvertPages, &mut |key, _| Tab::new(Label::from(if *key == 0 { tl!("Adjustment") } else { tl!("Mask") })));
    for event in strip.response.events {
        if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
            && let Some(key) = keys.into_iter().last()
        {
            page = key.min(1);
        }
    }
    ui.ctx().data_mut(|data| data.insert_temp(tab_id, page));
    // These layers' editors are no Vibrance editor: a selection made while one shows is not Auto-Select Parameter's.
    adjustments::answer_selection(app, ui.ctx());
    if page == 0 {
        crate::adjust_editors::layer_editor(app, ui, layer.id, adj);
    } else if layer.mask.is_none() && layer.vector_mask.is_some() {
        crate::mask_props_ui::vector_properties(app, ui, layer);
    } else {
        crate::mask_props_ui::properties(app, ui, layer);
    }
    ui.add_space(6.0);
    super::adjustment_bottom_row::row(app, ui, layer.id, adj);
}

/// An adjustment layer's controls: its editor, then the row of icon buttons (clip, view previous state, reset,
/// visibility, delete) the reference application ends them with (#18411).
fn adjustment_controls(app: &mut PhotocraftApp, ui: &mut egui::Ui, id: LayerId, adj: &photocraft_doc::Adjustment) {
    let mark = adjustments::widget_mark(ui);
    crate::adjust_editors::layer_editor(app, ui, id, adj);
    adjustments::auto_select_field(app, ui, adj, mark);
    ui.add_space(6.0);
    super::adjustment_bottom_row::row(app, ui, id, adj);
}

/// The two pages of a pixel, type or smart object layer's Properties, which the header's buttons switch (#31686).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Page {
    /// The layer's own controls.
    Layer,
    /// Its masks' controls.
    Mask,
}

/// The page shown for a layer with page buttons, and whether its vector mask can be edited without its target.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Pages {
    page: Page,
    /// The layer's vector mask has not lost its target since the layer became active: the mask page of a layer with
    /// only a vector mask then edits it without the target (#31385).
    fresh: bool,
}

/// What the panel showed last, kept in egui's temporary data as an Invert layer's page is: the page follows the mask
/// targets until a header button picks one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct PageMemory {
    doc: photocraft_doc::DocId,
    layer: LayerId,
    /// A mask of the layer was the target, and which.
    pixel: bool,
    vector: bool,
    /// The layer had a layer mask, a vector mask.
    masks: (bool, bool),
    pages: Pages,
}

fn page_memory_id() -> egui::Id {
    egui::Id::unique("properties-page-memory")
}

/// Whether `layer`'s Properties have the page buttons: one selected pixel layer that is no frame. Type and smart object
/// layers, adjustment and fill layers, groups, artboards, shapes and several selected layers were not measured and keep
/// the page of their target.
fn page_buttons_for(doc: &photocraft_doc::Document, layer: &Layer, selected: usize) -> bool {
    selected <= 1 && matches!(layer.content, LayerContent::Raster(_)) && layer.frame.is_none() && !crate::doc_props_ui::shows_document(doc, Some(layer.id))
}

/// The page of `layer`, a layer with page buttons, after what happened since the panel last ran:
/// - a mask of the layer became the target: its mask page;
/// - the pixel mask lost the target, or the layer has no mask any more: the layer page;
/// - the vector mask lost the target on the mask page: that page stays, with no mask selected (#31385);
/// - a mask of the layer is gone (deleted or applied): the layer page;
/// - another layer became active: the mask page stays open for a pixel layer with a vector mask (#31385), else the
///   page follows the target as before.
///
/// Running it again in the same frame changes nothing.
fn page_of(app: &PhotocraftApp, ctx: &egui::Context, doc: photocraft_doc::DocId, layer: &Layer, shown: bool) -> Pages {
    let (pixel, vector) = (crate::mask_props_ui::targeted(app, layer), crate::mask_props_ui::vector_targeted(app, layer));
    let follows = if pixel || vector { Page::Mask } else { Page::Layer };
    let memory = ctx.data(|data| data.get_temp::<PageMemory>(page_memory_id())).filter(|m| m.doc == doc);
    let mut pages = match memory {
        None => Pages { page: follows, fresh: true },
        Some(m) if m.layer != layer.id => {
            let stays = m.pages.page == Page::Mask && layer.vector_mask.is_some();
            Pages { page: if stays { Page::Mask } else { follows }, fresh: true }
        }
        Some(m) if (pixel && !m.pixel) || (vector && !m.vector) => Pages { page: Page::Mask, fresh: m.pages.fresh },
        // A mask that was there is gone (deleted or applied), targeted or not: the layer page.
        Some(m) if (m.masks.0 && layer.mask.is_none()) || (m.masks.1 && layer.vector_mask.is_none()) => Pages { page: Page::Layer, fresh: m.pages.fresh },
        Some(m) if m.vector && !vector && !pixel => {
            if shown && m.pages.page == Page::Mask {
                craft::ui::runtime::access::announce(ctx, tl!("No mask selected"), craft::ui::runtime::access::Politeness::Polite);
            }
            Pages { page: m.pages.page, fresh: false }
        }
        Some(m) if m.pixel && !pixel && !vector => Pages { page: Page::Layer, fresh: m.pages.fresh },
        Some(m) => m.pages,
    };
    if layer.mask.is_none() && layer.vector_mask.is_none() {
        pages.page = Page::Layer;
    }
    ctx.data_mut(|data| {
        data.insert_temp(
            page_memory_id(),
            PageMemory { doc, layer: layer.id, pixel, vector, masks: (layer.mask.is_some(), layer.vector_mask.is_some()), pages },
        )
    });
    pages
}

/// A click on a mask thumbnail of `layer` in the Layers panel opens the mask page, also when the mask is the target
/// already and a header button had picked the layer page (#31686). Nothing when the panel last showed another layer:
/// that layer's page is not this click's to change.
pub(super) fn open_mask_page(ctx: &egui::Context, layer: LayerId) {
    pick_page(ctx, Some(layer), Page::Mask);
}

/// Sets the page kept for the layer the panel last showed, when that is `layer` (`None`: whichever it is); nothing
/// without one.
fn pick_page(ctx: &egui::Context, layer: Option<LayerId>, page: Page) {
    ctx.data_mut(|data| {
        if let Some(mut memory) = data.get_temp::<PageMemory>(page_memory_id()).filter(|m| layer.is_none_or(|id| m.layer == id)) {
            memory.pages.page = page;
            data.insert_temp(page_memory_id(), memory);
        }
    });
}

/// The header's page buttons: the layer's, named by its kind, and the mask's while the layer has a mask.
struct PageTabs {
    layer: String,
    icon: IconId,
    mask: bool,
}

impl PageTabs {
    fn face(&self, page: usize) -> (&str, IconId) {
        if page == 0 { (&self.layer, self.icon.clone()) } else { (tl!("Masks"), IconId::new("layer_mask")) }
    }
}

impl DisplayOrder<usize> for PageTabs {
    fn len(&self) -> usize {
        1 + usize::from(self.mask)
    }
    fn key(&self, at: usize) -> usize {
        at
    }
    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.len()).then_some(*key)
    }
    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.face(at).0))
    }
}

impl ItemSource<usize> for PageTabs {}

/// The page buttons as icon tabs in `room`, placed as an Invert layer's are ([`invert_tabs`]): the tab of the page
/// shown is the selected one, and each keeps its name for assistive technology and as its tooltip. A click picks the
/// page for the next frame; it changes no target and runs no command.
fn page_tabs(ui: &mut egui::Ui, room: egui::Rect, tabs: &PageTabs, page: Page) {
    let height = StyleCx::with_scoped(ui, &ThemeScope::new(), |cx| cx.control().height);
    let rect = egui::Rect::from_center_size(room.center(), egui::vec2(room.width(), height));
    let mut strip_ui = ui.new_child(egui::UiBuilder::new().id_salt(page_memory_id()).max_rect(rect));
    let shown = usize::from(page == Page::Mask && tabs.mask);
    let strip = TabStrip::new(Label::from(tl!("Properties pages"))).kind(TabKind::Icon).shown(shown).show_items(&mut strip_ui, tabs, &mut |key, _| {
        let (label, icon) = tabs.face(*key);
        Tab::new(Label::from(label.to_string())).icon(icon)
    });
    for event in strip.response.events {
        if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
            && let Some(key) = keys.into_iter().last()
        {
            pick_page(ui.ctx(), None, if key == 0 { Page::Layer } else { Page::Mask });
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use photocraft_doc::LayerId;

    use super::*;

    /// #25754: each Invert tab shows an icon the app has, and the two pages do not share one.
    #[test]
    fn the_invert_tabs_show_two_different_registered_icons() {
        crate::icons::register();
        let ((adjustment, adjustment_icon), (mask, mask_icon)) = (invert_tab_face(0), invert_tab_face(1));
        for (name, icon) in [(adjustment, &adjustment_icon), (mask, &mask_icon)] {
            assert!(craft::ui::primitives::has_icon(icon), "the {name} tab's icon {icon:?} is registered");
        }
        assert_ne!(adjustment_icon, mask_icon, "the {adjustment} and {mask} tabs show different icons");
    }

    /// #4608: with the Background one of several selected layers (and the active one), Properties
    /// shows the Document properties as before, with Align and Distribute above them, and its buttons
    /// align the selection: the Background stays, the other layer lines up with it.
    #[test]
    fn background_in_a_multiple_selection_keeps_align_and_distribute() {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
        let bg = s.active().unwrap().doc.layers[0].id.0;
        let block = s.execute("layer.new.layer", json!({"name": "Block"})).unwrap()["layer"].as_u64().unwrap();
        s.execute("select.rect", json!({"x": 20, "y": 30, "width": 40, "height": 20})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        // Background alone: the Document properties only.
        s.execute("layer.select", json!({"layer": bg})).unwrap();
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        // The Move tool's options bar has its own Align buttons: a tool without them leaves the Properties panel's the only ones.
        app.ui.tool = crate::state::Tool::Brush;
        let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |_cc| app);
        crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
        h.run_steps(8);
        assert!(h.query_by_label("Align horizontal centers").is_none(), "one layer: Document properties only");
        // The Background is still the active layer once Block joins the selection.
        h.state_mut().run("layer.select", json!({"layer": block, "mode": "add"})).unwrap();
        h.state_mut().run("layer.select", json!({"layer": bg, "mode": "add"})).unwrap();
        h.run_steps(8);
        let st = h.state().session.active().unwrap();
        assert_eq!(st.active_layer, Some(LayerId(bg)));
        assert_eq!(st.selected_layers().len(), 2);
        // Combine Shapes precedes Align in this scrolling pane. Give the click target
        // visible room through the same workspace resize action as a user, rather than
        // clicking a node whose unscrolled bounds can fall over the Layers pane.
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "ui.dock", json!({"action": {"ResizeGroup": {"panel": "properties", "height": 300.0}}})).unwrap();
        h.run_steps(4);
        let pane = h.get_by_role_and_label(Role::TabPanel, "Properties").rect();
        let align = h.get_by_role_and_label(Role::Button, "Align horizontal centers");
        assert!(pane.contains_rect(align.rect()), "the actual Align button {:?} must be inside the visible Properties pane {pane:?}", align.rect());
        align.click();
        h.run_steps(4);
        let st = h.state().session.active().unwrap();
        let b = st.doc.layer(LayerId(block)).unwrap().surface().unwrap().content_bounds();
        assert_eq!((b.x0 + b.x1) / 2, 150, "centred on the Background, which spans the canvas: {b:?}");
        assert_eq!(b.y0, 30, "only horizontally");
    }
}

#[cfg(test)]
#[path = "page_buttons_tests.rs"]
mod page_buttons_tests;

#[cfg(test)]
#[path = "vector_mask_page_target_tests.rs"]
mod vector_mask_page_target_tests;
