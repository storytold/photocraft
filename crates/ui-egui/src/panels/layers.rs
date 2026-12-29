use std::sync::LazyLock;

use craft::layers::ui::tree::{LayerInfo, LayerProperties, LayerSelection, LayerTree, SubRowGroup, SubRows};
use craft::ui::contract::{Entry, PlainData, Tracked};
use craft::ui::runtime::env::with_env;

use super::{BlendMode, LayerId, PhotocraftApp};

// ----------------------------------------------------------------------------- layers

/// The Layers panel's blend modes: Photoshop's, plus the layer's own Paint.NET mode when it has one
/// (an imported `.pdn`), so the menu matches Photoshop's for every other layer.
pub(crate) fn blend_options(groups: bool, current: BlendMode) -> Vec<(BlendMode, &'static str)> {
    let own = Some(current).filter(|m| !m.has_psd_equivalent());
    std::iter::once(BlendMode::PassThrough).filter(|_| groups).chain(BlendMode::LAYER_MODES).chain(own).map(|m| (m, m.label())).collect()
}

pub(super) fn layers(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    use craft::layers::ui::panel::LayersPanel;
    use craft::layers::ui::thumbs::LayerThumb;
    use craft::ui::contract::Bind;
    use craft::ui::primitives::textures::{ThumbnailOptions, Thumbnails};

    use super::layers_tree::{self, PhotoThumbs};

    // A Move-way pick of a layer opens its groups only when the Move option says so (#11381).
    let reveal = app.pending_reveal;
    let ctx = ui.ctx().clone();
    // A press here commits a pending crop before the rows are built, so it acts on the cropped document (#17660).
    let shown_doc = app.session.active().map(|st| st.doc.id);
    let holds_menu = crate::crop_ui::commit_on_panel_press(app, ui);
    // A paused action the commit resumed can make another document active: this press stops here, not on that one.
    if app.session.active().map(|st| st.doc.id) != shown_doc {
        ctx.request_repaint();
        return;
    }
    // Thumbnail Contents is the clip preference alone, so the panel reads it each pass.
    app.ui.layers_settings.options.thumbnail_contents = crate::layers_panel_ui::thumbnail_contents(app);
    let Some(st) = app.session.active_tracked() else {
        layers_tree::no_model(app);
        static TREE: LazyLock<Tracked<EmptyLayers>> = LazyLock::new(|| Tracked::new(EmptyLayers));
        with_env(
            ui,
            |set| {
                set.enabled = Some(false);
                set.id_salt = Some(egui::Id::unique("layers-without-document"));
            },
            |ui| {
                let _ =
                    LayersPanel::new(&TREE).settings(&app.ui.layers_settings).filter(Bind::given(app.ui.layer_filter.clone())).footer(disabled_footer).show(ui);
            },
        );
        return;
    };
    // A pending crop lists its own rows in place of the layers (#17661).
    if let Some(rows) = crate::layer_row_ui::CropRows::of(app) {
        crop_rows(app, ui, st, rows);
        return;
    }
    // While the drag shows another document, its rows take no drop.
    let foreign = crate::layer_transfer::source(app, &ctx).is_some_and(|source| source != st.doc.id);
    let settings = &app.ui.layers_settings;
    // The tree borrows the app for the pass, so the filter is bound through a copy and stored back after it.
    let mut filter = app.ui.layer_filter.clone();
    let before = filter.clone();
    let picked = crate::smart_ui::selected(&app.smart_filter_picks, &st.doc, st.active_layer);
    let model = layers_tree::model(app, st, &filter, foreign, picked);
    let Some(tree) = &*model else { return };
    let thumbs = Thumbnails::<LayerThumb<LayerId>>::in_context(&ctx, "photocraft-layer-thumbs", ThumbnailOptions::new());
    let source = PhotoThumbs::new(app, &st.doc);
    let mut panel = LayersPanel::new(tree).settings(settings).thumbnails(&thumbs, &source).filter(Bind::bound(&mut filter)).document(st.doc.id);
    if !holds_menu {
        panel = panel.row_menu(|target| layers_tree::row_menu_rows(app, tree, target));
    }
    if let Some((id, groups)) = reveal {
        panel = panel.reveal(id, groups);
    }
    if let Some(key) = crate::shortcuts::chord(app, "layer.hideLayers") {
        panel = panel.visibility_key(key);
    }
    if app.find_layers_focus {
        panel = panel.focus_filter_name();
    }
    if let Some(id) = app.layers_rename {
        panel = panel.start_rename(id);
    }
    let out = panel.show(ui);
    if out.requests_taken {
        crate::layer_reveal::take(app);
        app.find_layers_focus = false;
        app.layers_rename = None;
    }
    if filter != before {
        app.ui.layer_filter = filter;
    }
    if out.hovered.is_some() {
        app.hover_layer = out.hovered;
    }
    // Preview on Canvas When Reordering Layers: the move the release would make.
    match out.drop_preview.as_ref().filter(|_| app.ui.layers_settings.options.preview_on_canvas_when_reordering) {
        Some(mv) => crate::layers_panel_ui::preview_reorder(app, &super::layers_events::move_params(mv)),
        None => app.reorder_preview = None,
    }
    super::layers_events::apply_layers_events(app, &ctx, out.events);
}

/// A Layers panel with no document, selection or rows.
#[derive(PlainData)]
struct EmptyLayers;

#[derive(Clone, Debug, Eq, Hash, PartialEq, PlainData)]
enum EmptyLayerId {}

impl LayerTree for EmptyLayers {
    type Id = EmptyLayerId;

    fn children(&self, _parent: Option<&Self::Id>) -> Vec<Self::Id> {
        Vec::new()
    }

    fn parent(&self, id: &Self::Id) -> Option<Self::Id> {
        match *id {}
    }

    fn is_open(&self, id: &Self::Id) -> bool {
        match *id {}
    }

    fn effects_open(&self, id: &Self::Id) -> bool {
        match *id {}
    }

    fn info(&self, id: &Self::Id) -> LayerInfo {
        match *id {}
    }

    fn selection(&self) -> LayerSelection<Self::Id> {
        LayerSelection::default()
    }

    fn sub_rows(&self, id: &Self::Id, _group: SubRowGroup) -> Option<SubRows> {
        match *id {}
    }

    fn properties(&self) -> Option<LayerProperties> {
        None
    }

    fn blend_modes(&self, _group: bool, current: &str) -> Vec<Entry<String>> {
        let mode = BlendMode::from_key(current).unwrap_or(BlendMode::Normal);
        vec![Entry::new(mode.key().to_string(), tl!(mode.label()).to_string())]
    }
}

/// The Layers panel during a pending crop in default mode: the Crop Preview row (and the Background row) in place of
/// the layers, the Kind filter, the locks, Fill and the footer greyed. The rows only show: what the user does in the
/// panel changes nothing until the crop is committed or cancelled.
fn crop_rows(app: &PhotocraftApp, ui: &mut egui::Ui, st: &craft::ui::contract::Tracked<photocraft_engine::DocState>, rows: crate::layer_row_ui::CropRows) {
    use craft::layers::ui::filter::LayerFilterBar;
    use craft::layers::ui::panel::LayersPanel;
    use craft::layers::ui::thumbs::LayerThumb;
    use craft::ui::contract::Bind;
    use craft::ui::primitives::textures::{ThumbnailOptions, Thumbnails};

    let ctx = ui.ctx().clone();
    let settings = &app.ui.layers_settings;
    // The filter bar is shown greyed above the panel, which draws none of its own.
    if settings.show_filters {
        let filter = app.ui.layer_filter.clone();
        with_env(
            ui,
            |set| set.enabled = Some(false),
            |ui| {
                let _ = LayerFilterBar::new(Bind::given(filter)).show(ui);
            },
        );
    }
    let tree = Tracked::new(rows);
    let thumbs = Thumbnails::<LayerThumb<photocraft_doc::LayerId>>::in_context(&ctx, "photocraft-layer-thumbs", ThumbnailOptions::new());
    let source = crate::layer_row_ui::CropThumbs::new(&st.doc, st.revision(), app.session.tools.background);
    let _ = LayersPanel::new(&tree).settings(settings).thumbnails(&thumbs, &source).filter_bar(false).footer(disabled_footer).document(st.doc.id).show(ui);
}

/// The panel's disabled footer has no menu openers or layer drop targets.
fn disabled_footer(ui: &mut egui::Ui) {
    use craft::behavior::IconId;
    use craft::layers::ui::panel::LayersPanelWords;
    use craft::ui::primitives::IconSpec;
    use craft::ui::runtime::env::Env;
    use craft::ui::sections::{FooterAction, FooterBar};

    let words = Env::of(ui).words::<LayersPanelWords>();
    let icon = |name: &'static str| IconSpec::svg(IconId::new(name));
    let actions = [
        FooterAction::new(icon("trash"), tl!("Delete layer").to_string()),
        FooterAction::new(icon("new_layer"), words.new_layer.clone()),
        FooterAction::new(icon("new_folder"), words.new_group.clone()),
        FooterAction::new(icon("adjustment_layer"), words.add_adjustment.clone()),
        FooterAction::new(icon("layer_mask"), words.add_mask.clone()),
        FooterAction::new(icon("fx"), words.add_style.clone()),
        FooterAction::new(icon("link_layers"), words.link_layers.clone()),
    ];
    let _ = FooterBar::actions(actions.map(|action| action.enabled(false))).show_footer(ui);
}

#[cfg(test)]
#[path = "layers_no_document_tests.rs"]
mod no_document_tests;
