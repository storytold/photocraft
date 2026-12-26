//! The Layers panel's view of the session for craft-layers' `LayersPanel`: `PhotoLayers` (the
//! `LayerTree` over the active document), `PhotoThumbs` (its thumbnails), the settings and filter
//! conversions, and the row menus as entries.

use photocraft_engine::link_watch::LinkWatchExt;
use std::collections::HashSet;
use std::sync::Arc;

use craft::behavior::IconId;
use craft::imaging::ui::adjust::AdjustmentKind;
use craft::layers::ui::filter::{EffectKind, FilterBy, FilterKind, LayerAttribute, LayerFilter, SmartKind, SmartSource};
use craft::layers::ui::panel::{LayerMove, LayerPosition, MenuTarget};
use craft::layers::ui::thumbs::{LayerThumb, LayerThumbKind, ThumbContents};
use craft::layers::ui::tree::{
    BlendIcon, LayerInfo, LayerKind, LayerLocks, LayerPart, LayerProperties, LayerRowKey, LayerSelection, LayerTree, LayersFooterState, MaskInfo, SubRow,
    SubRowGroup, SubRows, ThumbBadge,
};
use craft::theme::LabelColor as UiLabel;
use craft::ui::contract::{Entry, MemoProps, PlainData, ReorderMove, Tracked};
use craft::ui::list::{LabelUnderline, ThumbAspect, ThumbSize};
use craft::ui::menu::MenuRow;
use craft::ui::patterns::blend_keys::{BlendKeyEntry, blend_entries};
use craft::ui::primitives::IconSpec;
use craft::ui::primitives::textures::{Revision, ThumbRender, ThumbRequest, ThumbSource, thumb_image};
use craft::ui::runtime::env::Label;
use craft::ui::style::StyleCx;
use photocraft_color::convert::{linear_to_srgb, srgb_to_linear};
use photocraft_color::{BlendMode, ColorMode, SampleType};
use photocraft_compose::Buffer;
use photocraft_doc::text::Orientation;
use photocraft_doc::{Adjustment, Document, Effect, Fill, LabelColor, Layer, LayerContent, LayerId, TextLayer};
use photocraft_engine::DocState;
use photocraft_engine::display_color::CanvasDisplay;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::smart_ui::MenuOn;

const SOLID_COLOR: &str = "layer.newFillLayer.solidColor";
const GRADIENT_FILL: &str = "layer.newFillLayer.gradient";

/// The fill layers the footer's new-adjustment menu lists under its adjustments.
const FOOTER_FILLS: [&str; 3] = [SOLID_COLOR, GRADIENT_FILL, "layer.newFillLayer.pattern"];

/// The adjustment layers the footer's new-adjustment menu lists, each as its command id, label and icon: the
/// Adjustments panel's kinds, Clarity and Dehaze and Grain. A RAW Develop layer is made by command only until the RAW
/// Develop window edits it (#1755).
fn footer_adjustments() -> impl Iterator<Item = (&'static str, &'static str, IconId)> {
    const ADJUSTMENT_PREFIX: &str = "layer.newAdjustmentLayer.";
    photocraft_engine::command_specs().iter().filter_map(|c| {
        let key = c.id.strip_prefix(ADJUSTMENT_PREFIX)?;
        let icon = adjustment_key_icon(key)?;
        Some((c.id, c.label, icon))
    })
}

/// The footer's new-adjustment menu commands the active document refuses, which the menu greys, each with why
/// (#26481).
fn footer_refused(app: &PhotocraftApp) -> Vec<(&'static str, String)> {
    footer_adjustments()
        .map(|(id, ..)| id)
        .chain(FOOTER_FILLS)
        .filter(|id| !crate::menus::is_enabled(app, id))
        .map(|id| (id, crate::shortcut_dispatch::disabled_reason(app, id)))
        .collect()
}

/// The blend mode a panel key names.
pub(crate) fn blend_of(key: &str) -> Option<BlendMode> {
    photocraft_engine::commands::parse_blend(key)
}

/// A document label colour as the framework's (`None` for none), matched by name.
pub(crate) fn ui_label(c: LabelColor) -> Option<UiLabel> {
    Some(match c {
        LabelColor::None => return None,
        LabelColor::Red => UiLabel::Red,
        LabelColor::Orange => UiLabel::Orange,
        LabelColor::Yellow => UiLabel::Yellow,
        LabelColor::Green => UiLabel::Green,
        LabelColor::Blue => UiLabel::Blue,
        LabelColor::Violet => UiLabel::Violet,
        LabelColor::Gray => UiLabel::Gray,
        LabelColor::Seafoam => UiLabel::Seafoam,
        LabelColor::Indigo => UiLabel::Indigo,
        LabelColor::Magenta => UiLabel::Magenta,
        LabelColor::Fuchsia => UiLabel::Fuchsia,
    })
}

/// The document label colour of a framework one.
pub(crate) fn doc_label(c: Option<UiLabel>) -> LabelColor {
    LabelColor::ALL.into_iter().find(|l| ui_label(*l) == c).unwrap_or(LabelColor::None)
}

fn effect_kind(e: &Effect) -> Option<EffectKind> {
    Some(match e {
        Effect::BevelEmboss(_) => EffectKind::BevelEmboss,
        Effect::Stroke(_) => EffectKind::Stroke,
        Effect::InnerShadow(_) => EffectKind::InnerShadow,
        Effect::InnerGlow(_) => EffectKind::InnerGlow,
        Effect::Satin(_) => EffectKind::Satin,
        Effect::ColorOverlay { .. } | Effect::GradientOverlay { .. } | Effect::PatternOverlay { .. } => EffectKind::Overlay,
        Effect::OuterGlow(_) => EffectKind::OuterGlow,
        Effect::DropShadow(_) => EffectKind::DropShadow,
        #[allow(unreachable_patterns)]
        _ => return None,
    })
}

/// The Smart Filter row selected on its own, while its smart object is active and the row is listed in the Layers
/// panel in front: a row nobody sees highlighted (the panel closed, minimized or behind another tab) is not selected.
pub(crate) fn listed_filter(app: &PhotocraftApp) -> Option<crate::smart_ui::FilterDrag> {
    if !super::panel_docking::is_front(app, "layers") {
        return None;
    }
    let st = app.session.active()?;
    let picked = crate::smart_ui::selected(&app.smart_filter_picks, &st.doc, st.active_layer);
    PhotoLayers::new(app, st, crate::layer_filter_ui::listing(&app.ui), false, picked).selected_filter()
}

/// What the Layers panel's model is built from ([`PhotoLayers::new`]): the document as the session tracks it, whose
/// revision moves with every change to it, view state included, and the app's answers for its rows.
#[derive(MemoProps)]
struct LayersFacts<'a> {
    doc: &'a Tracked<DocState>,
    filter: &'a LayerFilter,
    #[memo_props(hash = "craft-layers part: a fieldless enum")]
    target: LayerPart,
    mask_target: bool,
    vector_mask_target: bool,
    new_layer_enabled: bool,
    /// The footer menu's commands the active document refuses ([`footer_refused`]).
    footer_refused: Vec<(&'static str, String)>,
    link_enabled: bool,
    #[memo_props(hash = "a plain model id")]
    hovered: Option<LayerId>,
    working_text: Option<u64>,
    /// The missing linked files of the open documents (the Smart Object filter).
    missing: craft::ui::contract::Revision,
    /// The out-of-date linked files a look or an open found (the Smart Object filter, #18180).
    out_of_date: craft::ui::contract::Revision,
    /// The shared text engine's fonts, `None` while the installed-font scan runs (the missing-font warnings).
    fonts: Option<u64>,
    /// Preferences › Interface › Show Simplified Right Click And Flyout Menus.
    simplified_menus: bool,
    foreign_drag: bool,
    picked: Option<crate::smart_ui::FilterDrag>,
    no_thumbnails: bool,
    /// [`PhotoLayers::pixel_stretch`].
    pixel_stretch: u32,
    /// The Layer Style dialog's live preview document, by address (it is replaced, never changed in place): the
    /// panel's Opacity, Fill and blending badge follow it (#14861).
    live: Option<usize>,
}

/// The id the Layers panel's model is derived under.
pub(crate) fn model_id() -> egui::Id {
    egui::Id::unique("photocraft-layers-model")
}

/// The value the Layers panel's model is derived as: `None` while no document is open.
pub(crate) type Model = Option<Tracked<PhotoLayers>>;

/// The Layers panel's model of the active document `st`, derived from what it is built from: built again only when
/// one of [`LayersFacts`] changed. A new build is a new `Tracked`, so the panel's key moves exactly then. It is always
/// `Some`.
pub(crate) fn model(
    app: &PhotocraftApp,
    st: &Tracked<DocState>,
    filter: &LayerFilter,
    foreign_drag: bool,
    picked: Option<crate::smart_ui::FilterDrag>,
) -> Arc<Model> {
    let fonts = photocraft_text::try_shared().map(|_| photocraft_text::fonts::shared_generation());
    // The font scan ends on its own thread and wakes nobody: look again soon, so an idle window shows the
    // missing-font warnings once it can tell (#18326).
    if fonts.is_none() && photocraft_engine::type_extra_cmds::has_type_layers(&st.doc) {
        craft::ui::runtime::frame::request_repaint_after(app.ctx(), 0.5);
    }
    let facts = LayersFacts {
        doc: st,
        filter,
        target: edit_target(app, st),
        mask_target: app.ui.mask_target,
        vector_mask_target: app.ui.vector_mask_target,
        new_layer_enabled: app.session.is_enabled("layer.new.layer"),
        footer_refused: footer_refused(app),
        link_enabled: app.session.is_enabled("layer.linkLayers"),
        hovered: app.canvas_hover_layer,
        working_text: working_text(app),
        missing: app.session.missing_links_revision(),
        out_of_date: app.session.out_of_date_links_revision(),
        fonts,
        simplified_menus: app.session.prefs().interface.simplified_layer_menus,
        foreign_drag,
        picked,
        no_thumbnails: no_thumbnails(app),
        pixel_stretch: app.ui.view.display_aspect().to_bits(),
        live: crate::layer_style::live_document(app, st.doc.id).map(|d| Arc::as_ptr(&d) as usize),
    };
    craft::ui::runtime::derived::derived(app.ctx(), model_id(), &facts, || Some(Tracked::new(PhotoLayers::new(app, st, filter, foreign_drag, picked))))
}

/// Derives the model as `None` while no document is open: the kept model, which holds the document it showed, is
/// replaced in the pass that finds the document gone.
pub(crate) fn no_model(app: &PhotocraftApp) {
    let _ = craft::ui::runtime::derived::derived(app.ctx(), model_id(), &(), || Model::None);
}

/// Text being edited through the mask preview is omitted from the Layers panel.
fn working_text(app: &PhotocraftApp) -> Option<u64> {
    app.ui.text_edit.as_ref().filter(|ed| ed.mask).map(|ed| ed.layer).or_else(|| {
        let document = app.session.active_index()?;
        crate::type_tool::special_mode_mask_layer(app, document).map(|id| id.0)
    })
}

/// The part of the active layer edits go to ([`LayerTree::selection`]).
fn edit_target(app: &PhotocraftApp, st: &DocState) -> LayerPart {
    let ui = &app.ui;
    match st.active_layer.and_then(|id| st.doc.layer(id)) {
        Some(l) if l.frame.is_some() => match crate::frame_tool::target(app, l) {
            crate::frame_tool::Target::Frame => LayerPart::FrameShape,
            crate::frame_tool::Target::Content => LayerPart::FrameContent,
            crate::frame_tool::Target::Both => LayerPart::Pixels,
        },
        Some(l) if ui.filter_mask_target == Some(l.id.0) && app.filter_mask_targeted() => LayerPart::FilterMask,
        Some(l) if ui.vector_mask_target && l.vector_mask.is_some() => LayerPart::VectorMask,
        Some(l) if ui.mask_target && l.mask.is_some() => LayerPart::LayerMask,
        _ => LayerPart::Pixels,
    }
}

/// The Layers panel's model of the active document: the document, the parts of its state the rows show and what the
/// app decides for them (the edit target, the hovered layer, the filter's answers). Plain data: the panel holds it in a
/// `Tracked`, derived from [`LayersFacts`] ([`model`]).
#[derive(Clone, PlainData)]
pub(crate) struct PhotoLayers {
    doc: Arc<Document>,
    active_layer: Option<LayerId>,
    selected: Vec<LayerId>,
    /// The set the filter's Selected type lists (#10882, `DocState::isolated_layers`).
    isolated_layers: Vec<LayerId>,
    fx_collapsed: Vec<LayerId>,
    #[plain_data(assume = "craft-layers filter: plain values and strings")]
    filter: LayerFilter,
    /// The part edits go to ([`LayerTree::selection`]).
    target: LayerPart,
    mask_target: bool,
    vector_mask_target: bool,
    /// The active pixel layer's mask is shown alone in black and white (`view.layerMask
    /// {mode:"gray"}`) in an RGB document: the panel's blend mode, Opacity and Fill are greyed, as
    /// in Photoshop (#19801). Groups, other layer kinds, a disabled mask and other colour modes were
    /// not measured and keep their fields live.
    mask_shown_alone: bool,
    new_layer_enabled: bool,
    /// The footer menu's commands the active document refuses ([`footer_refused`]).
    footer_refused: Vec<(&'static str, String)>,
    link_enabled: bool,
    hovered: Option<LayerId>,
    /// A Type Mask session's working text, which the panel never lists.
    working_text: Option<u64>,
    /// The empty layers, while the filter is Attribute Empty or Not Empty.
    empty: Option<Arc<HashSet<LayerId>>>,
    /// The missing linked files of the active document.
    missing: HashSet<String>,
    /// The active document's linked files that changed since its layers last read them (#18180).
    out_of_date: HashSet<String>,
    /// The files embedded in an opened PSD: PSD import keeps
    /// their uuids as `Linked` paths ([`photocraft_io::linked::embedded_uuids`]).
    psd_embedded: HashSet<String>,
    /// The library graphics an opened PSD links to: PSD import keeps their uuids as `Linked` paths too
    /// ([`photocraft_io::linked::library_uuids`]). They are neither linked locally nor missing (#18654).
    psd_library: HashSet<String>,
    /// The type layers that use a font that is not installed; none while the installed-font scan runs.
    missing_fonts: HashSet<LayerId>,
    /// Preferences › Interface › Show Simplified Right Click And Flyout Menus.
    simplified_menus: bool,
    /// A layer drag from another document (a transfer) is under way: rows take no drop.
    foreign_drag: bool,
    /// The Smart Filter row selected on its own, as stored ([`crate::smart_ui::selected`]).
    picked: Option<crate::smart_ui::FilterDrag>,
    /// The rows show no thumbnails: each layer's kind glyph stands in for its thumbnail (#23461).
    no_thumbnails: bool,
    /// The bits of the view's horizontal pixel stretch (`ViewOptions::display_aspect`), which pixel layers' thumbnails take.
    pixel_stretch: u32,
    /// The Layer Style dialog's live preview of the document while Preview is on: the panel's Opacity, Fill and
    /// blending badge follow it before OK (#14861).
    #[plain_data(assume = "the document is replaced, never changed in place, while an Arc to it is shared")]
    live: Option<Arc<Document>>,
}

impl PhotoLayers {
    pub(crate) fn new(app: &PhotocraftApp, st: &DocState, filter: &LayerFilter, foreign_drag: bool, picked: Option<crate::smart_ui::FilterDrag>) -> Self {
        let empty = match (filter.by, filter.attribute) {
            (FilterBy::Attribute, LayerAttribute::Empty | LayerAttribute::NotEmpty) => crate::layer_filter_ui::attribute::empty_layers(app),
            _ => None,
        };
        // Read both whatever the filter is: the model outlives a switch from Kind to Smart Object, and
        // would otherwise hide the PSD-embedded and missing rows (and clear their selection) until a rebuild.
        let missing = app.session.missing_links();
        let out_of_date = app.session.out_of_date_links();
        let psd_embedded = photocraft_io::linked::embedded_uuids(&st.doc.metadata);
        let psd_library = photocraft_io::linked::library_uuids(&st.doc.metadata);
        let missing_fonts = photocraft_engine::type_extra_cmds::try_layers_with_missing_fonts(&st.doc).unwrap_or_default().into_iter().collect();
        let ui = &app.ui;
        let target = edit_target(app, st);
        Self {
            doc: Arc::clone(&st.doc),
            active_layer: st.active_layer,
            selected: st.selected_layers().to_vec(),
            isolated_layers: st.isolated_layers.clone(),
            fx_collapsed: st.fx_collapsed.clone(),
            filter: crate::layer_filter_ui::listing(ui).clone(),
            target,
            mask_target: ui.mask_target,
            vector_mask_target: ui.vector_mask_target,
            mask_shown_alone: st.doc.mode == ColorMode::Rgb
                && photocraft_engine::mask_view_cmds::current(st).is_some_and(|v| {
                    !v.filter
                        && v.mode == photocraft_engine::mask_view_cmds::MaskViewMode::Gray
                        && st.doc.layer(v.layer).is_some_and(|l| matches!(l.content, LayerContent::Raster(_)) && l.mask.as_ref().is_some_and(|m| m.enabled))
                }),
            new_layer_enabled: app.session.is_enabled("layer.new.layer"),
            footer_refused: footer_refused(app),
            link_enabled: app.session.is_enabled("layer.linkLayers"),
            hovered: app.canvas_hover_layer,
            working_text: working_text(app),
            empty,
            missing,
            out_of_date,
            psd_embedded,
            psd_library,
            missing_fonts,
            simplified_menus: app.session.prefs().interface.simplified_layer_menus,
            foreign_drag,
            picked,
            no_thumbnails: no_thumbnails(app),
            pixel_stretch: app.ui.view.display_aspect().to_bits(),
            live: crate::layer_style::live_document(app, st.doc.id),
        }
    }

    /// `l` as the Layer Style dialog's live preview has it while Preview is on, else `l` (#14861).
    fn live_layer<'a>(&'a self, l: &'a Layer) -> &'a Layer {
        self.live.as_deref().and_then(|d| d.layer(l.id)).unwrap_or(l)
    }

    fn doc(&self) -> &Document {
        &self.doc
    }

    fn layer(&self, id: &LayerId) -> Option<&Layer> {
        self.doc.layer(*id)
    }

    /// The layer whose blend mode, Opacity, Fill and locks the panel shows: the topmost selected one, whichever was
    /// clicked last (#31406).
    fn shown_layer(&self) -> Option<&Layer> {
        // The selection runs bottom to top, except that a group comes before the layers in it and stands above them.
        let mut shown = *self.selected.last()?;
        let mut at = self.parent(&shown);
        while let Some(group) = at {
            if self.selected.contains(&group) {
                shown = group;
            }
            at = self.parent(&group);
        }
        self.layer(&shown)
    }

    /// The layers a property edit changes: every selected layer with the active one among them,
    /// the Background left out of a several-layer change (#5856), else the active one.
    pub(crate) fn targets(&self) -> Vec<LayerId> {
        let Some(active) = self.active_layer else { return Vec::new() };
        let selection = self.selected.clone();
        if selection.len() > 1 && selection.contains(&active) {
            selection.iter().copied().filter(|id| !self.doc().is_background(*id)).collect()
        } else {
            vec![active]
        }
    }

    /// The locks no target takes, whose buttons are greyed (#32061): the pixel locks where no target holds pixels of its
    /// own, and Lock position on groups. Artboards and frames keep every lock.
    fn locks_not_applicable(&self) -> LayerLocks {
        let (mut pixels, mut position) = (false, false);
        for l in self.targets().iter().filter_map(|id| self.layer(id)) {
            let board = l.artboard().is_some() || l.frame.is_some();
            pixels |= board || matches!(l.content, LayerContent::Raster(_));
            position |= board || !l.is_group();
        }
        let mut locks = LayerLocks::default();
        locks.transparency = !pixels;
        locks.pixels = !pixels;
        locks.position = !position;
        locks
    }

    /// The selected Smart Filter row, while its smart object is the active layer and its row is
    /// listed: Delete removes it.
    pub(crate) fn selected_filter(&self) -> Option<crate::smart_ui::FilterDrag> {
        let picked = self.picked?;
        let layer = LayerId(picked.0);
        let filter = &self.filter;
        // A filter that lists what closed groups hold shows the row in one too.
        if !(filter.active() && filter.lists_closed_contents()) {
            let mut at = Some(layer);
            while let Some(id) = at {
                at = self.parent(&id);
                if at.is_some_and(|p| !self.is_open(&p)) {
                    return None;
                }
            }
        }
        (self.sub_rows_open(&layer, SubRowGroup::Effects) && (!filter.active() || self.listed(&layer, filter))).then_some(picked)
    }

    fn smart_filter_count(&self, id: &LayerId) -> usize {
        smart_filter_count(self.doc(), id)
    }
}

/// The badge in the corner of `l`'s thumbnail: what tells a smart object, a shape or a video layer from a pixel layer.
fn thumb_badge(l: &Layer) -> Option<ThumbBadge> {
    match l.content {
        LayerContent::Smart(_) => Some(ThumbBadge::SmartObject),
        LayerContent::Shape(_) => Some(ThumbBadge::Shape),
        _ if l.video.is_some() => Some(ThumbBadge::Video),
        _ => None,
    }
}

/// What the Background's lock means, after its "Unlock Background": it keeps the layer in place and opaque, and its
/// pixels still take paint unless the user also locked them (#6740). In a Multichannel document whose image is only
/// in the ink channels, the row takes no paint at all (`ink_background_refusal`): the hint sends the user to a channel.
fn background_lock_hint(locks: &photocraft_doc::Locks, inks_only: bool) -> String {
    let words = if inks_only {
        tl!("position and transparency are locked; the image is in the channels, so target a channel to edit it. Unlocking makes it a normal layer.")
    } else if locks.pixels || locks.all {
        tl!("position, transparency and pixels are locked. Unlocking makes it a normal layer.")
    } else {
        tl!("position and transparency are locked; its pixels can still be painted. Unlocking makes it a normal layer.")
    };
    words.to_string()
}

fn smart_filter_count(doc: &Document, id: &LayerId) -> usize {
    match doc.layer(*id).map(|l| &l.content) {
        Some(LayerContent::Smart(sm)) => sm.smart_filters.len(),
        _ => 0,
    }
}

/// The document index of the Smart Filter shown `row`-th from the top of `id`'s rows (the stack
/// lists the last filter first); the same conversion turns an index back into its row.
pub(crate) fn filter_index(doc: &Document, id: &LayerId, row: usize) -> Option<usize> {
    smart_filter_count(doc, id).checked_sub(1)?.checked_sub(row)
}

/// The blend list in the current language, with its separators: `group` adds Pass Through first, and a `current` mode
/// the list lacks is added last.
fn listed_blend_modes(group: bool, current: &str) -> Vec<Entry<String>> {
    static CACHE: crate::i18n::LangCache<(bool, BlendMode), Vec<Entry<String>>> = crate::i18n::LangCache::new();
    let current = BlendMode::from_key(current).or_else(|| blend_of(current)).unwrap_or(BlendMode::Normal);
    let current = if current.has_psd_equivalent() { BlendMode::Normal } else { current };
    CACHE.get_or_build((group, current), || {
        // `blend_entry` makes the layer's own extra mode (Reflect, Negation...) head a group of its own.
        let modes: Vec<BlendKeyEntry<BlendMode>> = super::layers::blend_options(group, current).into_iter().map(|(m, _)| super::blend_entry(m, m)).collect();
        blend_entries(&modes, |mode| Label::from(tl!(mode.key.label()).to_string()))
            .into_iter()
            .map(|entry| match entry.value() {
                Some(mode) => {
                    let keyed = Entry::new(mode.key().to_string(), entry.label().clone());
                    match entry.icon_spec() {
                        Some(icon) => keyed.icon(icon.clone()),
                        None => keyed,
                    }
                }
                None => Entry::separator(),
            })
            .collect()
    })
}

impl LayerTree for PhotoLayers {
    type Id = LayerId;

    fn children(&self, parent: Option<&LayerId>) -> Vec<LayerId> {
        let list: &[Layer] = match parent {
            None => &self.doc().layers,
            Some(id) => self.layer(id).filter(|l| l.frame.is_none()).and_then(Layer::children).unwrap_or_default(),
        };
        list.iter().rev().filter(|l| Some(l.id.0) != self.working_text).map(|l| l.id).collect()
    }

    fn parent(&self, id: &LayerId) -> Option<LayerId> {
        self.doc().layers.index().parent(*id)
    }

    fn is_open(&self, id: &LayerId) -> bool {
        matches!(self.layer(id).map(|l| &l.content), Some(LayerContent::Group(g)) if g.expanded)
    }

    fn sub_rows_open(&self, id: &LayerId, _group: SubRowGroup) -> bool {
        !self.fx_collapsed.contains(id)
    }

    fn info(&self, id: &LayerId) -> LayerInfo {
        let doc = self.doc();
        let index = doc.layers.index();
        let Some(l) = index.path(*id).and_then(|path| doc.layer_at(path)) else { return LayerInfo::new(String::new(), LayerKind::Pixel) };
        let kind = if l.frame.is_some() {
            LayerKind::Frame
        } else if l.artboard().is_some() {
            LayerKind::Artboard
        } else {
            match &l.content {
                LayerContent::Raster(_) => LayerKind::Pixel,
                LayerContent::Group(_) => LayerKind::Group,
                // A filter layer works on what is beneath it, as an adjustment layer does.
                LayerContent::Adjustment(_) | LayerContent::Filter(_) => LayerKind::Adjustment,
                LayerContent::Fill(_) => LayerKind::Fill,
                LayerContent::Text(_) => LayerKind::Text,
                LayerContent::Shape(_) => LayerKind::Shape,
                LayerContent::Smart(_) => LayerKind::SmartObject,
            }
        };
        // An Indexed Color document's Background row reads "Index" in italics; the stored name stays (#16763).
        let index_row = doc.mode == ColorMode::Indexed && doc.is_background(l.id);
        let mut info = LayerInfo::new(if index_row { tl!("Index").to_string() } else { l.name.clone() }, kind);
        info.italic = doc.is_background(l.id);
        info.visible = l.visible;
        // Drawing only: an untagged row takes its nearest tagged ancestor group's colour (#18280).
        // `document.inspect` and the colour filter still read the layer's own tag.
        info.label = ui_label(l.label)
            .or_else(|| std::iter::successors(index.parent(*id), |p| index.parent(*p)).find_map(|p| self.layer(&p).and_then(|g| ui_label(g.label))));
        let mut locks = LayerLocks::default();
        locks.transparency = l.locks.transparency;
        locks.pixels = l.locks.pixels;
        locks.position = l.locks.position;
        locks.artboard = l.locks.artboard;
        locks.all = l.locks.all;
        info.locks = locks;
        // Keep the header's lock buttons on the layer's own flags. The row separately shows
        // the locks supplied by any enclosing group, including above an unlocked subgroup.
        info.inherited_lock = index.parent(*id).is_some_and(|parent| doc.effective_locks(parent).any());
        info.description = info.inherited_lock.then(|| tl!("Locked by group").to_string());
        info.background = doc.is_background(l.id);
        // The Background's lock is partial and a click on it makes a normal layer: its lock says so, so the icon does
        // not read as a full lock while the brush still paints (#6740).
        info.lock_hint = info.background.then(|| background_lock_hint(&l.locks, doc.is_multichannel_inks_only()));
        info.renamable = !info.background;
        info.clipped = l.clipped;
        // A clipping base, an unclipped layer with the layer directly above it clipped, has its name underlined (#20352).
        let siblings: &[Layer] = match index.parent(*id) {
            Some(p) => self.layer(&p).and_then(Layer::children).unwrap_or_default(),
            None => &doc.layers,
        };
        let above = siblings.iter().position(|s| s.id == *id).and_then(|i| siblings.get(i + 1));
        if !l.clipped && above.is_some_and(|a| a.clipped) {
            info.underline = LabelUnderline::Solid;
        }
        info.linked = l.link_group.is_some();
        info.blend_key = l.blend.key().to_string();
        info.blend_label = (!matches!(l.blend, BlendMode::Normal | BlendMode::PassThrough)).then(|| tl!(l.blend.label()).to_string());
        // The mode's group glyph sits before the label and stays when a narrow panel drops it (#18374).
        info.blend_icon = info.blend_label.is_some().then(|| {
            let group = super::BlendGroup::of(l.blend);
            BlendIcon::new(group.icon(), group.name())
        });
        info.effect_kinds = l.effects.items.iter().filter(|e| e.enabled()).filter_map(effect_kind).collect();
        let blended = self.live_layer(l);
        info.advanced_blending = blended.excluded_channels != 0 || blended.advanced != Default::default() || !blended.blend_if.is_default();
        if let LayerContent::Smart(sm) = &l.content {
            // A file embedded in an opened PSD keeps its uuid as a `Linked` path: it reads as embedded (#23667).
            info.smart = Some(match &sm.source {
                photocraft_doc::SmartSource::Linked { path } if !self.psd_embedded.contains(path) => SmartSource::Linked,
                _ => SmartSource::Embedded,
            });
            info.has_smart_filters = !sm.smart_filters.is_empty();
            info.smart_filters_enabled = sm.filters_enabled;
        }
        // Smart objects, shape and video layers show their pixels as any layer does; only the badge tells them apart
        // (#4584, #20359). A frame's badge is its content's, on the content cell (#20356).
        info.thumb_badge = match l.frame {
            Some(_) => l.children().and_then(<[Layer]>::first).and_then(thumb_badge),
            None => thumb_badge(l),
        };
        // A type layer set in a font that is not installed: a warning triangle on its T thumbnail, which the row's
        // description names as well (#18326).
        if info.thumb_badge.is_none() && self.missing_fonts.contains(id) {
            info.thumb_badge = Some(ThumbBadge::MissingFont);
        }
        // Each adjustment shows its own glyph, the one its Adjustments panel button has (#9038).
        if let LayerContent::Adjustment(adj) = &l.content {
            info.icon = adjustment_icon(adj);
        }
        if let Some(m) = &l.mask {
            info.masks.push(MaskInfo::new(LayerPart::LayerMask, m.enabled, m.linked));
        }
        // A frame's vector mask is its own shape, which the frame cell shows: the row has no cell for it (#20356).
        if let Some(m) = l.vector_mask.as_ref().filter(|_| l.frame.is_none()) {
            info.masks.push(MaskInfo::new(LayerPart::VectorMask, m.enabled, m.linked));
        }
        info.has_effects = !l.effects.items.is_empty();
        // The missing font's warning sits on the thumbnail, not at the row's end (#20410); with No Thumbnails there is
        // no thumbnail to carry it, so the row-end warning stays the visible sign there.
        info.warning = crate::layer_row_ui::unsupported_key(l)
            .map(|key| crate::i18n::fmt(tl!("Not rendered: this adjustment ({key}) is kept as imported."), &[("key", key)]))
            .or_else(|| (self.no_thumbnails && self.missing_fonts.contains(id)).then(|| tl!("This layer uses a font that is not installed.").to_string()));
        info.thumb_loads_selection = !info.background;
        info
    }

    fn listed(&self, id: &LayerId, filter: &LayerFilter) -> bool {
        let Some(l) = self.layer(id) else { return false };
        match filter.by {
            // A fill lists under no Kind button, except a solid colour with a vector mask: a shape.
            FilterBy::Kind if matches!(l.content, LayerContent::Fill(_)) => {
                matches!(l.content, LayerContent::Fill(Fill::Solid(_))) && l.vector_mask.is_some() && filter.kinds.contains(&FilterKind::Shape)
            }
            FilterBy::Attribute if matches!(filter.attribute, LayerAttribute::Empty | LayerAttribute::NotEmpty) => {
                let empty = self.empty.as_ref().is_some_and(|set| set.contains(id));
                empty == (filter.attribute == LayerAttribute::Empty)
            }
            FilterBy::SmartObject => match &l.content {
                LayerContent::Smart(sm) => filter.smart.iter().any(|k| match (k, &sm.source) {
                    (SmartKind::Embedded, photocraft_doc::SmartSource::Linked { path }) => self.psd_embedded.contains(path),
                    (_, photocraft_doc::SmartSource::Linked { path }) if self.psd_embedded.contains(path) => false,
                    // Linked to a library graphic: listed by the library button only, not as linked locally, missing or
                    // embedded (#18654).
                    (SmartKind::Library, photocraft_doc::SmartSource::Linked { path }) => self.psd_library.contains(path),
                    (_, photocraft_doc::SmartSource::Linked { path }) if self.psd_library.contains(path) => false,
                    // A missing file lists only as missing; an out-of-date one only as out of date (#18180).
                    (SmartKind::Linked, photocraft_doc::SmartSource::Linked { path }) => !self.missing.contains(path) && !self.out_of_date.contains(path),
                    (SmartKind::OutOfDate, photocraft_doc::SmartSource::Linked { path }) => !self.missing.contains(path) && self.out_of_date.contains(path),
                    (SmartKind::Missing, photocraft_doc::SmartSource::Linked { path }) => self.missing.contains(path),
                    (SmartKind::Embedded, photocraft_doc::SmartSource::Embedded { .. }) => true,
                    _ => false,
                }),
                _ => false,
            },
            FilterBy::Selected => crate::layer_filter_ui::selected::lists(&self.filter, &self.isolated_layers, &self.selected, self.doc(), id),
            // The colour filter reads the layer's own tag, not the colour an untagged row is drawn in (#18280).
            FilterBy::Color => ui_label(l.label) == filter.color,
            _ => filter.lists(self, id),
        }
    }

    fn selection(&self) -> LayerSelection<LayerId> {
        let mut selection = LayerSelection::new(self.selected.clone(), self.active_layer, self.target);
        selection.sub_row = self.selected_filter().and_then(|(layer, index)| {
            let id = LayerId(layer);
            let row = match index {
                Some(i) => Some(self.smart_filter_count(&id).checked_sub(1)?.checked_sub(i)?),
                None => None,
            };
            Some(LayerRowKey::Filters(id, row))
        });
        selection
    }

    fn sub_rows(&self, id: &LayerId, group: SubRowGroup) -> Option<SubRows> {
        let l = self.layer(id)?;
        match group {
            SubRowGroup::Effects => {
                if l.effects.items.is_empty() {
                    return None;
                }
                let mut header = SubRow::new(tl!("Effects"));
                header.on = l.effects.enabled;
                let items = l
                    .effects
                    .items
                    .iter()
                    .map(|e| {
                        let mut row = SubRow::new(tl!(e.label()));
                        row.on = e.enabled();
                        row
                    })
                    .collect();
                Some(SubRows::new(header, items))
            }
            SubRowGroup::SmartFilters => {
                let LayerContent::Smart(sm) = &l.content else { return None };
                if sm.smart_filters.is_empty() {
                    return None;
                }
                let mut header = SubRow::new(tl!("Smart Filters"));
                header.on = sm.filters_enabled;
                header.mask = true;
                let items = sm
                    .smart_filters
                    .iter()
                    .rev()
                    .map(|f| {
                        let mut row = SubRow::new(crate::smart_ui::filter_label(f));
                        row.on = f.visible;
                        row.options = true;
                        row
                    })
                    .collect();
                Some(SubRows::new(header, items))
            }
            _ => None,
        }
    }

    fn properties(&self) -> Option<LayerProperties> {
        let l = self.shown_layer()?;
        let mut p = LayerProperties::new(l.blend.key().to_string());
        // Pass Through is a group's mode: offered only when every target is a group.
        p.group = self.targets().iter().all(|id| self.layer(id).is_some_and(Layer::is_group));
        let shown = self.live_layer(l);
        p.opacity = f64::from(shown.opacity) * 100.0;
        p.fill = f64::from(shown.fill_opacity) * 100.0;
        p.locks = self.info(&l.id).locks;
        // A Background's blend and opacity are fixed; while its mask is shown alone in black and
        // white the three fields are not editable either (Photoshop, #19801). The overlay view and
        // a filter mask's view leave them live. The layer's own Lock All greys them too, a partial lock does not
        // (#31168).
        p.editable = !self.doc().is_background(l.id) && !self.mask_shown_alone && !l.locks.all;
        // An Indexed Color document takes no layer locks: the Lock row is greyed (#17606).
        p.locks_enabled = self.doc().mode != ColorMode::Indexed;
        p.locks_not_applicable = self.locks_not_applicable();
        Some(p)
    }

    /// The active layer's modes: those the document's colour mode and depth can't use stay listed, greyed, by the New
    /// Layer dialog's rule. The language cache is shared across documents, so only this document's copy is greyed.
    fn blend_modes(&self, group: bool, current: &str) -> Vec<Entry<String>> {
        let greyed = photocraft_engine::new_layer::greyed_modes(self.doc());
        listed_blend_modes(group, current)
            .into_iter()
            .map(|entry| match entry.value() {
                Some(key) if greyed.iter().any(|mode| mode.key() == key) => entry.enabled(false),
                _ => entry,
            })
            .collect()
    }

    /// Every mode stays live in the Mode filter: a layer keeps a mode its document no longer offers, after a mode change
    /// or in an opened file.
    fn filter_blend_modes(&self, current: &str) -> Vec<Entry<String>> {
        listed_blend_modes(false, current)
    }

    fn footer(&self) -> LayersFooterState {
        let active = self.active_layer.and_then(|id| self.layer(&id));
        let delete = if self.vector_mask_target && active.is_some_and(|l| l.vector_mask.is_some()) {
            "Delete Vector Mask"
        } else if self.mask_target && active.is_some_and(|l| l.mask.is_some()) {
            "Delete Layer Mask"
        } else {
            "Delete layer"
        };
        let mut footer = LayersFooterState::new(tl!(delete).to_string());
        footer.delete_enabled = active.is_some();
        footer.new_layer_enabled = self.new_layer_enabled;
        footer.link_enabled = self.link_enabled;
        // Both buttons are for one layer without Lock All (#31405). The mask commands refuse a Lock All of a group around
        // the layer as well; the effect commands read the layer's own lock only. The row menu keeps its own rule: a mask
        // for every selected layer.
        let several = self.selected.len() > 1;
        footer.style_enabled = !several && !active.is_some_and(|l| l.locks.all);
        let masks = !several && !active.is_some_and(|l| self.doc().effective_locks(l.id).all);
        let mask_command = crate::layer_menu_ui::mask_button_command(active, self.doc().selection.is_some(), false);
        footer.mask_label = mask_command.filter(|_| masks).map(|_| {
            if active.is_some_and(|l| l.mask.is_some()) {
                tl!("Add vector mask").to_string()
            } else {
                crate::i18n::fmt(tl!("Add a mask  (from the selection; {key} inverts)"), &[("key", &crate::shortcuts::pretty("Alt"))])
            }
        });
        type FooterMenus = (Vec<Entry<String>>, Vec<Entry<String>>);
        static MENUS: crate::i18n::LangCache<(), FooterMenus> = crate::i18n::LangCache::new();
        let (adjustments, styles) = MENUS.get_or_build((), || {
            let mut adjustments: Vec<Entry<String>> = footer_adjustments()
                .map(|(id, label, icon)| Entry::new(id.to_string(), tl!(label).trim_end_matches('…').to_string()).icon(IconSpec::svg(icon)))
                .collect();
            // The rule between the adjustments and the fills is drawn at the theme's non-text contrast minimum, so
            // the two groups stay apart on the menu surface (#18699).
            adjustments.push(Entry::emphasized_separator());
            adjustments.extend([
                Entry::new(SOLID_COLOR.to_string(), tl!("Solid Color…").to_string()).icon(IconSpec::svg(IconId::new("circle_filled"))),
                Entry::new(GRADIENT_FILL.to_string(), tl!("Gradient…").to_string()).icon(IconSpec::svg(IconId::new("gradient"))),
                Entry::new("layer.newFillLayer.pattern".to_string(), tl!("Pattern…").to_string()).icon(IconSpec::svg(IconId::new("grid"))),
            ]);
            let mut styles = vec![Entry::new(String::new(), tl!("Blending Options…").to_string()), Entry::separator()];
            styles.extend(crate::layer_style::KINDS.iter().map(|&(kind, label)| Entry::new(kind.to_string(), format!("{}…", tl!(label)))));
            (adjustments, styles)
        });
        // The language cache is shared across documents. Only this document's copy greys the entries whose command it
        // refuses, as the Layer menu does, and names the command's reason (#26481, #26555, #26584, #26900).
        footer.adjustment_menu = adjustments
            .into_iter()
            .map(|entry| match entry.value().and_then(|id| self.footer_refused.iter().find(|(refused, _)| refused == id)) {
                Some((_, why)) => entry.disabled_reason(tl!(why).to_string()),
                None => entry,
            })
            .collect();
        // The ten effect entries are check items, ticked when the active layer already has that effect, like the
        // fx-badge menu on the layer's own row.
        let has = |kind: &str| active.is_some_and(|l| l.effects.items.iter().any(|e| photocraft_engine::layer_style::kind_of(e) == kind));
        footer.style_menu = styles
            .into_iter()
            .map(|entry| match entry.value().filter(|k| crate::layer_style::KINDS.iter().any(|(c, _)| c == *k)).map(|k| has(k)) {
                Some(on) => entry.checked(on),
                None => entry,
            })
            .collect();
        footer
    }

    fn accepts_drop(&self, mv: &ReorderMove<LayerRowKey<LayerId>>, _mods: craft::keymap::Mods) -> bool {
        if self.foreign_drag {
            return false;
        }
        let layers: Vec<LayerId> = mv.keys.iter().filter_map(|k| if let LayerRowKey::Layer(id) = k { Some(*id) } else { None }).collect();
        if let Some(LayerRowKey::Layer(parent)) = &mv.parent
            && self.layer(parent).is_some_and(|l| l.frame.is_some())
        {
            // Into a frame: one pixel layer or smart object becomes its content.
            return matches!(layers.as_slice(), [one] if self.layer(one).is_some_and(|l| matches!(l.content, LayerContent::Raster(_) | LayerContent::Smart(_))));
        }
        // Nothing moves the Background off the bottom; Alt still copies it above.
        mv.copy || !layers.iter().any(|id| self.doc().is_background(*id))
    }

    /// No layer lands below the Background.
    fn accepts_layer_move(&self, movement: &LayerMove<LayerId>) -> bool {
        movement.position != LayerPosition::After || !self.doc().is_background(movement.target)
    }

    fn accepts_mask_drop(&self, from: &LayerId, part: LayerPart, to: &LayerId) -> bool {
        if part == LayerPart::VectorMask {
            return photocraft_engine::vector_cmds::vector_mask_drop_target(self.doc(), *from, *to).is_some();
        }
        // A layer that has a pixel mask asks "Replace Layer Mask?" first (#16787).
        part == LayerPart::LayerMask
            && from != to
            && !self.doc().is_background(*to)
            && self.layer(to).is_some_and(|l| l.mask.is_none() || crate::dialogs::replace_layer_mask_prompt::asks_before_replacing(l))
    }

    fn label_colors_in_menu(&self, target: &MenuTarget<LayerId>) -> bool {
        match menu_kind(self, target) {
            MenuKind::Layer(id) => {
                let background = crate::layer_menu_ui::menu_background(self.doc(), id);
                // A Background's name menu has no colour rows (#18482); its thumbnail and selection menus keep them.
                !crate::layer_menu_ui::short_background_menu(
                    self.doc().mode,
                    background,
                    target.on_selection,
                    self.doc().layer(id).is_some_and(Layer::is_group),
                ) && (target.part.is_some() || target.on_selection || !background)
            }
            MenuKind::Thumbnail(_) => true,
            _ => false,
        }
    }

    fn label_color_menu_title(&self, target: &MenuTarget<LayerId>) -> Option<Label> {
        // The group menus and the short pixel layer menu call it Color, as the reference does; the others keep Label Color.
        let MenuKind::Layer(id) = menu_kind(self, target) else { return None };
        let l = self.layer(&id)?;
        let color = simplified_row(self, target, id).is_some() || crate::layer_menu_ui::group_row_menu(l, target.on_selection, selection_has_group(self));
        color.then(|| tl!("Color").to_string().into())
    }

    /// The hovered row's own blend mode, Opacity and Fill, whichever layer is active (#32059); a Layer Style dialog's
    /// live preview counts, as it does in the panel's fields.
    fn row_tip(&self, id: &LayerId) -> Option<Label> {
        let l = self.live_layer(self.layer(id)?);
        let percent = |share: f32| format!("{:.0}", f64::from(share) * 100.0);
        let mode = crate::i18n::fmt(tl!("Blend mode: {mode}"), &[("mode", tl!(l.blend.label()))]);
        let opacity = crate::i18n::fmt(tl!("Opacity: {opacity}%"), &[("opacity", &percent(l.opacity))]);
        let fill = crate::i18n::fmt(tl!("Fill: {fill}%"), &[("fill", &percent(l.fill_opacity))]);
        Some(Label::from(format!("{mode}\n{opacity}\n{fill}")))
    }

    fn hovered(&self) -> Option<LayerId> {
        self.hovered
    }

    fn thumb_aspect(&self, key: &LayerThumb<LayerId>) -> Option<ThumbAspect> {
        let doc = self.doc();
        // A gradient fill's preview is drawn square whatever the canvas shape (`gradient_ui::thumbnail_image`).
        if key.kind == LayerThumbKind::Pixels && self.layer(&key.layer).is_some_and(|l| matches!(l.content, LayerContent::Fill(Fill::Gradient { .. }))) {
            return Some(ThumbAspect::SQUARE);
        }
        let shown = match key.kind {
            LayerThumbKind::Pixels | LayerThumbKind::FrameContent => {
                let area = crate::app::layer_thumb_area(doc, key.layer);
                let source = match key.kind {
                    LayerThumbKind::FrameContent => self.layer(&key.layer).and_then(Layer::children).and_then(|c| c.first()),
                    _ => self.layer(&key.layer),
                };
                // A frame's pixel content is drawn at the frame's place (`PhotoThumbs::render`), so it takes that shape.
                let frame_place = (key.kind == LayerThumbKind::FrameContent && source.is_some_and(|l| l.surface().is_some()))
                    .then(|| self.layer(&key.layer).and_then(|l| l.frame.as_ref()).map(|f| f.bounds()))
                    .flatten()
                    .filter(|r| !r.is_empty());
                match frame_place {
                    Some(place) => place,
                    None => source.map_or(area, |l| crate::app::layer_thumb_frame(l, area, key.contents == ThumbContents::LayerBounds)),
                }
            }
            // The masks show the whole canvas.
            _ => doc.bounds(),
        };
        let stretch = self.layer(&key.layer).map_or(1.0, |l| thumb_stretch(l, key, f32::from_bits(self.pixel_stretch)));
        Some(crate::app::thumb_aspect_of(shown, stretch))
    }
}

/// The horizontal stretch of the thumbnail `key` of `layer` under the view's pixel stretch `view`: a pixel layer's own
/// picture of the whole document takes it (#27931); masks, other layer kinds and Layer Bounds stay square-pixelled.
fn thumb_stretch(layer: &Layer, key: &LayerThumb<LayerId>, view: f32) -> f32 {
    let pixels = key.kind == LayerThumbKind::Pixels && key.contents != ThumbContents::LayerBounds && matches!(layer.content, LayerContent::Raster(_));
    if pixels { view } else { 1.0 }
}

/// Whether the Layers panel shows no thumbnails (No Thumbnails).
fn no_thumbnails(app: &PhotocraftApp) -> bool {
    app.ui.layers_settings.options.thumbnail_size == ThumbSize::None
}

/// Whether a plain group is among the selected layers: a multi-selection's row menu is then a group menu (#17357).
fn selection_has_group(tree: &PhotoLayers) -> bool {
    tree.selected.iter().filter_map(|id| tree.layer(id)).any(crate::layer_menu_ui::plain_group)
}

/// The short menu of a right-click on the name of the single layer `id` ([`crate::layer_menu_ui::simplified_entries`]).
fn simplified_row(tree: &PhotoLayers, target: &MenuTarget<LayerId>, id: LayerId) -> Option<Vec<crate::layer_menu_ui::Entry>> {
    if target.part.is_some() || target.on_selection { None } else { crate::layer_menu_ui::simplified_entries(tree.simplified_menus, tree.doc(), id) }
}

/// Which menu a right-click at a target opens.
enum MenuKind {
    /// The empty space: thumbnail size and clipping.
    Empty,
    /// A layer thumbnail's short menu: blending, the transparency loads, size and clipping.
    Thumbnail(LayerId),
    /// A layer mask's thumbnail.
    Mask(LayerId),
    /// A layer's effects menu: its effect rows and its `fx` badge.
    Effects(LayerId),
    /// The layer menu.
    Layer(LayerId),
    /// A vector mask's thumbnail (#16781).
    VectorMask(LayerId),
    /// A Smart Filter row: `None` is the header, `Some` the panel row (top filter first).
    SmartFilter(LayerId, Option<usize>),
    /// The filter mask thumbnail on the Smart Filters row.
    FilterMask(LayerId),
    /// A group's disclosure arrow: open or close this group or the others (#17358).
    Arrow(LayerId),
    /// No menu.
    None,
}

fn menu_kind(tree: &PhotoLayers, target: &MenuTarget<LayerId>) -> MenuKind {
    match &target.row {
        None => MenuKind::Empty,
        Some(LayerRowKey::Effects(id, _)) => MenuKind::Effects(*id),
        // The filter mask thumbnail sits on the Smart Filters header, so that part wins over the header menu.
        Some(LayerRowKey::Filters(id, row)) => match target.part {
            Some(LayerPart::FilterMask) => MenuKind::FilterMask(*id),
            _ => MenuKind::SmartFilter(*id, *row),
        },
        Some(LayerRowKey::Layer(id)) => {
            let Some(l) = tree.layer(id) else { return MenuKind::None };
            // The `fx` badge opens the menu of the layer's Effects row (#18488).
            if target.on_effects_badge && !l.effects.items.is_empty() {
                return MenuKind::Effects(*id);
            }
            if target.on_disclosure && l.is_group() {
                return MenuKind::Arrow(*id);
            }
            // #16777 measured visible, unlocked, unclipped rows and left every other state on today's
            // menu: the short one only where a pixel layer already had it. A Background's own
            // transparency and position locks are measured - its row stands in the table - so only a
            // lock the Background does not carry by itself counts as locked there.
            let background = tree.doc().is_background(*id);
            let unlocked = if background { !(l.locks.all || l.locks.pixels || l.locks.artboard) } else { !l.locks.any() };
            let measured_state = l.visible && !l.clipped && unlocked;
            let short_menu_today = matches!(l.content, LayerContent::Raster(_)) && !background;
            match target.part {
                // #16781 measured the vector mask menu on pixel layers only: shape, group and adjustment
                // layers keep no menu until measured.
                Some(LayerPart::VectorMask)
                    if l.vector_mask.is_some() && !l.is_group() && !matches!(l.content, LayerContent::Shape(_) | LayerContent::Adjustment(_)) =>
                {
                    MenuKind::VectorMask(*id)
                }
                Some(LayerPart::LayerMask) if l.mask.is_some() => MenuKind::Mask(*id),
                // A thumbnail opens the short menu for every kind (#16777). Frames, artboards and the
                // hidden, locked or clipped rows the issue did not measure keep today's menu, except at
                // No Thumbnails: the kind glyph is then the row's only way to the sizes (#23461).
                Some(LayerPart::Pixels) if l.frame.is_none() && l.artboard().is_none() && (measured_state || short_menu_today || tree.no_thumbnails) => {
                    MenuKind::Thumbnail(*id)
                }
                Some(LayerPart::FilterMask) => MenuKind::FilterMask(*id),
                Some(LayerPart::LayerMask | LayerPart::VectorMask) => MenuKind::None,
                _ => MenuKind::Layer(*id),
            }
        }
        _ => MenuKind::None,
    }
}

/// The arrow menu's two entries for `group` (#17358): the first toggles the group, the second opens the other groups
/// as soon as one of them, at any depth, is closed and closes them all otherwise. Frames and what they hold are not
/// counted: `layer.setExpanded` leaves them alone, so a closed frame would offer an entry that opens nothing.
fn arrow_entries(doc: &Document, group: LayerId) -> Option<[Entry<String>; 2]> {
    fn other_closed(layers: &[Layer], skip: LayerId) -> bool {
        layers.iter().any(|l| match &l.content {
            LayerContent::Group(_) if l.frame.is_some() => false,
            LayerContent::Group(g) => (l.id != skip && !g.expanded) || other_closed(&g.children, skip),
            _ => false,
        })
    }
    let LayerContent::Group(g) = &doc.layer(group)?.content else { return None };
    let this = if g.expanded { tl!("Close This Group") } else { tl!("Open This Group") };
    let others = if other_closed(&doc.layers, group) { tl!("Open Other Groups") } else { tl!("Close All Other Groups") };
    Some([Entry::new(GROUP_THIS.to_string(), this.to_string()), Entry::new(GROUP_OTHERS.to_string(), others.to_string())])
}

/// What a pick does to a vector mask, in the thumbnail's menu and in Layer › Vector Mask. English: each menu translates it.
pub(crate) fn vector_mask_toggle_label(enabled: bool) -> &'static str {
    if enabled { tl_en!("Disable Vector Mask") } else { tl_en!("Enable Vector Mask") }
}

/// The four thumbnail sizes, in menu order.
fn thumbnail_sizes() -> [(ThumbSize, &'static str); 4] {
    [
        (ThumbSize::None, tl!("No Thumbnails")),
        (ThumbSize::Small, tl!("Small Thumbnails")),
        (ThumbSize::Medium, tl!("Medium Thumbnails")),
        (ThumbSize::Large, tl!("Large Thumbnails")),
    ]
}

/// Menu values that are no engine command: the panel handles them (`layers_events`).
pub(crate) const RENAME: &str = "layersPanel:rename";
/// The group menus' Collapse All Groups: the panel menu's, closing every group.
pub(crate) const COLLAPSE_ALL: &str = "layersPanel:collapseAll";
/// The arrow menu's Close (Open) This Group (#17358).
pub(crate) const GROUP_THIS: &str = "layersPanel:groupThis";
/// The arrow menu's Close All Other Groups (Open Other Groups) (#17358).
pub(crate) const GROUP_OTHERS: &str = "layersPanel:groupOthers";
/// The group menus' Layer Cleanup, always greyed: the reference greys it on every group measured and PhotoCraft
/// has no such command.
pub(crate) const LAYER_CLEANUP: &str = "layersPanel:layerCleanup";
/// The effects menu's Disable (Enable) Layer Effects: the Effects row's eye, run on the clicked layer (#18488).
pub(crate) const EFFECTS_TOGGLE: &str = "layersPanel:effectsVisible";
/// A vector mask thumbnail's entries: the engine command after the prefix, run on the clicked layer.
pub(crate) const VECTOR_MASK: &str = "layersPanel:vectorMask:";
/// A Smart Filter row's entries: `layersPanel:smartFilter:{layer}:{index}:{action}`. `index` is the
/// engine index (0 = bottom); `all` is the Smart Filters header.
pub(crate) const SMART_FILTER: &str = "layersPanel:smartFilter:";
/// The filter mask thumbnail's entries: `layersPanel:filterMask:{layer}:{action}`.
pub(crate) const FILTER_MASK: &str = "layersPanel:filterMask:";
pub(crate) const REPLACE_ADJUSTMENT: &str = "layersPanel:replaceAdjustment:";
pub(crate) const THUMB_SIZE: &str = "layersPanel:thumbs:";
pub(crate) const CLIP_THUMBS: &str = "layersPanel:clip:";
pub(crate) const SELECT_PIXELS: &str = "layersPanel:selectPixels";
pub(crate) const LOAD_PIXELS: &str = "layersPanel:loadPixels:";
pub(crate) const LOAD_MASK: &str = "layersPanel:loadMask:";
pub(crate) const MASK_REFINE: &str = "layersPanel:selectAndMask";
pub(crate) const MASK_OPTIONS: &str = "layersPanel:maskOptions";
/// Enhance edge: Select and Mask on the mask until the contextual task bar's own action lands (#16782, #16753).
pub(crate) const MASK_ENHANCE: &str = "layersPanel:enhanceEdge";

/// `layersPanel:smartFilter:{layer}:{index}:{action}`, `all` standing in for the header's missing index.
pub(crate) fn smart_filter_menu_id(layer: LayerId, index: Option<usize>, action: &str) -> String {
    let index = match index {
        Some(index) => index.to_string(),
        None => "all".to_string(),
    };
    format!("{SMART_FILTER}{}:{index}:{action}", layer.0)
}

/// The layer, engine index (`None` = the Smart Filters header) and action a [`SMART_FILTER`] entry names.
pub(crate) fn parse_smart_filter_menu(command: &str) -> Option<(LayerId, Option<usize>, &str)> {
    let rest = command.strip_prefix(SMART_FILTER)?;
    let mut parts = rest.split(':');
    let layer = LayerId(parts.next()?.parse().ok()?);
    let index = match parts.next()? {
        "all" => None,
        n => Some(n.parse().ok()?),
    };
    let action = parts.next()?;
    if action.is_empty() || parts.next().is_some() {
        return None;
    }
    Some((layer, index, action))
}

/// `layersPanel:filterMask:{layer}:{action}`.
pub(crate) fn filter_mask_menu_id(layer: LayerId, action: &str) -> String {
    format!("{FILTER_MASK}{}:{action}", layer.0)
}

/// The layer and action a [`FILTER_MASK`] entry names.
pub(crate) fn parse_filter_mask_menu(command: &str) -> Option<(LayerId, &str)> {
    let rest = command.strip_prefix(FILTER_MASK)?;
    let (layer, action) = rest.split_once(':')?;
    if action.is_empty() || action.contains(':') {
        return None;
    }
    Some((LayerId(layer.parse().ok()?), action))
}

fn smart_of(tree: &PhotoLayers, id: LayerId) -> Option<&photocraft_doc::SmartObject> {
    match &tree.layer(&id)?.content {
        LayerContent::Smart(sm) => Some(sm),
        _ => None,
    }
}

/// Edit Smart Filter Blending Options…, Edit Smart Filter… ― Disable/Enable Smart Filter, Delete
/// Smart Filter. The Disable/Enable label is the only state signal, with no check mark. Edit Smart
/// Filter… is greyed for a filter with no editor of its own (Find Edges), while its blending entry
/// stays enabled. The header is Disable/Enable Smart Filters ― Delete Filter Mask ― Clear Smart Filters.
/// A row is enabled as its command is on the active layer ([`crate::smart_ui::menu_admits`]); the
/// menu records where it is open so the panel makes that smart object active ([`crate::smart_ui::menu_opened`]).
fn smart_filter_menu(app: &PhotocraftApp, tree: &PhotoLayers, id: LayerId, row: Option<usize>) -> Vec<Entry<String>> {
    let Some(sm) = smart_of(tree, id) else { return Vec::new() };
    if sm.smart_filters.is_empty() {
        return Vec::new();
    }
    let live = |command: &str| crate::smart_ui::menu_admits(app, id.0, command);
    let Some(row) = row else {
        app.smart_menu_open.set(Some((id, MenuOn::Filter(None))));
        let label = if sm.filters_enabled { tl!("Disable Smart Filters") } else { tl!("Enable Smart Filters") };
        return vec![
            Entry::new(smart_filter_menu_id(id, None, "disable"), label.to_string()).enabled(live("layer.smartFilter.disableSmartFilters")),
            Entry::separator(),
            Entry::new(smart_filter_menu_id(id, None, "deleteMask"), tl!("Delete Filter Mask").to_string()).enabled(live("layer.smartFilter.deleteFilterMask")),
            Entry::separator(),
            Entry::new(smart_filter_menu_id(id, None, "clear"), tl!("Clear Smart Filters").to_string()).enabled(live("layer.smartFilter.clearSmartFilters")),
        ];
    };
    let Some(index) = filter_index(tree.doc(), &id, row) else { return Vec::new() };
    let Some(filter) = sm.smart_filters.get(index) else { return Vec::new() };
    app.smart_menu_open.set(Some((id, MenuOn::Filter(Some(index)))));
    let label = if filter.visible { tl!("Disable Smart Filter") } else { tl!("Enable Smart Filter") };
    vec![
        Entry::new(smart_filter_menu_id(id, Some(index), "blending"), tl!("Edit Smart Filter Blending Options…").to_string())
            .enabled(live("layer.smartFilter.blendingOptions")),
        Entry::new(smart_filter_menu_id(id, Some(index), "edit"), tl!("Edit Smart Filter…").to_string())
            .enabled(live("layer.smartFilter.setParams") && crate::smart_ui::has_editor(filter)),
        Entry::separator(),
        Entry::new(smart_filter_menu_id(id, Some(index), "visible"), label.to_string()).enabled(live("layer.smartFilter.setVisible")),
        Entry::new(smart_filter_menu_id(id, Some(index), "delete"), tl!("Delete Smart Filter").to_string()).enabled(live("layer.smartFilter.delete")),
    ]
}

/// Disable/Enable Filter Mask ― Delete Filter Mask. Both follow `has_filter_mask`: with no mask they
/// stay visible and disabled. Add/Subtract/Intersect Filter Mask with Selection need
/// `select.loadSelection` to load a `filterMask` channel, which it does not, and Filter Mask Options…
/// has no dialog yet, so those rows are omitted.
fn filter_mask_menu(app: &PhotocraftApp, tree: &PhotoLayers, id: LayerId) -> Vec<Entry<String>> {
    if tree.layer(&id).is_none() {
        return Vec::new();
    }
    let label = match smart_of(tree, id).and_then(|sm| sm.filter_mask.as_ref()) {
        Some(mask) if mask.enabled => tl!("Disable Filter Mask"),
        Some(_) => tl!("Enable Filter Mask"),
        None => tl!("Disable Filter Mask"),
    };
    app.smart_menu_open.set(Some((id, MenuOn::Mask)));
    let live = crate::smart_ui::menu_admits(app, id.0, "layer.smartFilter.disableFilterMask");
    let delete = crate::smart_ui::menu_admits(app, id.0, "layer.smartFilter.deleteFilterMask");
    vec![
        Entry::new(filter_mask_menu_id(id, "disable"), label.to_string()).enabled(live),
        Entry::separator(),
        Entry::new(filter_mask_menu_id(id, "delete"), tl!("Delete Filter Mask").to_string()).enabled(delete),
    ]
}

/// A type row uses the Type menu's choice lists with checkmarks from the clicked layer.
fn text_formatting_rows(app: &PhotocraftApp, text: &TextLayer) -> [MenuRow<String>; 4] {
    let submenu = |path: &[&str], title: &str, checked_id: &str| {
        let entries = crate::menu_catalog::CATALOG
            .iter()
            .filter(|(group, _, _, _)| *group == path)
            .map(|&(_, label, _, command)| {
                if command == "---" {
                    return Entry::separator().into();
                }
                Entry::new(command.to_string(), tl!(label).to_string()).enabled(crate::menus::is_enabled(app, command)).checked(command == checked_id).into()
            })
            .collect();
        MenuRow::Submenu(title.to_string().into(), entries)
    };
    let orientation = match text.orientation {
        Orientation::Horizontal => "type.orientation.horizontal",
        Orientation::Vertical => "type.orientation.vertical",
    };
    let antialias = format!("type.antiAlias.{}", photocraft_engine::type_extra_cmds::aa_name(text.antialias));
    [
        Entry::separator().into(),
        submenu(&["Type", "Orientation"], tl!("Text Orientation"), orientation),
        Entry::separator().into(),
        submenu(&["Type", "Anti-Alias"], tl!("Text Anti-aliasing"), &antialias),
    ]
}

/// Use the same adjustment kinds and labels as the New Adjustment Layer menu.
fn replace_adjustment_row(app: &PhotocraftApp, current: &Adjustment) -> MenuRow<String> {
    let current = photocraft_engine::commands::adjustment_kind(current);
    let enabled = crate::menus::is_enabled(app, "layer.replaceAdjustment");
    let rows = crate::menu_catalog::CATALOG.iter().filter_map(|&(path, label, _, id)| {
        if path != ["Layer", "New Adjustment Layer"] {
            return None;
        }
        // Kinds the menu shows greyed for lack of a command can't be a replacement.
        photocraft_engine::commands::find(id)?;
        let kind = id.strip_prefix("layer.newAdjustmentLayer.")?;
        let caption = tl!(label).trim_end_matches('…').to_string();
        Some(Entry::new(format!("{REPLACE_ADJUSTMENT}{kind}"), caption).enabled(enabled && kind != current).into())
    });
    MenuRow::Submenu(tl!("Replace Adjustment").to_string().into(), rows.collect())
}

/// The row menu at `target`: the layer menu (Photoshop's order, trimmed to the kind),
/// a mask thumbnail's menu, a Smart Filter row's, a layer thumbnail's, an effects row's, or the empty space's.
pub(crate) fn row_menu_rows(app: &PhotocraftApp, tree: &PhotoLayers, target: &MenuTarget<LayerId>) -> Vec<MenuRow<String>> {
    let has_selection = tree.doc().selection.is_some();
    let short_menu = |id: LayerId| {
        let doc = tree.doc();
        crate::layer_menu_ui::short_background_menu(
            doc.mode,
            crate::layer_menu_ui::menu_background(doc, id),
            target.on_selection,
            doc.layer(id).is_some_and(Layer::is_group),
        )
    };
    let short_background = matches!(menu_kind(tree, target), MenuKind::Layer(id) if short_menu(id));
    let commands = |entries: Vec<crate::layer_menu_ui::Entry>, on_set: bool, name_layer: Option<&Layer>| -> Vec<Entry<String>> {
        let mut out: Vec<Entry<String>> = Vec::new();
        for e in entries {
            match e {
                None => {
                    if out.last().is_some_and(Entry::is_item) {
                        out.push(Entry::separator());
                    }
                }
                Some((label, id)) => {
                    // The panel's own entries of the group menus.
                    let panel = match id {
                        RENAME => Some(true),
                        COLLAPSE_ALL => Some(app.session.is_enabled("layer.setExpanded")),
                        LAYER_CLEANUP => Some(false),
                        EFFECTS_TOGGLE => Some(app.session.is_enabled("layer.setEffectsVisible")),
                        _ => None,
                    };
                    if let Some(enabled) = panel {
                        out.push(Entry::new(id.to_string(), tl!(label).to_string()).enabled(enabled));
                        continue;
                    }
                    if photocraft_engine::commands::find(id).is_none() && !crate::menu_catalog::CATALOG.iter().any(|m| m.3 == id) {
                        continue;
                    }
                    let enabled = !(on_set && crate::layer_menu_ui::single_layer_only(id)) && crate::menus::is_enabled(app, id);
                    if !enabled && crate::layer_menu_ui::hidden_while_off(id) {
                        continue;
                    }
                    if let Some(layer) = name_layer {
                        // A fully locked or hidden layer can rule out an action that is still live in the Layer menu.
                        let locked =
                            layer.locks.all && matches!(id, "layer.delete" | "layer.layerStyle.blendingOptions" | "layer.smartObjects.convertToSmartObject");
                        // Frame from Layers runs Group from Layers before creating the frame.
                        let cannot_frame = id == "layer.new.frameFromLayers" && !app.session.is_enabled("layer.new.groupFromLayers");
                        let off = !enabled && !crate::layer_menu_ui::listed_while_off(id);
                        if off || locked || cannot_frame || (!layer.visible && id == "layer.mergeVisible") {
                            continue;
                        }
                    }
                    let label = if short_background && matches!(id, "layer.quickExportAsPng" | "layer.exportAs") {
                        crate::shortcuts::command_label(app, label, id)
                    } else {
                        tl!(label).to_string()
                    };
                    out.push(Entry::new(id.to_string(), label).enabled(enabled));
                }
            }
        }
        while out.last().is_some_and(Entry::is_separator) {
            out.pop();
        }
        out
    };
    let thumbnail_items = |out: &mut Vec<Entry<String>>| {
        let current = app.ui.layers_settings.options.thumbnail_size;
        for (size, label) in thumbnail_sizes() {
            let value = crate::layers_panel_ui::size_key(size);
            out.push(Entry::new(format!("{THUMB_SIZE}{value}"), label.to_string()).checked(current == size));
        }
        out.push(Entry::separator());
        let clip = app.session.prefs().interface.clip_thumbnails_to_layer_bounds;
        for (to_layer, label) in [(true, tl!("Clip Thumbnails to Layer Bounds")), (false, tl!("Clip Thumbnails to Document Bounds"))] {
            out.push(Entry::new(format!("{CLIP_THUMBS}{to_layer}"), label.to_string()).checked(clip == to_layer));
        }
    };
    let entries = match menu_kind(tree, target) {
        MenuKind::Empty => {
            let mut out = Vec::new();
            thumbnail_items(&mut out);
            out
        }
        MenuKind::Thumbnail(id) => {
            let Some(l) = tree.layer(&id) else { return Vec::new() };
            // Measured greyed states: no selection greys the three Transparency Mask rows; Edit Adjustment… is
            // live only on an adjustment layer; a group also greys Select Pixels; the Background greys
            // everything but the size and clip rows (#16777).
            let background = tree.doc().is_background(id);
            let group = l.is_group();
            let mask_rows_live = has_selection && !background && !group;
            let mut out = vec![
                Entry::new("layer.layerStyle.blendingOptions".to_string(), tl!("Blending Options…").to_string())
                    .enabled(!background && crate::menus::is_enabled(app, "layer.layerStyle.blendingOptions")),
                Entry::new("layer.layerContentOptions".to_string(), tl!("Edit Adjustment…").to_string())
                    .enabled(matches!(l.content, LayerContent::Adjustment(_)) && super::layers_events::edits_adjustment(app)),
                Entry::separator(),
                Entry::new(SELECT_PIXELS.to_string(), tl!("Select Pixels").to_string()).enabled(!background && !group),
                Entry::separator(),
            ];
            for (label, op) in
                [(tl!("Add Transparency Mask"), "add"), (tl!("Subtract Transparency Mask"), "subtract"), (tl!("Intersect Transparency Mask"), "intersect")]
            {
                out.push(Entry::new(format!("{LOAD_PIXELS}{op}"), label.to_string()).enabled(mask_rows_live));
            }
            out.push(Entry::separator());
            thumbnail_items(&mut out);
            out
        }
        MenuKind::Mask(id) => {
            let Some(l) = tree.layer(&id) else { return Vec::new() };
            let Some(mask) = l.mask.as_ref() else { return Vec::new() };
            // The reference's groups (#16782): the toggle ― Delete, Apply ― the three loads ― Select and
            // Mask…, Enhance edge ― Mask Options….
            let group = l.is_group();
            let mut out = commands(
                vec![
                    Some((crate::layer_menu_ui::mask_toggle_label(mask.enabled), "layer.layerMask.enabled")),
                    None,
                    Some((tl!("Delete Layer Mask"), "layer.layerMask.delete")),
                    Some((tl!("Apply Layer Mask"), "layer.layerMask.apply")),
                ],
                false,
                None,
            );
            // #17360: a group cannot apply a layer mask, so Apply is greyed on its mask thumbnail.
            // The engine's own rule reads the active layer, which is not necessarily the row that
            // was right-clicked, so the row itself decides.
            if group {
                out = out.into_iter().map(|e| if e.value().is_some_and(|v| v == "layer.layerMask.apply") { e.enabled(false) } else { e }).collect();
            }
            out.push(Entry::separator());
            for (label, op) in
                [(tl!("Add Mask to Selection"), "add"), (tl!("Subtract Mask from Selection"), "subtract"), (tl!("Intersect Mask with Selection"), "intersect")]
            {
                out.push(Entry::new(format!("{LOAD_MASK}{op}"), label.to_string()));
            }
            out.push(Entry::separator());
            let refine = crate::menus::is_enabled(app, "select.selectAndMask");
            out.push(Entry::new(MASK_REFINE.to_string(), tl!("Select and Mask…").to_string()).enabled(refine));
            // Greyed on an adjustment layer's mask, as in the reference.
            let enhance = refine && !matches!(l.content, LayerContent::Adjustment(_));
            out.push(Entry::new(MASK_ENHANCE.to_string(), tl!("Enhance edge").to_string()).enabled(enhance));
            out.push(Entry::separator());
            out.push(Entry::new(MASK_OPTIONS.to_string(), tl!("Mask Options…").to_string()));
            out
        }
        MenuKind::VectorMask(id) => {
            let Some(mask) = tree.layer(&id).and_then(|l| l.vector_mask.as_ref()) else { return Vec::new() };
            let entry = |command: &str, label: &str| Entry::new(format!("{VECTOR_MASK}{command}"), label.to_string());
            vec![
                entry("layer.vectorMask.enabled", tl!(vector_mask_toggle_label(mask.enabled))),
                Entry::separator(),
                entry("layer.vectorMask.delete", tl!("Delete Vector Mask")),
                // Greyed while the mask is disabled, as in the reference.
                entry("layer.rasterize.vectorMask", tl!("Rasterize Vector Mask")).enabled(mask.enabled),
            ]
        }
        MenuKind::SmartFilter(id, row) => smart_filter_menu(app, tree, id, row),
        MenuKind::FilterMask(id) => filter_mask_menu(app, tree, id),
        MenuKind::Effects(id) => {
            let Some(l) = tree.layer(&id) else { return Vec::new() };
            // The ten effects are check items, ticked when the layer has that effect.
            let has = |kind: &str| l.effects.items.iter().any(|e| photocraft_engine::layer_style::kind_of(e) == kind);
            commands(crate::layer_menu_ui::effects_entries(l.effects.enabled), false, None)
                .into_iter()
                .map(|entry| {
                    let kind =
                        entry.value().and_then(|v| v.strip_prefix("layer.layerStyle.")).filter(|k| crate::layer_style::KINDS.iter().any(|(c, _)| c == k));
                    match kind.map(has) {
                        Some(on) => entry.checked(on),
                        None => entry,
                    }
                })
                .collect()
        }
        MenuKind::Layer(id) => {
            let Some(l) = tree.layer(&id) else { return Vec::new() };
            let background = crate::layer_menu_ui::menu_background(tree.doc(), id);
            let clip_base = photocraft_engine::layer_multi_cmds::merges_clipping_mask(tree.doc(), id);
            let with_group = selection_has_group(tree);
            let mode = tree.doc().mode;
            // A single layer's name menu leaves out what cannot run on it (#18482); the group menus trim themselves and
            // the measured short Background menus (#18165) keep their rows.
            let name_layer =
                target.part.is_none() && !target.on_selection && !short_background && !crate::layer_menu_ui::group_row_menu(l, target.on_selection, with_group);
            if let Some(entries) = simplified_row(tree, target, id) {
                let mut out = commands(entries, false, Some(l));
                // The panel's Color submenu follows, set off as in the reference.
                out.push(Entry::separator());
                return out.into_iter().map(|entry| shortcut_row(app, entry)).collect();
            }
            let mut out = commands(
                crate::layer_menu_ui::row_entries(l, target.on_selection, has_selection, background, clip_base, mode, with_group),
                target.on_selection,
                name_layer.then_some(l),
            );
            // Every entry shows its command's key, as the Layer menu does (#18478).
            if target.on_selection && crate::menus::is_enabled(app, "layer.convertToMockup") {
                out.push(Entry::new("layer.convertToMockup".to_string(), tl!("Convert to Mockup").to_string()));
            }
            if crate::layer_menu_ui::group_row_menu(l, target.on_selection, with_group) {
                // The group menus carry Rename in their own place.
                return out.into_iter().map(|entry| shortcut_row(app, entry)).collect();
            }
            // Rows with the Lock/Rename/Hide block carry Rename in it (#18483); the others get it with the link items
            // (#17254).
            if !short_background && !out.iter().any(|entry| entry.value().is_some_and(|v| v == RENAME)) {
                let at =
                    out.iter().position(|entry| entry.value().is_some_and(|value| value == "layer.selectLinkedLayers")).map_or(out.len(), |index| index + 1);
                out.insert(at, Entry::new(RENAME.to_string(), tl!("Rename Layer…").to_string()));
            }
            if target.part.is_none() && !target.on_selection && !background && !l.is_group() {
                if out.last().is_some_and(Entry::is_item) {
                    out.push(Entry::separator());
                }
                out.extend(commands(
                    vec![Some(("Copy CSS", photocraft_engine::layer_css_cmds::ID)), Some(("Copy SVG", photocraft_engine::layer_svg_cmds::ID))],
                    false,
                    Some(l),
                ));
            }
            let clipping_mask =
                out.iter().position(|entry| matches!(entry.value().map(String::as_str), Some("layer.createClippingMask" | "layer.releaseClippingMask")));
            let blending = out.iter().position(|entry| entry.value().is_some_and(|id| id == "layer.layerStyle.blendingOptions"));
            let mut rows: Vec<_> = out.into_iter().map(|entry| shortcut_row(app, entry)).collect();
            if !target.on_selection
                && let LayerContent::Text(text) = &l.content
                && let Some(clipping_mask) = clipping_mask
            {
                rows.splice(clipping_mask + 1..clipping_mask + 1, text_formatting_rows(app, text));
            }
            if !target.on_selection
                && let LayerContent::Adjustment(adjustment) = &l.content
                && let Some(blending) = blending
            {
                let command = "layer.layerContentOptions";
                let edit = Entry::new(command.to_string(), tl!("Edit Adjustment…").to_string()).enabled(super::layers_events::edits_adjustment(app));
                rows.splice(blending + 1..blending + 1, [shortcut_row(app, edit), replace_adjustment_row(app, adjustment)]);
            }
            return rows;
        }
        MenuKind::Arrow(id) => arrow_entries(tree.doc(), id).map(Vec::from).unwrap_or_default(),
        MenuKind::None => Vec::new(),
    };
    entries.into_iter().map(MenuRow::from).collect()
}

/// A layer or group menu's entry with the effective shortcut of its command beside it (#18478). An entry whose command
/// has no key of its own shows the key that runs it, as the Layer menu does: Merge Down, Merge Group and Merge Clipping
/// Mask show Merge Layers' key, Release Clipping Mask shows Create Clipping Mask's while that key releases.
fn shortcut_row(app: &PhotocraftApp, entry: Entry<String>) -> MenuRow<String> {
    let key = entry.value().filter(|id| !id.starts_with("layersPanel:")).and_then(|id| {
        let runs_it = match id.as_str() {
            "layer.mergeDown" | "layer.mergeGroup" => Some("layer.mergeLayers"),
            "layer.releaseClippingMask" if crate::shortcut_dispatch::clip_key_releases(app) => Some("layer.createClippingMask"),
            _ => None,
        };
        crate::shortcuts::shortcut_label(app, id).or_else(|| runs_it.and_then(|other| crate::shortcuts::shortcut_label(app, other)))
    });
    match key {
        Some(key) => MenuRow::Shortcut(entry, key.into()),
        None => entry.into(),
    }
}

const GRAIN_GLYPH: IconId = IconId::new("grip");

/// The direct entries used by the existing row-menu tests that exercise no submenus, with or without a shortcut.
#[cfg(test)]
pub(crate) fn row_menu(app: &PhotocraftApp, tree: &PhotoLayers, target: &MenuTarget<LayerId>) -> Vec<Entry<String>> {
    row_menu_rows(app, tree, target)
        .into_iter()
        .filter_map(|row| match row {
            MenuRow::Entry(entry) | MenuRow::Shortcut(entry, _) => Some(entry),
            _ => None,
        })
        .collect()
}

/// The glyph of Clarity and Dehaze, which the Adjustments panel's kinds don't have yet: the catalog's contrast
/// glyph, for the local contrast it adds (#22746).
pub(super) const CLARITY_DEHAZE_ICON: &str = "contrast";

/// Light's glyph (#6543).
pub(super) const LIGHT_ICON: &str = "sun";

/// The glyph of the `layer.newAdjustmentLayer.{key}` command in the footer's menu: the panel kind's, or the app's own
/// for Clarity and Dehaze and Grain; none for a kind the menu leaves out.
fn adjustment_key_icon(key: &str) -> Option<IconId> {
    match AdjustmentKind::ALL.into_iter().find(|kind| kind.key() == key) {
        Some(kind) => Some(kind.icon()),
        None if key == "light" => Some(IconId::new(LIGHT_ICON)),
        None if key == "clarityDehaze" => Some(IconId::new(CLARITY_DEHAZE_ICON)),
        None if key == "grain" => Some(GRAIN_GLYPH),
        None => None,
    }
}

/// The glyph `adj`'s Layers panel row shows: its Adjustments panel kind's, the app's own for Clarity and Dehaze (#22746),
/// Grain (#1748) and RAW Develop (#1755), which the Adjustments panel doesn't offer, and none (the generic glyph) for an adjustment
/// kept as imported.
fn adjustment_icon(adj: &Adjustment) -> Option<IconId> {
    match adj {
        Adjustment::Light { .. } => Some(IconId::new(LIGHT_ICON)),
        Adjustment::ClarityDehaze { .. } => Some(IconId::new(CLARITY_DEHAZE_ICON)),
        Adjustment::RawDevelop { .. } => Some(IconId::new("camera")),
        Adjustment::Grain { .. } => Some(GRAIN_GLYPH),
        _ => adjustment_kind(adj).map(AdjustmentKind::icon),
    }
}

/// The Adjustments panel's kind of `adj`; none for an adjustment kept as imported and for Clarity and Dehaze, Grain and
/// RAW Develop, which the Adjustments panel doesn't offer.
pub(super) fn adjustment_kind(adj: &Adjustment) -> Option<AdjustmentKind> {
    Some(match adj {
        Adjustment::BrightnessContrast { .. } => AdjustmentKind::BrightnessContrast,
        Adjustment::Levels { .. } => AdjustmentKind::Levels,
        Adjustment::Curves { .. } => AdjustmentKind::Curves,
        Adjustment::Exposure { .. } => AdjustmentKind::Exposure,
        Adjustment::Vibrance { .. } => AdjustmentKind::Vibrance,
        Adjustment::HueSaturation { .. } => AdjustmentKind::HueSaturation,
        Adjustment::ColorBalance { .. } => AdjustmentKind::ColorBalance,
        Adjustment::BlackWhite { .. } => AdjustmentKind::BlackWhite,
        Adjustment::PhotoFilter { .. } => AdjustmentKind::PhotoFilter,
        Adjustment::ChannelMixer { .. } => AdjustmentKind::ChannelMixer,
        Adjustment::ColorLookup { .. } => AdjustmentKind::ColorLookup,
        Adjustment::Invert => AdjustmentKind::Invert,
        Adjustment::Posterize { .. } => AdjustmentKind::Posterize,
        Adjustment::Threshold { .. } => AdjustmentKind::Threshold,
        Adjustment::GradientMap { .. } => AdjustmentKind::GradientMap,
        Adjustment::SelectiveColor { .. } => AdjustmentKind::SelectiveColor,
        Adjustment::Light { .. }
        | Adjustment::ClarityDehaze { .. }
        | Adjustment::Grain { .. }
        | Adjustment::RawDevelop { .. }
        | Adjustment::Unsupported { .. } => return None,
    })
}

/// The thumbnails of the active document's rows.
pub(crate) struct PhotoThumbs<'a> {
    app: &'a PhotocraftApp,
    doc: &'a Document,
    display: Option<LayerThumbDisplay>,
    paper: ThumbPaper,
}

/// The transparency grid a layer's picture is composited over: the two colours of Preferences › Transparency & Gamut,
/// which the canvas shows too (#21045), at the theme's cell size. With the grid off, transparency shows white, as on
/// the canvas.
#[derive(Clone, Copy, PartialEq)]
struct ThumbPaper {
    colors: [[u8; 3]; 2],
    points: f32,
    /// The side, in points, of the box the Layers rows fit a picture's longer side into; 0 with no thumbnails.
    fit: f32,
}

impl ThumbPaper {
    fn of(app: &PhotocraftApp) -> Self {
        let grid = &app.session.prefs().transparency_and_gamut;
        let colors = if grid.square().is_some() { grid.colors() } else { [[255; 3]; 2] };
        let size = app.ui.layers_settings.options.thumbnail_size;
        let (points, fit) = StyleCx::with_root(app.ctx(), |cx| {
            let tokens = cx.tokens;
            let fits = &tokens.size.thumb.fit;
            // As the list row fits its picture: a token side, or for a custom size the row less the room around the
            // box and its frame.
            let fit = match size {
                ThumbSize::Small => fits.sm,
                ThumbSize::Medium => fits.md,
                ThumbSize::Large => fits.lg,
                ThumbSize::Custom(points) => (f32::from(points.get()) - (2.0 * tokens.space.gap.row + tokens.stroke.thin) - 2.0 * tokens.stroke.thin).max(0.0),
                _ => 0.0,
            };
            (tokens.size.checker, fit)
        });
        Self { colors, points, fit }
    }

    /// How many texels of the thumbnail image make a point on screen. The image's longer side, `request.side`, is
    /// scaled into the row's fit box, so a point is `side / fit` texels. With no fit box (no thumbnails), the image's
    /// side is the cell's rounded up to a multiple of 16, by up to 15 pixels; take the middle of that range.
    fn texels_per_point(&self, request: &ThumbRequest) -> f32 {
        let side = request.side.max(1) as f32;
        if self.fit > 0.0 {
            return side / self.fit;
        }
        request.pixels_per_point * side / (side - 7.5).max(1.0)
    }

    /// The colour of the cell under texel `i` of a thumbnail `width` texels wide, at `texels_per_point`.
    fn at(&self, i: usize, width: usize, texels_per_point: f32) -> [u8; 3] {
        let side = (self.points * texels_per_point).max(1.0);
        let x = (((i % width.max(1)) as f32 + 0.5) / side) as usize;
        let y = (((i / width.max(1)) as f32 + 0.5) / side) as usize;
        self.colors[(x + y) & 1]
    }

    /// `image` over the grid, opaque, blended as the shared thumbnail painter blends a picture over its own grid; this
    /// grid then covers that one.
    fn under(&self, mut image: egui::ColorImage, request: &ThumbRequest) -> egui::ColorImage {
        let texels_per_point = self.texels_per_point(request);
        let width = image.size[0];
        for (i, pixel) in image.pixels.iter_mut().enumerate() {
            if pixel.a() < 255 {
                let [r, g, b] = self.at(i, width, texels_per_point);
                *pixel = egui::Color32::from_rgb(r, g, b).blend(*pixel);
            }
        }
        image
    }

    fn revision(&self) -> impl std::hash::Hash {
        (self.colors, self.points.to_bits(), self.fit.to_bits())
    }
}

struct LayerThumbDisplay {
    canvas: Arc<CanvasDisplay>,
}

pub(super) fn uses_thumbnail_display(doc: &Document) -> bool {
    matches!((doc.mode, doc.depth), (ColorMode::Grayscale, SampleType::U8 | SampleType::F32) | (ColorMode::Rgb, SampleType::F32))
}

impl LayerThumbDisplay {
    fn new(app: &PhotocraftApp, doc: &Document) -> Option<Self> {
        if !uses_thumbnail_display(doc) {
            return None;
        }
        let (canvas, _) = crate::canvas::canvas_display(app, doc, None);
        Some(Self { canvas: canvas? })
    }

    fn render(&self, surface: &Surface, frame: Rect, stretch: f32, request: &ThumbRequest, paper: &ThumbPaper) -> egui::ColorImage {
        let format = surface.format();
        let mut pixel = [0.0; 4];
        let (w, h, px) = reduced(frame, request.side, stretch, |x, y| {
            surface.read_pixel(x, y, &mut pixel[..format.channels()]);
            photocraft_raster::to_rgba(&format, &pixel)
        });
        let (w, h) = (w as i32, h as i32);
        let mut sampled = Buffer::transparent(Rect::new(0, 0, w, h));
        sampled.px = px;

        // The shared thumbnail painter blends its picture in sRGB. Composite the checker here
        // in linear light, including the fully transparent texels, so its grid stays continuous.
        let texels_per_point = paper.texels_per_point(request);
        let paper_at = |i: usize| paper.at(i, w as usize, texels_per_point).map(|v| srgb_to_linear(f32::from(v) / 255.0));
        // When the canvas accepts the linear sRGB values directly, keep the full range until
        // after blending. Other profiles use the shared canvas transform before the UI blend.
        if self.canvas.encode_srgb && self.canvas.transform.is_none() {
            for (i, pixel) in sampled.px.iter_mut().enumerate() {
                let a = pixel[3].clamp(0.0, 1.0);
                let paper = paper_at(i);
                if a > 0.0 {
                    for (value, paper) in pixel[..3].iter_mut().zip(paper) {
                        *value = *value * a + paper * (1.0 - a);
                    }
                } else {
                    pixel[..3].copy_from_slice(&paper);
                }
                pixel[3] = 1.0;
            }
            return crate::canvas::display_image(Some(&self.canvas), &sampled);
        }

        let shown = self.canvas.to_rgba8(&sampled);
        let pixels = shown
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .map(|(i, &[r, g, b, a])| {
                if a == 255 {
                    return egui::Color32::from_rgb(r, g, b);
                }
                let a = f32::from(a) / 255.0;
                let paper = paper_at(i);
                let blend = |v: u8, p: f32| linear_to_srgb(srgb_to_linear(f32::from(v) / 255.0) * a + p * (1.0 - a));
                let [r, g, b, _] = rgba8([blend(r, paper[0]), blend(g, paper[1]), blend(b, paper[2]), 1.0]);
                egui::Color32::from_rgb(r, g, b)
            })
            .collect();
        egui::ColorImage::new([w as usize, h as usize], pixels)
    }
}

impl<'a> PhotoThumbs<'a> {
    pub(crate) fn new(app: &'a PhotocraftApp, doc: &'a Document) -> Self {
        Self { app, doc, display: LayerThumbDisplay::new(app, doc), paper: ThumbPaper::of(app) }
    }

    fn display_for(&self, surface: &Surface) -> Option<&LayerThumbDisplay> {
        self.display.as_ref().filter(|_| surface.format().mode == self.doc.mode)
    }

    /// The document area of the frame a frame-row key belongs to, also where it runs past the canvas; `None` for
    /// other layers or an empty frame.
    fn frame_box(&self, key: &LayerThumb<LayerId>) -> Option<photocraft_geom::Rect> {
        let frame = self.doc.layer(key.layer)?.frame.as_ref()?;
        Some(frame.bounds()).filter(|r| !r.is_empty())
    }

    /// Whether the frame `id` holds content.
    fn frame_filled(&self, id: LayerId) -> bool {
        self.doc.layer(id).and_then(Layer::children).is_some_and(|c| !c.is_empty())
    }

    /// The layer whose pixels a key shows: a frame's content is its first child.
    fn source(&self, key: &LayerThumb<LayerId>) -> Option<&'a Layer> {
        let l = self.doc.layer(key.layer)?;
        match key.kind {
            LayerThumbKind::FrameContent => l.children().and_then(|c| c.first()),
            _ => Some(l),
        }
    }
}

fn rgba8(c: [f32; 4]) -> [u8; 4] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}

/// The most layer pixels a thumbnail texel averages along each axis (#12055).
const THUMB_SAMPLES: u32 = 4;

/// Document area `frame` reduced to a picture `side` pixels on its longer side, at `thumb_image`'s size: each texel
/// the premultiplied average of up to [`THUMB_SAMPLES`]² pixels spread evenly over its part of the frame, so fine
/// detail stays legible instead of aliasing to whichever pixel sits at the texel's centre (#12055); a texel spanning
/// one pixel or less reads the one at its centre. `stretch` scales the picture's width against its height (the view's
/// pixel aspect). `read` gives the straight RGBA of the pixel at document `(x, y)`; the result is straight RGBA, by rows.
fn reduced(frame: Rect, side: u32, stretch: f32, mut read: impl FnMut(i32, i32) -> [f32; 4]) -> (usize, usize, Vec<[f32; 4]>) {
    let (fw, fh) = (i64::from(frame.width().max(1)), i64::from(frame.height().max(1)));
    let wide = fw as f64 * f64::from(stretch);
    let scale = f64::from(side.max(1)) / wide.max(fh as f64);
    let (w, h) = (((wide * scale).round() as i64).max(1), ((fh as f64 * scale).round() as i64).max(1));
    // Samples per texel along each axis: the pixels a texel spans, at most THUMB_SAMPLES.
    let n = ((fw + w - 1) / w).max((fh + h - 1) / h).clamp(1, i64::from(THUMB_SAMPLES));
    // The document coordinates of the samples along an axis `len` pixels long from `origin`, `n` per texel of `count`.
    let samples = |origin: i32, len: i64, count: i64| -> Vec<i32> {
        (0..count * n).map(|s| origin.saturating_add(((2 * s + 1) * len / (2 * count * n)).min(len - 1) as i32)).collect()
    };
    let (xs, ys) = (samples(frame.x0, fw, w), samples(frame.y0, fh, h));
    let (n, w, h) = (n as usize, w as usize, h as usize);
    let mut out = Vec::with_capacity(w * h);
    for rows in ys.chunks_exact(n) {
        for cols in xs.chunks_exact(n) {
            let mut sum = [0.0f32; 4];
            for &y in rows {
                for &x in cols {
                    let [r, g, b, a] = read(x, y);
                    // A non-finite alpha counts as transparent, and a transparent sample adds nothing, so one bad
                    // pixel cannot spoil the texel; non-finite colour is shown as the canvas does (NaN black, inf
                    // clamped). Finite colour keeps its full range: 32-bit values above 1 are clipped by the display
                    // after the average, not before it.
                    let a = if a.is_finite() { a.clamp(0.0, 1.0) } else { 0.0 };
                    if a == 0.0 {
                        continue;
                    }
                    let [r, g, b] = [r, g, b].map(|v| match v {
                        v if v.is_nan() => 0.0,
                        v if v.is_infinite() => v.clamp(0.0, 1.0),
                        v => v,
                    });
                    for (total, v) in sum.iter_mut().zip([r * a, g * a, b * a, a]) {
                        *total += v;
                    }
                }
            }
            let [r, g, b, a] = sum;
            out.push(if a > 0.0 { [r / a, g / a, b / a, a / (n * n) as f32] } else { [0.0; 4] });
        }
    }
    (w, h, out)
}

/// [`reduced`] as a picture.
fn reduced_image(frame: Rect, side: u32, stretch: f32, read: impl FnMut(i32, i32) -> [f32; 4]) -> egui::ColorImage {
    let (w, h, px) = reduced(frame, side, stretch, read);
    let pixels = px.into_iter().map(|c| {
        let [r, g, b, a] = rgba8(c);
        egui::Color32::from_rgba_unmultiplied(r, g, b, a)
    });
    egui::ColorImage::new([w, h], pixels.collect())
}

impl ThumbSource<LayerThumb<LayerId>> for PhotoThumbs<'_> {
    fn revision(&self, key: &LayerThumb<LayerId>, request: &ThumbRequest) -> Revision {
        let Some(l) = self.source(key) else { return Revision::new(0) };
        let clip = key.contents == ThumbContents::LayerBounds;
        let generation = |s: &photocraft_raster::Surface| s.generation();
        let shown = match key.kind {
            LayerThumbKind::Pixels | LayerThumbKind::FrameContent => match &l.content {
                LayerContent::Fill(Fill::Solid(color)) => {
                    let shown = crate::solid_fill_ui::thumbnail_color(self.app, self.doc.id, l.id, *color);
                    Revision::of(&(shown.to_rgba8(), 1u8)).get()
                }
                LayerContent::Fill(f) => Revision::of(f).get(),
                _ => l.surface().map_or(0, generation),
            },
            LayerThumbKind::Mask => l.mask.as_ref().map_or(0, |m| m.surface.generation()),
            LayerThumbKind::VectorMask => l.vector_mask.as_ref().map_or(0, crate::mask_thumbs_ui::vector_fingerprint),
            LayerThumbKind::SmartFilterMask => match &l.content {
                LayerContent::Smart(sm) => sm.filter_mask.as_ref().map_or(1, |m| m.surface.generation()),
                _ => 0,
            },
            _ => 0,
        };
        // A tile that fails to read shows zeros, and its pixels again once it reads, without moving its surface's
        // generation: the scratch read-error generation moves with both (#16252).
        let scratch = crate::scratch_reads::generation();
        let area = crate::app::layer_thumb_area(self.doc, key.layer);
        let framed = self.frame_box(key).map(|r| (r.x0, r.y0, r.x1, r.y1, self.frame_filled(key.layer)));
        let revision = Revision::of(&(shown, clip, self.doc.size.width, self.doc.size.height, (area.x0, area.y0, area.x1, area.y1), scratch, framed));
        if !matches!(key.kind, LayerThumbKind::Pixels | LayerThumbKind::FrameContent) {
            return revision;
        }
        let display = l.surface().and_then(|surface| self.display_for(surface)).map(|display| display.canvas.key);
        let stretch = thumb_stretch(l, key, self.app.ui.view.display_aspect()).to_bits();
        Revision::of(&(revision.get(), display, self.paper.revision(), request.pixels_per_point.to_bits(), stretch))
    }

    fn render(&self, key: &LayerThumb<LayerId>, request: &ThumbRequest) -> ThumbRender {
        match self.picture(key, request) {
            // A layer's picture sits on the transparency grid; its masks have none.
            ThumbRender::Ready(image) if matches!(key.kind, LayerThumbKind::Pixels | LayerThumbKind::FrameContent) => {
                ThumbRender::Ready(self.paper.under(image, request))
            }
            render => render,
        }
    }
}

impl PhotoThumbs<'_> {
    /// The picture of `key`, with its transparency.
    fn picture(&self, key: &LayerThumb<LayerId>, request: &ThumbRequest) -> ThumbRender {
        let Some(l) = self.source(key) else { return ThumbRender::Blank };
        let canvas = self.doc.bounds();
        // A layer's own picture shows its artboard's board inside one; the masks show the canvas.
        let area = crate::app::layer_thumb_area(self.doc, key.layer);
        let size = |r: photocraft_geom::Rect| craft::behavior::PixelSize::new(r.width().max(1), r.height().max(1));
        let gray = |surface: &photocraft_raster::Surface| {
            let mut v = [0.0f32; 1];
            reduced_image(canvas, request.side, 1.0, |x, y| {
                surface.read_pixel(x, y, &mut v);
                let g = v[0].clamp(0.0, 1.0);
                [g, g, g, 1.0]
            })
        };
        match key.kind {
            LayerThumbKind::Mask => l.mask.as_ref().map_or(ThumbRender::Blank, |m| ThumbRender::Ready(gray(&m.surface))),
            LayerThumbKind::SmartFilterMask => match &l.content {
                LayerContent::Smart(sm) => match &sm.filter_mask {
                    Some(m) => ThumbRender::Ready(gray(&m.surface)),
                    None => ThumbRender::Ready(thumb_image(size(canvas), request.side, |_, _| [255, 255, 255, 255])),
                },
                _ => ThumbRender::Blank,
            },
            LayerThumbKind::VectorMask => l
                .vector_mask
                .as_ref()
                .map_or(ThumbRender::Blank, |m| ThumbRender::Ready(crate::mask_thumbs_ui::vector_thumb_image(self.doc, m, request.side as usize))),
            // A frame's own cell: mid grey, with a white rect at the frame's place once it has content (#20356).
            LayerThumbKind::Pixels if l.frame.is_some() => {
                let place = self.frame_box(key).filter(|_| self.frame_filled(l.id)).unwrap_or(photocraft_geom::Rect::EMPTY);
                ThumbRender::Ready(thumb_image(size(area), request.side, |x, y| {
                    let (x, y) = (area.x0 + x as i32, area.y0 + y as i32);
                    let inside = x >= place.x0 && x < place.x1 && y >= place.y0 && y < place.y1;
                    if inside { [255, 255, 255, 255] } else { [128, 128, 128, 255] }
                }))
            }
            _ => match &l.content {
                LayerContent::Group(_) | LayerContent::Adjustment(_) | LayerContent::Text(_) if key.kind == LayerThumbKind::Pixels => ThumbRender::Blank,
                LayerContent::Fill(Fill::Solid(color)) => {
                    let rgba = crate::solid_fill_ui::thumbnail_color(self.app, self.doc.id, l.id, *color).to_rgba8();
                    ThumbRender::Ready(thumb_image(size(area), request.side, |_, _| rgba))
                }
                LayerContent::Fill(f @ Fill::Gradient { .. }) => {
                    crate::gradient_ui::thumbnail_image(f, request.side).map_or(ThumbRender::Blank, ThumbRender::Ready)
                }
                LayerContent::Fill(_) => ThumbRender::Ready(thumb_image(size(area), request.side, |_, _| [128, 128, 128, 255])),
                _ => {
                    let Some(surface) = l.surface() else { return ThumbRender::Blank };
                    // A frame's content shows at the frame's place and aspect (#20356).
                    let frame = match self.frame_box(key) {
                        Some(place) if key.kind == LayerThumbKind::FrameContent => place,
                        _ => crate::app::layer_thumb_frame(l, area, key.contents == ThumbContents::LayerBounds),
                    };
                    let stretch = thumb_stretch(l, key, self.app.ui.view.display_aspect());
                    if let Some(display) = self.display_for(surface) {
                        return ThumbRender::Ready(display.render(surface, frame, stretch, request, &self.paper));
                    }
                    let n = surface.channels();
                    let mut px = [0.0f32; 8];
                    ThumbRender::Ready(reduced_image(frame, request.side, stretch, |x, y| {
                        let Some(px) = px.get_mut(..n) else { return [0.0; 4] };
                        surface.read_pixel(x, y, px);
                        photocraft_raster::to_rgba(&surface.format(), px)
                    }))
                }
            },
        }
    }
}

/// The `select.loadSelection` params of a Select Pixels pick on `layer`'s thumbnail.
pub(crate) fn select_pixels(layer: LayerId) -> Value {
    json!({"channel": "transparency", "layer": layer.0, "operation": "new"})
}

#[cfg(test)]
#[path = "../layers_hidden_name_tests.rs"]
mod layers_hidden_name_tests;

#[cfg(test)]
#[path = "layers_vector_mask_menu_tests.rs"]
mod layers_vector_mask_menu_tests;

#[cfg(test)]
#[path = "indexed_background_name_tests.rs"]
mod indexed_background_name_tests;

#[cfg(test)]
#[path = "layers_effects_menu_effect_entries_tests.rs"]
mod layers_effects_menu_effect_entries_tests;

#[cfg(test)]
#[path = "../layers_background_italic_tests.rs"]
mod layers_background_italic_tests;

#[cfg(test)]
#[path = "layers_thumbnail_menu_tests.rs"]
mod layers_thumbnail_menu_tests;

#[cfg(test)]
#[path = "layers_group_mask_menu_tests.rs"]
mod layers_group_mask_menu_tests;

#[cfg(test)]
#[path = "layers_row_menu_copy_css_svg_tests.rs"]
mod layers_row_menu_copy_css_svg_tests;

#[cfg(test)]
#[path = "layers_row_menu_type_entries_tests.rs"]
mod layers_row_menu_type_entries_tests;

#[cfg(test)]
#[path = "layers_several_selected_values_tests.rs"]
mod layers_several_selected_values_tests;

#[cfg(test)]
#[path = "layers_row_menu_fits_tests.rs"]
mod layers_row_menu_fits_tests;

#[cfg(test)]
#[path = "../layers_thumbnail_display_colours_tests.rs"]
mod layers_thumbnail_display_colours_tests;

#[cfg(test)]
#[path = "../layers_thumbnail_detail_tests.rs"]
mod layers_thumbnail_detail_tests;

#[cfg(test)]
#[path = "../layers_frame_row_cells_tests.rs"]
mod layers_frame_row_cells_tests;

#[cfg(test)]
#[path = "../layers_video_badge_tests.rs"]
mod layers_video_badge_tests;

#[cfg(test)]
#[path = "../layers_no_thumbnails_glyph_tests.rs"]
mod layers_no_thumbnails_glyph_tests;

#[cfg(test)]
#[path = "layers_row_menu_shortcut_hints_tests.rs"]
mod layers_row_menu_shortcut_hints_tests;

#[cfg(test)]
#[path = "layers_row_menu_leave_out_tests.rs"]
mod layers_row_menu_leave_out_tests;

#[cfg(test)]
#[path = "../layers_clipping_base_underline_tests.rs"]
mod layers_clipping_base_underline_tests;

#[cfg(test)]
#[path = "layers_group_arrow_menu_tests.rs"]
mod layers_group_arrow_menu_tests;

#[cfg(test)]
#[path = "layers_inherited_tag_colour_tests.rs"]
mod layers_inherited_tag_colour_tests;
#[cfg(test)]
#[path = "layers_row_menu_adjustment_entries_tests.rs"]
mod layers_row_menu_adjustment_entries_tests;

#[cfg(test)]
#[path = "layers_indexed_lock_row_tests.rs"]
mod layers_indexed_lock_row_tests;

#[cfg(test)]
#[path = "layers_lock_all_greyed_fields_tests.rs"]
mod layers_lock_all_greyed_fields_tests;

#[cfg(test)]
#[path = "layers_footer_fx_mask_greyed_tests.rs"]
mod layers_footer_fx_mask_greyed_tests;

#[cfg(test)]
#[path = "layers_blend_list_greyed_tests.rs"]
mod layers_blend_list_greyed_tests;

#[cfg(test)]
#[path = "layers_inherited_lock_icon_tests.rs"]
mod layers_inherited_lock_icon_tests;
#[cfg(test)]
#[path = "layers_row_tip_tests.rs"]
mod layers_row_tip_tests;

#[cfg(test)]
#[path = "../layers_thumbnail_transparency_grid_tests.rs"]
mod layers_thumbnail_transparency_grid_tests;
