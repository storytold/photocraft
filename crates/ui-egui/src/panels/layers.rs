use std::sync::LazyLock;

use craft::layers::ui::panel::{LayerPosition, LayersFooter};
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

/// What the Layers panel's rows take from outside the list. The panel takes one payload type, so a later drag adds a
/// variant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LayerRowDrop {
    /// A swatch of the Swatches panel, by name (#32157).
    Swatch(String),
}

impl LayerRowDrop {
    /// Whether the row of `id` in `doc` (shown with `view`) takes this drop at `position`. A swatch goes onto a shape
    /// layer's row only, as measured in the reference application; the rows of other layer kinds were not measured and
    /// take nothing. Nor does a row where `swatches.apply` would change nothing (a locked shape, a selection, Quick
    /// Mask, a targeted mask or channel).
    pub(crate) fn taken(&self, doc: &photocraft_doc::Document, view: &photocraft_engine::channel_cmds::ChannelView, id: LayerId, position: LayerPosition) -> bool {
        match self {
            Self::Swatch(_) => {
                position == LayerPosition::Into
                    && doc.layer(id).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Shape(_)))
                    && photocraft_engine::swatch_cmds::layer_takes_swatch(doc, view, id)
            }
        }
    }

    /// The command the drop onto the row of `target` runs, `None` where it takes nothing (a drop with the copy
    /// modifier was not measured either).
    pub(crate) fn command(
        &self,
        doc: &photocraft_doc::Document,
        view: &photocraft_engine::channel_cmds::ChannelView,
        target: LayerId,
        position: LayerPosition,
        copy: bool,
    ) -> Option<(String, serde_json::Value)> {
        if copy || !self.taken(doc, view, target, position) {
            return None;
        }
        match self {
            Self::Swatch(name) => Some(("swatches.apply".into(), serde_json::json!({"swatch": name, "layer": target.0}))),
        }
    }
}

/// The UTF-16 units the name field takes; the rest of a longer text is dropped without a message, as in the reference
/// application (#28441). `layer.renameLayer` sets no limit.
const NAME_FIELD_UNITS: usize = 255;

/// The Layers panel. Its Opacity and Fill fields take the options bar's keys: Enter commits and Escape puts back the
/// value, and both leave the field, so the next single-key shortcut reaches the app (#19861). Tab still moves between
/// the two fields.
pub(super) fn layers(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let keys = |set: &mut craft::ui::runtime::env::Overrides| {
        set.values.set(craft::ui::text::NumberKeys::Bar);
    };
    with_env(ui, keys, |ui| layers_body(app, ui));
}

fn layers_body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    use craft::layers::ui::panel::{LayersPanel, document_hash};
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
    let compared = crate::canvas::compare_split::holds_panel(app, ui);
    // Thumbnail Contents is the clip preference alone, so the panel reads it each pass.
    app.ui.layers_settings.options.thumbnail_contents = crate::layers_panel_ui::thumbnail_contents(app);
    // A new Solid Color fill's open picker lists its layer already (#26629).
    crate::solid_fill_ui::prepare_creation(app);
    let Some(st) = crate::solid_fill_ui::listed(app) else {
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
        crop_rows(app, ui, st, rows);
        return;
    }
    let doc = st.doc.id;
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
    // The rows' document: a new Pattern Fill layer's thumbnails come from the dialog's listing (#25825).
    let source = PhotoThumbs::new(app, tree.doc());
    let hold = transform_hold(app);
    // Hover layer bounds › Panel Color tints the hovered row, from the row and from the canvas rollover (#18994).
    let tint = craft::ui::style::DataColor::new(crate::move_hover::hover_panel_tint(app));
    let (row_doc, row_view) = (st.doc.clone(), st.channel_view.clone());
    let mut panel = LayersPanel::new(tree)
        .takes_drop::<LayerRowDrop>(move |drop, id, position| drop.taken(&row_doc, &row_view, *id, position))
        .settings(settings)
        .thumbnails(&thumbs, &source)
        .filter(Bind::bound(&mut filter))
        .filter_switch(Bind::bound(&mut on))
        // An on filter that lists no row says so, as Selected with nothing selected does (#10882).
        .no_matches_message(tl!("No layers match the filter."))
        .document(st.doc.id)
        .hover_tint(tint)
        .rename_max_utf16_units(NAME_FIELD_UNITS)
        .rename_first_line(true) // As in the reference application (#28442).
        // Tab in the name field selects the layer it moves to and passes hidden ones (#28444).
        .rename_tab_selects(true)
        // Shift+Enter and Ctrl+Enter do nothing in the name field, as in the reference application (#28443).
        .rename_plain_enter(true)
        // The Down arrow does nothing in the name field, as in the reference application (#28445).
        .rename_ignores_down(true)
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
    let renamed = super::panel_docking::renamed_layer(app);
    if let Some(id) = renamed {
        panel = panel.start_rename(LayerRowKey::Layer(id));
    }
    if app.dock_model.layers_name.commit {
        panel = panel.commit_rename();
    }
    // Waiting Remove strokes hold the tool in their own state: the panel runs in a disabled scope,
    // so it is drawn greyed and takes no pick of the active layer until the bar's Apply or Reset
    // all strokes answers them (#12545). `panel`'s version in `region_versions` holds this state,
    // or the memoized body would replay the other look.
    // A Type Mask keeps the original row selected, but takes no Layers-panel interaction.
    let waiting = compared || crate::retouch_ui::bar::strokes_wait(app) || crate::type_tool::mask_editing(app);
    // The id LayersPanel gives its list of rows.
    let rows = ui.scope_id().with(("layers-rows", document_hash(st.doc.id)));
    // The scope only stands while strokes wait: a child scope renames the rows' widget ids, and a press that commits a
    // pending crop (#17660) lands on rows whose ids the pass before it (the crop's own rows) did not have to match.
    // A footer menu opens on press: keep that press's Alt for the row picked from it later (#26628).
    super::layers_events::note_menu_opening_alt(&ctx);
    let out = if waiting { with_env(ui, |set| set.enabled = Some(false), |ui| panel.show(ui)) } else { panel.show(ui) };
    // A press in the panel marks the key focus it gives the rows as a click's; the mark lasts while the rows keep the
    // focus or a field of the panel (a name edit) has it, and goes once they lose it with the pointer at rest (a click
    // on another panel) or on Tab (`arrows_to_tool`).
    let panel = ui.max_rect();
    let (pressed_here, pointer_busy) = ctx.input(|i| {
        let here = i.pointer.any_pressed() && i.pointer.press_origin().is_some_and(|at| panel.contains(at));
        (here, i.pointer.any_down() || i.pointer.any_released())
    });
    // A measuring run or a replay reports no focus: only the real run's says where the keys go.
    if out.requests_taken {
        super::panel_docking::release_renamed_rows(app, &ctx, renamed.is_some(), rows, out.focused);
        let field = ctx.memory(|m| m.focused()).filter(|_| ctx.text_edit_focused()).and_then(|id| ctx.read_response(id));
        let editing = field.is_some_and(|field| panel.contains(field.rect.center()));
        app.layers_rows_clicked = pressed_here || (app.layers_rows_clicked && (out.focused || pointer_busy || editing));
        app.layers_rows_focus = if out.focused { ctx.memory(|m| m.focused()) } else { None };
        let held = &mut app.layers_held_arrows;
        held.panel = Some(panel);
        // The press is taken once a pass after it runs with the pointer at rest and no row event left to apply.
        held.settled |= !held.events.is_empty() && !pointer_busy && out.events.is_empty();
    }
    if out.requests_taken {
        crate::layer_reveal::take(app);
        app.find_layers_focus = false;
        if renamed.is_some() {
            app.layers_rename = None;
        }
        app.dock_model.layers_name.editing = ctx.text_edit_focused().then_some(doc);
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
    super::layers_events::apply_layers_events(app, &ctx, out.events);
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

/// Arrow keys and Escape held after a press on the Layers panel, until a pass of the panel has taken the press.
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

/// The keys that go past rows a click focused: the arrows and Escape.
fn is_canvas_key(event: &egui::Event) -> bool {
    use egui::Key::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Escape};
    matches!(event, egui::Event::Key { key: ArrowLeft | ArrowRight | ArrowUp | ArrowDown | Escape, .. })
}

/// Keyboard input that must not overtake a held key: another key (F2 opens a name field, which would then take a held
/// Escape as its cancel), typed text and clipboard keys.
fn is_key_input(event: &egui::Event) -> bool {
    matches!(event, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Ime(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_))
}

/// Splits events into those held back and those that go on. The arrows and Escape are held; so is all keyboard input
/// after the first of them (or all of it with `queued`, when keys are already held), so the held keys and the keys
/// after them keep their order.
fn split_held(events: Vec<egui::Event>, mut queued: bool) -> (Vec<egui::Event>, Vec<egui::Event>) {
    let (mut held, mut rest) = (Vec::new(), Vec::new());
    for event in events {
        queued |= is_canvas_key(&event);
        if queued && is_key_input(&event) {
            held.push(event);
        } else {
            rest.push(event);
        }
    }
    (held, rest)
}

/// Escape on rows a click focused goes to the canvas (#28386): the rows give up the key focus, where the list would
/// clear its selection. In Quick Mask they keep it, as that case was not measured.
fn escape_to_canvas(app: &PhotocraftApp, ctx: &egui::Context, raw: &egui::RawInput) {
    let escape = raw.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::Escape, pressed: true, .. }));
    let quick_mask = app.session.active().is_some_and(|st| st.doc.quick_mask.is_some());
    if let Some(rows) = app.layers_rows_focus.filter(|_| escape && !quick_mask) {
        ctx.memory_mut(|m| m.surrender_focus(rows));
    }
}

/// The arrow keys of rows a click focused go to the tool, as they do with the canvas focused: the Move tool nudges the
/// selected layers, a selection tool moves the outline (`move_mods::arrow_key`). A click on a row does not take the
/// arrows from the canvas in the reference application. A key the tool does not use stays for the rows, an arrow with
/// Ctrl, Cmd or Alt bound to a command of the canvas or the app runs it ([`canvas_shortcut`]), and rows reached with
/// Tab keep their arrows. Runs on the frame's raw input, before the rows' key focus takes the keys.
///
/// The rows must still hold the focus the panel's last drawn pass saw, so another control that took the focus keeps
/// its keys. An open Free Transform or symmetry box leaves the rows their arrows: the box's own keys belong to the
/// canvas, and a nudge would move the layer outside the box. An open Perspective Warp does the same: its arrows,
/// with any modifier, belong to the warp, and a nudge would edit the document under its preview. Arrows after a press on the panel in the same batch wait,
/// in order, until the panel has taken the press: it may select another row, whose layers they then move. While the
/// rows take the arrows, so do arrows after a press anywhere else (a canvas click may select other layers first).
/// Escape waits with them, and so does every key after a held one, so a later key (F2 opens a name field) cannot
/// overtake the Escape and meet it as a cancel.
pub(crate) fn arrows_to_tool(app: &mut PhotocraftApp, ctx: &egui::Context, raw: &mut egui::RawInput) {
    crate::symmetry_ui::keys_to_box(app, ctx, raw);
    // Rows reached with Tab keep their keys, also from a field of the panel that a click focused. Ctrl+Tab (Next
    // Document) and F6 (Window > Color) are no focus moves here.
    let leaves = |e: &egui::Event| matches!(e, egui::Event::Key { key: egui::Key::Tab, pressed: true, modifiers, .. } if !modifiers.command && !modifiers.ctrl && !modifiers.alt);
    if raw.events.iter().any(leaves) {
        app.layers_rows_clicked = false;
    }
    let rows_focus = app.layers_rows_focus;
    let focused = rows_focus.is_some() && ctx.memory(|m| m.focused()) == rows_focus;
    let canvas_box = app.ui.transform.is_some() || app.ui.symmetry_transform.is_some() || app.distort.perspective.is_some();
    let routed = app.layers_rows_clicked && focused && !canvas_box && !ctx.text_edit_focused();
    let held = &mut app.layers_held_arrows;
    if !held.events.is_empty() {
        held.frames += 1;
        if held.settled || held.frames > HOLD_FRAMES {
            let events = std::mem::take(&mut held.events);
            (held.frames, held.settled) = (0, false);
            raw.events.splice(0..0, events);
        } else {
            // Later keys queue behind the held ones, in order.
            let (arrows, rest) = split_held(std::mem::take(&mut raw.events), true);
            raw.events = rest;
            held.events.extend(arrows);
            ctx.request_repaint();
            return;
        }
    }
    let holds = |e: &egui::Event| matches!(e, egui::Event::PointerButton { pressed: true, pos, .. } if routed || held.panel.is_some_and(|r| r.contains(*pos)));
    if let Some(press) = raw.events.iter().position(holds) {
        let (arrows, rest) = split_held(raw.events.split_off(press + 1), false);
        raw.events.extend(rest);
        if !arrows.is_empty() {
            held.events = arrows;
            ctx.request_repaint();
        }
    }
    if !routed {
        return;
    }
    escape_to_canvas(app, ctx, raw);
    let platform = craft::keymap::Platform::current();
    let time = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
    let outline_open = app.canvas_tools.selection.outline_open();
    let mut shortcut = false;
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
        let bound = canvas_shortcut(ctx, *key, mods);
        shortcut |= bound;
        bound || !crate::move_mods::arrow_key(app, direction, mods, time, outline_open)
    });
    // The rows would take the arrow as a move of their own: the canvas gets the keys back, as for Escape.
    if let Some(rows) = rows_focus.filter(|_| shortcut) {
        ctx.memory_mut(|m| m.surrender_focus(rows));
    }
}

/// Whether the keymap binds an arrow with Ctrl, Cmd or Alt to an app command or one of the canvas's, enabled or not: the
/// focused canvas leaves such an arrow to its command (#27028). A key only a panel binds stays the tool's.
fn canvas_shortcut(ctx: &egui::Context, key: egui::Key, mods: craft::keymap::Mods) -> bool {
    use craft::ui::canvas::ViewCommands;
    use craft::ui::runtime::commands::{CommandSet as _, keymap};
    if !(mods.cmd || mods.ctrl || mods.alt) {
        return false;
    }
    let (Some(keymap), Some(key)) = (keymap(ctx), craft::keymap::Key::from_egui(key)) else { return false };
    let platform = keymap.platform();
    let want = craft::keymap::Chord::new(mods, key).effective(platform);
    keymap.catalog().iter().any(|def| {
        keymap.bindings(&def.command).iter().any(|binding| {
            let scope = binding.scope.as_ref().unwrap_or(&def.scope);
            let of_canvas = *scope == craft::keymap::Scope::app() || scope.as_str() == ViewCommands::SCOPE.name();
            of_canvas && binding.trigger.single_chord().is_some_and(|chord| chord.effective(platform) == want)
        })
    })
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
#[path = "layers_escape_after_click_tests.rs"]
mod escape_after_click_tests;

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
#[path = "layers_rename_context_menu_tests.rs"]
mod rename_context_menu_tests;

#[cfg(test)]
#[path = "layers_transform_greyed_after_change_tests.rs"]
mod transform_greyed_after_change_tests;

#[cfg(test)]
#[path = "layers_rename_shift_enter_tests.rs"]
mod rename_shift_enter_tests;

#[cfg(test)]
#[path = "layers_rename_arrow_tests.rs"]
mod rename_arrow_tests;

#[cfg(test)]
#[path = "layers_long_name_row_tests.rs"]
mod long_name_row_tests;

#[cfg(test)]
#[path = "layers_rename_length_tests.rs"]
mod rename_length_tests;

#[cfg(test)]
#[path = "layers_rename_line_break_tests.rs"]
mod rename_line_break_tests;

#[cfg(test)]
#[path = "layers_rename_spaces_tests.rs"]
mod rename_spaces_tests;

#[cfg(test)]
#[path = "layers_name_middle_ellipsis_tests.rs"]
mod name_middle_ellipsis_tests;

#[cfg(test)]
#[path = "layers_rename_show_panel_tests.rs"]
mod rename_show_panel_tests;

#[cfg(test)]
#[path = "layers_rename_tab_click_tests.rs"]
mod rename_tab_click_tests;

#[cfg(test)]
#[path = "layers_remove_wait_paint_tests.rs"]
mod remove_wait_paint_tests;

#[cfg(test)]
#[path = "layers_rename_tab_order_tests.rs"]
mod rename_tab_order_tests;

#[cfg(test)]
#[path = "layers_rename_collapsed_group_tests.rs"]
mod rename_collapsed_group_tests;
