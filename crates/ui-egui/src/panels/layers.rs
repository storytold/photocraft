use std::sync::LazyLock;

use craft::layers::ui::panel::LayersFooter;
use craft::layers::ui::tree::{LayerInfo, LayerProperties, LayerRowKey, LayerSelection, LayerTree, SubRowGroup, SubRows};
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

/// Files the OS drops on the Layers panel: taken anywhere over the panel, with the pointer.
struct LayersFileDrop(egui::Rect);

impl craft::ui::contract::DropTarget<craft::ui::contract::OsFiles> for LayersFileDrop {
    type Drop = (craft::ui::contract::OsFiles, egui::Pos2);

    fn accept(&self, files: &craft::ui::contract::OsFiles, at: egui::Pos2, _op: craft::ui::contract::DropOperation) -> Option<Self::Drop> {
        (!files.files.is_empty()).then(|| (files.clone(), at))
    }

    fn mark(&self, _drop: &Self::Drop) -> craft::ui::contract::DropMark {
        craft::ui::contract::DropMark::Into(self.0)
    }
}

/// In Quick Mask the active layer's row takes the Quick Mask overlay colour at the overlay's opacity over its
/// selection fill, also with a layer mask on that layer (#17796). Several selected layers were not measured: their rows
/// keep the plain selection fill, as out of Quick Mask.
pub(crate) fn quick_mask_row_tint(st: &photocraft_engine::DocState) -> Option<craft::ui::style::DataColor> {
    let mask = st.doc.quick_mask.as_ref()?;
    if st.selected_layers().len() > 1 {
        return None;
    }
    let [r, g, b, _] = mask.color.to_rgba8();
    let alpha = (mask.opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(craft::ui::style::DataColor::new(egui::Color32::from_rgba_unmultiplied(r, g, b, alpha)))
}

/// The Layers panel. Its Opacity and Fill fields take the options bar's keys: Enter commits and Escape puts back the
/// value, and both leave the field, so the next single-key shortcut reaches the app (#19861). Tab still moves between
/// the two fields. Files dropped from the OS onto the panel are placed beside its rows.
pub(super) fn layers(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let keys = |set: &mut craft::ui::runtime::env::Overrides| {
        set.values.set(craft::ui::text::NumberKeys::Bar);
    };
    with_env(ui, keys, |ui| layers_body(app, ui));
}

fn layers_body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    use craft::layers::ui::panel::LayersPanel;
    use craft::layers::ui::thumbs::LayerThumb;
    use craft::ui::contract::Bind;
    use craft::ui::primitives::textures::{ThumbnailOptions, Thumbnails};

    use super::layers_tree::{self, PhotoThumbs};

    // A Move-way pick of a layer opens its groups only when the Move option says so (#11381).
    let reveal = app.pending_reveal;
    let ctx = ui.ctx().clone();
    // A press here commits a pending crop before the rows are built, so it acts on the cropped document (#17660).
    let holds_menu = crate::crop_ui::commit_on_panel_press(app, ui);
    // Thumbnail Contents is the clip preference alone, so the panel reads it each pass.
    app.ui.layers_settings.options.thumbnail_contents = crate::layers_panel_ui::thumbnail_contents(app);
    let Some(st) = app.session.active_tracked() else {
        app.drop_layers = None;
        layers_tree::no_model(app);
        static TREE: LazyLock<Tracked<EmptyLayers>> = LazyLock::new(|| Tracked::new(EmptyLayers));
        with_env(
            ui,
            |set| {
                set.enabled = Some(false);
                set.id_salt = Some(egui::Id::unique("layers-without-document"));
            },
            |ui| {
                let _ = LayersPanel::new(&TREE)
                    .settings(&app.ui.layers_settings)
                    .filter(Bind::given(app.ui.layer_filter.clone()))
                    .filter_switch(Bind::given(!app.ui.layer_filter_off))
                    .footer(LayersFooter::Host(Box::new(disabled_footer)))
                    .show(ui);
            },
        );
        return;
    };
    // A pending crop lists its own rows in place of the layers (#17661).
    if let Some(rows) = crate::layer_row_ui::CropRows::of(app) {
        app.drop_layers = None;
        crop_rows(app, ui, st, rows);
        return;
    }
    // While the drag shows another document, its rows take no drop.
    let foreign = crate::layer_transfer::source(app, &ctx).is_some_and(|source| source != st.doc.id);
    let settings = &app.ui.layers_settings;
    // The tree borrows the app for the pass, so the filter and its switch (#18186) are bound through copies and stored
    // back after it.
    let mut filter = app.ui.layer_filter.clone();
    let before = filter.clone();
    let mut on = !app.ui.layer_filter_off;
    let picked = crate::smart_ui::selected(&app.smart_filter_picks, &st.doc, st.active_layer);
    let model = layers_tree::model(app, st, crate::layer_filter_ui::listing(&app.ui), foreign, picked);
    let Some(tree) = &*model else { return };
    let thumbs = Thumbnails::<LayerThumb<LayerId>>::in_context(&ctx, "photocraft-layer-thumbs", ThumbnailOptions::new());
    let source = PhotoThumbs::new(app, &st.doc);
    let hold = transform_hold(app);
    // Hover layer bounds › Panel Color tints the hovered row, from the row and from the canvas rollover (#18994).
    let tint = craft::ui::style::DataColor::new(crate::move_hover::hover_panel_tint(app));
    let mut panel = LayersPanel::new(tree)
        .settings(settings)
        .thumbnails(&thumbs, &source)
        .filter(Bind::bound(&mut filter))
        .filter_switch(Bind::bound(&mut on))
        // An on filter that lists no row says so, as Selected with nothing selected does (#10882).
        .no_matches_message(tl!("No layers match the filter."))
        .document(st.doc.id)
        .hover_tint(tint)
        .blend_controls_enabled(!hold.blend)
        .fill_enabled(!hold.fill)
        .filter_controls_enabled(!hold.filter)
        .lock_buttons_enabled(!hold.locks);
    if let Some(tint) = quick_mask_row_tint(st) {
        panel = panel.selected_tint(tint);
    }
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
        panel = panel.start_rename(LayerRowKey::Layer(id));
    }
    // Waiting Remove strokes hold the tool in their own state: the panel runs in a disabled scope,
    // so it is drawn greyed and takes no pick of the active layer until the bar's Apply or Reset
    // all strokes answers them (#12545). `panel`'s version in `region_versions` holds this state,
    // or the memoized body would replay the other look.
    // A Type Mask keeps the original row selected, but takes no Layers-panel interaction.
    let waiting = crate::retouch_ui::bar::strokes_wait(app) || crate::type_tool::mask_editing(app);
    // The scope only stands while strokes wait: a child scope renames the rows' widget ids, and a press that commits a
    // pending crop (#17660) lands on rows whose ids the pass before it (the crop's own rows) did not have to match.
    let out = if waiting { with_env(ui, |set| set.enabled = Some(false), |ui| panel.show(ui)) } else { panel.show(ui) };
    let doc_id = st.doc.id;
    // A press in the panel marks the key focus it gives the rows as a click's; the mark lasts while the rows keep the
    // focus, and goes once they lose it with the pointer at rest (Tab elsewhere, a click on another panel).
    let panel = ui.max_rect();
    let (pressed_here, pointer_busy) = ctx.input(|i| {
        let here = i.pointer.any_pressed() && i.pointer.press_origin().is_some_and(|at| panel.contains(at));
        (here, i.pointer.any_down() || i.pointer.any_released())
    });
    // A measuring run or a replay reports no focus: only the real run's says where the keys go.
    if out.requests_taken {
        app.layers_rows_clicked = pressed_here || (app.layers_rows_clicked && (out.focused || pointer_busy));
        app.layers_rows_focus = if out.focused { ctx.memory(|m| m.focused()) } else { None };
        let held = &mut app.layers_held_arrows;
        held.panel = Some(panel);
        // The press is taken once a pass after it runs with the pointer at rest and no row event left to apply.
        held.settled |= !held.events.is_empty() && !pointer_busy && out.events.is_empty();
    }
    if out.requests_taken {
        crate::layer_reveal::take(app);
        app.find_layers_focus = false;
        app.layers_rename = None;
    }
    if filter != before || on == app.ui.layer_filter_off {
        let was = crate::layer_filter_ui::selected::isolating(&app.ui);
        app.ui.layer_filter = filter;
        app.ui.layer_filter_off = !on;
        // Starting or ending Selected, by its type or the switch, takes or drops its set (#10882).
        if let Err(error) = crate::layer_filter_ui::selected::sync(app, was) {
            app.ui.status = error;
            app.ui.status_error = true;
        }
    }
    // A replay reports no hover: only the real run's says where the pointer is, and a replay keeps the last one.
    if out.requests_taken {
        app.hover_layer = out.hovered;
    }
    // Preview on Canvas When Reordering Layers: the move the release would make.
    match out.drop_preview.as_ref().filter(|_| app.ui.layers_settings.options.preview_on_canvas_when_reordering) {
        Some(mv) => crate::layers_panel_ui::preview_reorder(app, &super::layers_events::move_params(mv)),
        None => app.reorder_preview = None,
    }
    if out.requests_taken {
        crate::haptics::on_layer_drop(app, out.drop_preview);
    }
    // Record the Layers panel's geometry and last listed row for external file drops. Both docked
    // (`Background`) and floating in-root (`Middle`) Layers panels take drops; `finish_external_drop`
    // (called from `panel_docking::show` outside `DockArea` / `MemoView`) refreshes `frame`/`slots`
    // and registers `zone_target` on every visible frame, including memoized replays (#24071).
    if waiting || ctx.viewport_id() != egui::ViewportId::ROOT || !matches!(ui.layer_id().order, egui::Order::Background | egui::Order::Middle) {
        app.drop_layers = None;
    } else {
        let list = out.response.rect.intersect(ui.clip_rect());
        let hovered = app.hover_layer.filter(|&id| app.session.active().is_some_and(|st| st.doc.layer(id).is_some()));
        let slots = hovered.map(|id| vec![(list, id)]).unwrap_or_default();
        let last = last_listed_row(&**tree, crate::layer_filter_ui::listing(&app.ui), None);
        app.drop_layers = Some(crate::file_open::DropLayers { doc: doc_id, frame: ctx.cumulative_frame_nr(), layer: Some(ui.layer_id()), list, slots, last });
    }
    super::layers_events::apply_layers_events(app, &ctx, out.events);
}

/// Keeps the Layers panel's external file drop zone live on every visible pass, including
/// `DockArea` / `MemoView` replays where `layers_body` did not re-run (#24071). Called outside
/// `DockArea` from `panel_docking::show` while Layers is in front; hiding or tabbing away clears
/// `app.drop_layers`. `zone_target` enforces layer stacking and blocks modals/covering overlays,
/// and `DropLayers::layer` applies the same top-layer check for `drop_to` (web and window-wide drops).
pub(super) fn finish_external_drop(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let Some(active_doc) = app.session.active().map(|st| st.doc.id) else {
        app.drop_layers = None;
        return;
    };
    let hovered = app.hover_layer.filter(|&id| app.session.active().is_some_and(|st| st.doc.layer(id).is_some()));
    let (layer, list) = match app.drop_layers.as_mut() {
        Some(dl) if dl.doc == active_doc => {
            let Some(layer) = dl.layer else { return };
            dl.frame = ctx.cumulative_frame_nr();
            dl.slots = hovered.map(|id| vec![(dl.list, id)]).unwrap_or_default();
            (layer, dl.list)
        }
        _ => return,
    };
    let zone = craft::ui::contract::DropZone::new(layer, list);
    if let Some((files, at)) = craft::ui::runtime::drag::zone_target(ui, egui::Id::unique("layers-file-drop"), zone, &LayersFileDrop(list)) {
        let slot = app.layers_drop_at(&ctx, at).flatten();
        app.open_dropped(&ctx, files.files, crate::file_open::DropTo::Layers(slot));
    }
}

/// The bottom-most visible row `tree` lists under `parent`, in panel order: a listed layer, then
/// the rows of an open group, bounded at [`photocraft_doc::MAX_GROUP_DEPTH`] so deeply nested or
/// malformed trees never overflow the stack. Used when a file is dropped in the empty space below
/// the last row.
fn last_listed_row(
    tree: &impl LayerTree<Id = photocraft_doc::LayerId>,
    filter: &craft::layers::ui::filter::LayerFilter,
    parent: Option<&photocraft_doc::LayerId>,
) -> Option<photocraft_doc::LayerId> {
    last_listed_row_within(tree, filter, parent, 0)
}

fn last_listed_row_within(
    tree: &impl LayerTree<Id = photocraft_doc::LayerId>,
    filter: &craft::layers::ui::filter::LayerFilter,
    parent: Option<&photocraft_doc::LayerId>,
    depth: usize,
) -> Option<photocraft_doc::LayerId> {
    let mut last = None;
    for id in tree.children(parent) {
        if tree.listed(&id, filter) {
            last = Some(id);
        }
        if depth < photocraft_doc::MAX_GROUP_DEPTH
            && tree.is_open(&id)
            && let Some(child) = last_listed_row_within(tree, filter, Some(&id), depth + 1)
        {
            last = Some(child);
        }
    }
    last
}

/// What a layer Free Transform holds in the Layers panel's header; the rows and the footer stay live.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) struct TransformHold {
    /// Blend mode, Opacity and Fill (and with them the whole header's look of a held live shape).
    pub blend: bool,
    /// Fill alone.
    pub fill: bool,
    /// The filter bar: the Kind filter and its on/off switch.
    pub filter: bool,
    /// The Lock caption and its buttons.
    pub locks: bool,
}

/// What the open layer Free Transform holds in the header. A live shape's box holds the whole header from the moment
/// it opens (#17889). Once the box has been changed, a pixel, type or linked smart object layer's box holds the filter
/// bar and the lock row, and a linked smart object's its Fill as well; blend mode and Opacity stay editable (#20038).
/// An unchanged box holds nothing there, and the other kinds (embedded smart objects among them) keep the header.
/// The preview identifies its document: another active document must not inherit the held header.
/// Selection outlines, masks/channels and path transforms keep their existing panel behavior.
pub(super) fn transform_hold(app: &PhotocraftApp) -> TransformHold {
    use photocraft_doc::{LayerContent, SmartSource};
    let (Some(transform), Some(preview), Some(st)) = (&app.ui.transform, &app.transform_preview, app.session.active()) else {
        return TransformHold::default();
    };
    let layer_box =
        preview.session == transform.id && preview.doc.id == st.doc.id && !transform.selection && transform.target.is_none() && transform.path.is_none();
    let Some(layer) = st.doc.layer(photocraft_doc::LayerId(transform.layer)).filter(|_| layer_box) else {
        return TransformHold::default();
    };
    // A box over several layers holds the whole header when any of them is a live shape, not only the primary one.
    let live_shape =
        |id: &u64| st.doc.layer(photocraft_doc::LayerId(*id)).is_some_and(|layer| matches!(&layer.content, LayerContent::Shape(shape) if shape.live.is_some()));
    if transform.layers.iter().any(live_shape) {
        return TransformHold { blend: true, fill: true, filter: true, locks: true };
    }
    // Content-Aware Scale's box is not Free Transform's: it keeps the header as before.
    let changed = || transform.content_aware.is_none() && !transform.untouched();
    let row = TransformHold { filter: true, locks: true, ..TransformHold::default() };
    match &layer.content {
        LayerContent::Shape(shape) if shape.live.is_some() => TransformHold { blend: true, fill: true, filter: true, locks: true },
        LayerContent::Raster(_) | LayerContent::Text(_) if changed() => row,
        LayerContent::Smart(smart) if matches!(smart.source, SmartSource::Linked { .. }) && changed() => TransformHold { fill: true, ..row },
        _ => TransformHold::default(),
    }
}

/// Arrow keys held after a press on the Layers panel, until a pass of the panel has taken the press.
#[derive(Default)]
pub(crate) struct HeldArrows {
    events: Vec<egui::Event>,
    frames: u8,
    settled: bool,
    /// The panel's area in its last pass: only a press there holds the arrows.
    panel: Option<egui::Rect>,
}

/// Frames held arrows wait at most, for a panel that draws no pass after the press.
const HOLD_FRAMES: u8 = 8;

fn is_arrow(event: &egui::Event) -> bool {
    matches!(event, egui::Event::Key { key: egui::Key::ArrowLeft | egui::Key::ArrowRight | egui::Key::ArrowUp | egui::Key::ArrowDown, .. })
}

/// The arrow keys of rows a click focused go to the tool, as they do with the canvas focused: the Move tool nudges the
/// selected layers, a selection tool moves the outline (`move_mods::arrow_key`). A click on a row does not take the
/// arrows from the canvas in the reference application. A key the tool does not use stays for the rows, and rows
/// reached with Tab keep their arrows. Runs on the frame's raw input, before the rows' key focus takes the keys.
///
/// The rows must still hold the focus the panel's last drawn pass saw, so another control that took the focus keeps
/// its keys. An open Free Transform or symmetry box leaves the rows their arrows: the box's own keys belong to the
/// canvas, and a nudge would move the layer outside the box. Arrows after a press on the panel in the same batch wait,
/// in order, until the panel has taken the press: it may select another row, whose layers they then move. While the
/// rows take the arrows, so do arrows after a press anywhere else (a canvas click may select other layers first).
pub(crate) fn arrows_to_tool(app: &mut PhotocraftApp, ctx: &egui::Context, raw: &mut egui::RawInput) {
    let rows_focus = app.layers_rows_focus;
    let focused = rows_focus.is_some() && ctx.memory(|m| m.focused()) == rows_focus;
    let canvas_box = app.ui.transform.is_some() || app.ui.symmetry_transform.is_some();
    let routed = app.layers_rows_clicked && focused && !canvas_box && !ctx.text_edit_focused();
    let held = &mut app.layers_held_arrows;
    if !held.events.is_empty() {
        held.frames += 1;
        if held.settled || held.frames > HOLD_FRAMES {
            let events = std::mem::take(&mut held.events);
            (held.frames, held.settled) = (0, false);
            raw.events.splice(0..0, events);
        } else {
            // Later arrows queue behind the held ones.
            let (arrows, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut raw.events).into_iter().partition(is_arrow);
            raw.events = rest;
            held.events.extend(arrows);
            ctx.request_repaint();
            return;
        }
    }
    let holds = |e: &egui::Event| matches!(e, egui::Event::PointerButton { pressed: true, pos, .. } if routed || held.panel.is_some_and(|r| r.contains(*pos)));
    if let Some(press) = raw.events.iter().position(holds) {
        let (arrows, rest): (Vec<_>, Vec<_>) = raw.events.split_off(press + 1).into_iter().partition(is_arrow);
        raw.events.extend(rest);
        if !arrows.is_empty() {
            held.events = arrows;
            ctx.request_repaint();
        }
    }
    if !routed {
        return;
    }
    let platform = craft::keymap::Platform::current();
    let time = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
    let outline_open = app.canvas_tools.selection.outline_open();
    raw.events.retain(|event| {
        let egui::Event::Key { key, pressed: true, modifiers, .. } = event else { return true };
        let direction = match key {
            egui::Key::ArrowLeft => egui::vec2(-1.0, 0.0),
            egui::Key::ArrowRight => egui::vec2(1.0, 0.0),
            egui::Key::ArrowUp => egui::vec2(0.0, -1.0),
            egui::Key::ArrowDown => egui::vec2(0.0, 1.0),
            _ => return true,
        };
        let mods = craft::keymap::Mods::from_egui(modifiers, platform);
        !crate::move_mods::arrow_key(app, direction, mods, time, outline_open)
    });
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

    fn sub_rows_open(&self, id: &Self::Id, _group: SubRowGroup) -> bool {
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
    use craft::layers::ui::panel::LayersPanel;
    use craft::layers::ui::thumbs::LayerThumb;
    use craft::ui::contract::Bind;
    use craft::ui::primitives::textures::{ThumbnailOptions, Thumbnails};

    let ctx = ui.ctx().clone();
    let settings = &app.ui.layers_settings;
    // The panel draws its own filter bar greyed, in the place it has over the layers, so a press that commits the crop
    // lands on the row now in its place (#21144).
    let keys = rows.keys;
    let tree = Tracked::new(rows);
    let thumbs = Thumbnails::<LayerThumb<photocraft_doc::LayerId>>::in_context(&ctx, "photocraft-layer-thumbs", ThumbnailOptions::new());
    let source = crate::layer_row_ui::CropThumbs::new(&st.doc, keys, st.revision(), app.session.tools.background);
    let _ = LayersPanel::new(&tree)
        .settings(settings)
        .thumbnails(&thumbs, &source)
        .filter(Bind::given(app.ui.layer_filter.clone()))
        .filter_switch(Bind::given(!app.ui.layer_filter_off))
        .filter_enabled(false)
        .footer(LayersFooter::Host(Box::new(disabled_footer)))
        .document(st.doc.id)
        .show(ui);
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

#[cfg(test)]
#[path = "layers_quick_mask_tint_tests.rs"]
mod quick_mask_tint_tests;

#[cfg(test)]
#[path = "layers_chain_icon_tests.rs"]
mod chain_icon_tests;

#[cfg(test)]
#[path = "layers_background_lock_hint_tests.rs"]
mod background_lock_hint_tests;

#[cfg(test)]
#[path = "layers_shape_transform_greyed_tests.rs"]
mod shape_transform_greyed_tests;

#[cfg(test)]
#[path = "layers_transform_greyed_after_change_tests.rs"]
mod transform_greyed_after_change_tests;

#[cfg(test)]
#[path = "layers_long_name_row_tests.rs"]
mod long_name_row_tests;

#[cfg(test)]
#[path = "layers_name_middle_ellipsis_tests.rs"]
mod name_middle_ellipsis_tests;

#[cfg(test)]
#[path = "layers_remove_wait_paint_tests.rs"]
mod remove_wait_paint_tests;

#[cfg(test)]
#[path = "layers_external_drop_tests.rs"]
mod external_drop_tests;
