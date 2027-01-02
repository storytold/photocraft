//! The preset panels (Gradients, Patterns, Styles, Shapes, Tool Presets), the shape, pattern and gradient pickers on the
//! framework's `PresetBrowser` and `PresetPicker`. Rows come from a panel's groups in the panel's folder order; the
//! browser's events run as the panel's engine commands, through one mapping for every preset panel (`events`).

use craft::behavior::{IconId, Selection, SelectionChange};
use craft::color_ui::ui::gradient::GradientRamp;
use craft::keymap::CommandRef;
use craft::theme::Srgba;
use craft::ui::buttons::IconButton;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, DropZone, Entry, MemoProps, PlainData, Props as _, ReorderMove, Revision, Show as _, Tracked, Trigger};
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::list::ThumbAspect;
use craft::ui::menu::{Menu, PanelRow};
use craft::ui::patterns::presets::{
    CellShape, DefaultOpen, PresetBrowser, PresetCommands, PresetEvent, PresetExport, PresetFileRequest, PresetFiles, PresetFns, PresetFooterEvent,
    PresetFooterOptions, PresetListStyle, PresetMenuAction, PresetPanelMenu, PresetPicker, PresetReorder, PresetRow, PresetRowMenu, PresetSource, PresetState,
    PresetView, ThumbFn, ThumbInfo, children_end,
};
use craft::ui::primitives::textures::TextureCache;
use craft::ui::primitives::{ContentPainterCx, FacePaint, IconSpec};
use craft::ui::runtime::access::PopupKind;
use craft::ui::runtime::commands::{CommandSet as _, CommandState};
use craft::ui::runtime::env::Env;
use craft::ui::runtime::focus;
use craft::ui::tile_grid::TileZoom;
use egui::{Color32, ColorImage, Pos2, Rect, TextureId, pos2};
use photocraft_engine::pattern_cmds::PatternLibrary;
use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::shapes::ShapePreset;
use photocraft_engine::presets::styles::StylePreset;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;

use super::preset_panels::{
    PickerView, PresetUi, ToolPresetsListStyle, current_tool_only, remember_current_tool_only, remember_tool_presets_list_style, run, tool_preset_sets,
    tool_presets, tool_presets_list_style,
};
use crate::PhotocraftApp;
use crate::state::Tool;

/// A row of a preset browser: a folder by name, or a preset by its key in the panel (a pattern id, a style name).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, MemoProps)]
pub enum PresetKey {
    Group(String),
    Item(String),
    GradientFolder(Vec<String>),
}

#[path = "gradient_export.rs"]
pub(super) mod gradient_export;

/// What tells one preset panel from another: its key in `PresetUi`, its engine command prefix and its New button.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PresetPanel {
    /// The panel's key in `PresetUi` (`selected`, `group_order`, `browsers`).
    pub(crate) id: &'static str,
    /// The panel's name, in English.
    label: &'static str,
    /// The engine prefix of `{prefix}.edit` and `{prefix}.new`.
    pub(crate) prefix: &'static str,
    /// The params of `{prefix}.new`.
    new_params: fn() -> Value,
    /// A new preset opens its rename (patterns are named by their source and do not).
    rename_new: bool,
}

pub(crate) const PATTERNS: PresetPanel =
    PresetPanel { id: "patterns", label: "Patterns", prefix: "pattern.presets", new_params: || json!({}), rename_new: false };
pub(crate) const STYLES: PresetPanel =
    PresetPanel { id: "styles", label: "Styles", prefix: "style.presets", new_params: || json!({"name": "Style"}), rename_new: true };
pub(crate) const GRADIENTS: PresetPanel =
    PresetPanel { id: "gradients", label: "Gradients", prefix: "gradient.presets", new_params: || json!({"name": "Custom"}), rename_new: true };
pub(crate) const SHAPES: PresetPanel =
    PresetPanel { id: "shapes", label: "Shapes", prefix: "shape.presets", new_params: || json!({"name": "Shape"}), rename_new: true };
// A new tool preset stores the current tool's options, so its params come from the app (`panel_act`), not from here.
pub(crate) const TOOL_PRESETS: PresetPanel =
    PresetPanel { id: "toolPresets", label: "Tool Presets", prefix: "tool.presets", new_params: || json!({}), rename_new: true };

/// Separator between a subgroup folder's parent path and its name, and between a subgroup preset's folder path
/// and its name, in panel row keys (#23542 review): Legacy Gradients holds a Pastels subgroup and Harmony_01
/// presets whose bare names collide with top-level ones, so a subgroup row's identity cannot be the bare name.
pub(crate) const SUBGROUP_SEP: char = '\u{1f}';

/// A folder of a panel: its name, its row key (the name, or the qualified subgroup path), the label it shows, its
/// presets as (key, name), with any subgroups (the Gradients panel's Legacy Gradients subgroups, #17550; every other
/// panel leaves it empty and keys rows by name). The name is what the panel's commands and folder order use; the label
/// is only what is drawn, so a translation never reaches the stored name.
#[derive(MemoProps)]
pub(crate) struct Folder {
    pub(crate) name: String,
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) items: Vec<(String, String)>,
    pub(crate) subgroups: Vec<Folder>,
}

impl Folder {
    /// A folder that shows its own name.
    pub(crate) fn new(name: String, items: Vec<(String, String)>) -> Self {
        Folder { label: name.clone(), key: name.clone(), name, items, subgroups: Vec::new() }
    }

    /// The same folder drawn as `label`.
    pub(crate) fn labelled(mut self, label: String) -> Self {
        self.label = label;
        self
    }
}

/// What a panel's presets are built from: its folders, their display order (library indices), the presets that stand
/// at the top level after the last folder, and what its thumbnails paint from.
#[derive(MemoProps)]
struct PanelInputs<T> {
    folders: Vec<Folder>,
    order: Vec<usize>,
    /// Presets at the top level after the last folder, as (key, name): the Shapes panel's Define Custom Shape results
    /// (#22432), where the Shape picker lists them (#14296). Empty for the other panels.
    top: Vec<(String, String)>,
    thumbs: T,
}

impl<T: MemoProps> PanelInputs<T> {
    /// `panel`'s `folders` in the panel's folder order, with `thumbs`.
    fn new(presets: &PresetUi, panel: PresetPanel, folders: Vec<Folder>, thumbs: T) -> Self {
        let order = presets.display_order(panel.id, &names_of(&folders));
        PanelInputs { folders, order, top: Vec::new(), thumbs }
    }

    /// The presets that stand at the top level after the last folder.
    fn top(mut self, top: Vec<(String, String)>) -> Self {
        self.top = top;
        self
    }
}

/// The browser's rows: the folders in their order, each followed by its presets, then the top-level presets. A folder's
/// subgroups are drawn under it first, each as a nested group with its presets one level deeper (#17550).
fn panel_rows<T>(inputs: &PanelInputs<T>, _: &Env) -> Vec<PresetRow<PresetKey>> {
    fn folder_rows(folder: &Folder, depth: usize, rows: &mut Vec<PresetRow<PresetKey>>) {
        rows.push(PresetRow::group(PresetKey::Group(folder.key.clone()), folder.label.clone(), depth));
        for subgroup in &folder.subgroups {
            folder_rows(subgroup, depth + 1, rows);
        }
        rows.extend(folder.items.iter().map(|(key, name)| PresetRow::item(PresetKey::Item(key.clone()), name.clone(), depth + 1)));
    }
    let mut rows = Vec::new();
    for folder in inputs.order.iter().filter_map(|&at| inputs.folders.get(at)) {
        folder_rows(folder, 0, &mut rows);
    }
    rows.extend(inputs.top.iter().map(|(key, name)| PresetRow::item(PresetKey::Item(key.clone()), name.clone(), 0)));
    rows
}

/// The source of a panel's presets over `inputs`, its thumbnails painted by `thumb`.
fn panel_source<T: MemoProps + Send + 'static>(inputs: PanelInputs<T>, thumb: ThumbFn<PanelInputs<T>, PresetKey>) -> PresetSource<'static, PresetKey> {
    PresetSource::new(inputs, PresetFns::new(panel_rows).thumb(thumb))
}

/// What a swatch's picture is drawn from.
#[derive(Clone)]
enum Art {
    /// One tile of the pattern, in its shape ([`pattern_image`]).
    Pattern(Arc<photocraft_doc::Pattern>),
    /// The pattern repeated over the whole square ([`repeated_pattern_image`]).
    RepeatedPattern(Arc<photocraft_doc::Pattern>),
    Shape(Arc<ShapePreset>),
}

/// A swatch picture's key in the framework's texture store: its kind, the preset's id or name, and the pattern's pixel
/// generation or a hash of the shape's outline.
type PictureKey = (&'static str, String, u64);

/// A thumbnail in the framework's texture store: the preset's key and name, the picture's key in the store and what
/// the picture is drawn from. The texture is asked for when the swatch paints, so only the swatches a browser shows
/// load a picture, and one the store dropped (it holds `TextureCache::CAPACITY` textures) loads again.
#[derive(Clone, MemoProps)]
pub(crate) struct Swatch {
    key: String,
    name: String,
    #[memo_props(hash = "a texture store key: a kind, the preset's id or name and a number for what its picture shows")]
    picture: PictureKey,
    #[memo_props(covered_by = "picture", reason = "the picture is drawn from this art, and `picture` names what the drawing shows")]
    art: Art,
}

impl Swatch {
    /// The swatch's texture in `ctx`'s store, drawn on a miss.
    fn texture(&self, ctx: &egui::Context) -> TextureId {
        match &self.art {
            Art::Pattern(pattern) => TextureCache::texture(ctx, self.picture.clone(), || pattern_image(pattern)),
            Art::RepeatedPattern(pattern) => TextureCache::texture(ctx, self.picture.clone(), || repeated_pattern_image(pattern)),
            Art::Shape(shape) => TextureCache::texture(ctx, self.picture.clone(), || shape_image(shape)),
        }
    }

    /// Paints the swatch's picture into `rect`.
    fn paint(&self, cx: &ContentPainterCx, rect: Rect) {
        paint_texture(cx, rect, self.texture(cx.painter.ctx()));
    }

    /// The swatch's picture as a face keyed by its texture key, inset by `inset` points on every side.
    fn face(&self, inset: f32) -> FacePaint {
        let mut key = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&self.picture, &mut key);
        let swatch = self.clone();
        FacePaint::new(std::hash::Hasher::finish(&key), move |cx, rect| swatch.paint(cx, rect.shrink(inset)))
    }
}

/// The patterns and styles the preset views draw from, held while the library and the presets are unchanged, so a
/// view's inputs keep their memo keys between passes instead of being copied and keyed anew in each.
#[derive(Default)]
pub(crate) struct PresetArt {
    /// The library's patterns, with the [`patterns_stamp`] they were taken at.
    patterns: Option<(u64, HeldPatterns)>,
    /// The style library, with the presets' revision and the [`patterns_stamp`] it was taken at.
    styles: Option<(StylesStamp, Arc<Tracked<StyleLibrary>>)>,
}

/// The library's patterns as the preset views share them.
type HeldPatterns = Arc<[Arc<photocraft_doc::Pattern>]>;

/// What a held style library was taken at: the presets' revision and the [`patterns_stamp`].
type StylesStamp = (Revision, u64);

/// A number for the library's patterns and their pixels: equal stamps mean the same patterns with the same pixels
/// (`Surface::generation` names a pixel state, and is shared by clones). It also moves with the scratch read-error
/// generation: a pattern tile that fails to read draws zeros and its pixels again once it reads, under the same
/// generation (`crate::scratch_reads`), and the style thumbnails drawn over the patterns follow it through this.
fn patterns_stamp(library: &PatternLibrary) -> u64 {
    let mut hasher = DefaultHasher::new();
    crate::scratch_reads::generation().hash(&mut hasher);
    for pattern in &library.items {
        (&pattern.id, &pattern.name, pattern.surface.generation()).hash(&mut hasher);
    }
    hasher.finish()
}

/// The library's patterns as the preset views draw them: the held ones while the library is unchanged.
fn held_patterns(app: &mut PhotocraftApp) -> HeldPatterns {
    let stamp = patterns_stamp(&app.session.patterns);
    if let Some((held, patterns)) = &app.preset_art.patterns
        && *held == stamp
    {
        return Arc::clone(patterns);
    }
    let patterns: HeldPatterns = app.session.patterns.items.iter().cloned().map(Arc::new).collect();
    app.preset_art.patterns = Some((stamp, Arc::clone(&patterns)));
    patterns
}

/// What preset panel `panel` (Gradients, Patterns, Styles, Shapes or Tool Presets) shows of the app besides the
/// preferences and the colours: the presets, the library's patterns that Patterns and Styles draw, the custom shapes,
/// the tool whose presets Tool Presets lists, and the panel's own selection, folder order and browser state, which the
/// options bar's pickers, the panel menu and the control channel change without running the panel.
pub(crate) fn panel_key(app: &PhotocraftApp, panel: &str) -> u64 {
    let presets = &app.ui.presets_ui;
    let own = (presets.selected.get(panel), presets.group_order.get(panel), presets.browsers.get(panel).map(super::region_versions::serialized));
    let mut hasher = DefaultHasher::new();
    (app.session.presets().revision(), own).hash(&mut hasher);
    match panel {
        "patterns" => (patterns_stamp(&app.session.patterns), app.services.preset_store.is_some()).hash(&mut hasher),
        "styles" => patterns_stamp(&app.session.patterns).hash(&mut hasher),
        "shapes" => {
            let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
            let keys = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session));
            groups.iter().zip(&keys).flat_map(|(group, keys)| group.items.iter().zip(keys)).for_each(|(shape, key)| shape_key(key, shape).hash(&mut hasher));
        }
        "toolPresets" => app.ui.tool.hash(&mut hasher),
        _ => {}
    }
    hasher.finish()
}

/// What the pattern picker shows: the library's patterns and the picker's view state.
pub(crate) fn pattern_picker_key(app: &PhotocraftApp) -> u64 {
    let state = app.ui.presets_ui.browsers.get(PATTERN_PICKER).map(super::region_versions::serialized);
    let mut hasher = DefaultHasher::new();
    (patterns_stamp(&app.session.patterns), state).hash(&mut hasher);
    hasher.finish()
}

/// The swatch of `key` among `swatches`.
fn swatch_of<'a>(swatches: &'a [Swatch], key: &str) -> Option<&'a Swatch> {
    swatches.iter().find(|swatch| swatch.key == key)
}

/// The thumbnail sizes of every preset panel, as factors of the grid's large thumbnail (48 pt): 20 to 96 pt in 6 pt
/// steps, 40 pt by default.
const THUMB_RANGE: TileZoom = TileZoom::bounded(20.0 / 48.0, 2.0, 6.0 / 48.0, 40.0 / 48.0);

/// Where preset drops are accepted: the active canvas's content rect, rulers excluded; nothing with no document.
pub(crate) fn canvas_drop_rect(app: &PhotocraftApp) -> Rect {
    crate::canvas::document_display::active_canvas_rect(app)
}

/// Where preset drops land: the canvas proper, rulers excluded, on the canvas's layer.
fn canvas_zone(app: &PhotocraftApp) -> DropZone {
    DropZone::new(app.last_canvas_layer, canvas_drop_rect(app))
}

/// The browser footer's own controls.
type Footer<'a> = Box<dyn Fn(&mut egui::Ui) + 'a>;

/// A panel's own rows of a row's right-click menu, after the standard ones.
type RowItems<'a> = Box<dyn Fn(&PresetKey) -> Vec<Entry<String>> + 'a>;

/// How one panel's browser differs from the common one.
#[derive(Default)]
struct Look<'a> {
    /// The most height the presets take before they scroll; else the available height.
    room_height: Option<f32>,
    /// The shape of a grid tile.
    cell: Option<CellShape>,
    /// The browser shows a list only.
    list: bool,
    /// The notice of a browser with no presets.
    empty: Option<&'a str>,
    /// The footer's own controls.
    leading: Option<Footer<'a>>,
    /// The panel has no folders: no New Group button and no reordering.
    flat: bool,
    /// How the list view shows its rows, when the panel sets it instead of the thumbnail size slider.
    list_style: Option<PresetListStyle>,
    /// The cell width over the row height of the columns the list view's rows flow into once the list is as wide as two
    /// cells.
    list_columns: Option<f32>,
    /// The panel's own rows of a row's right-click menu, after Rename and Delete; they report `PresetEvent::Menu`.
    row_items: Option<RowItems<'a>>,
    /// Whether the right-click menu holds Rename and Delete before `row_items`, or `row_items` alone.
    row_menu: PresetRowMenu,
    /// A number that changes whenever `row_items` would answer differently.
    host_version: Option<u64>,
    /// A right-click that hits no row opens no row menu, also while a preset is selected.
    row_menu_needs_row: bool,
    /// The key of the row the stored selection stands on, when the rows know it by another key than the stored one (the
    /// Shapes panel after another shape got the selected shape's name, [`picker_shape_key`]).
    selected_row: Option<String>,
}

/// Shows `panel`'s browser over the presets of `source`, and returns its events with the keys of the rows it showed,
/// in order. `presets` is the panel state, `zone` the canvas.
fn show(
    presets: &mut PresetUi,
    zone: DropZone,
    ui: &mut egui::Ui,
    panel: PresetPanel,
    source: &PresetSource<'_, PresetKey>,
    look: Look<'_>,
) -> (Vec<PresetEvent<PresetKey>>, Vec<PresetKey>) {
    let selected = presets.selected.get(panel.id).cloned().map(PresetKey::Item);
    let mut state = presets.browsers.get(panel.id).cloned().unwrap_or_else(|| {
        let mut state = PresetState::new();
        state.zoom = THUMB_RANGE.default_value();
        state
    });
    let mut gradient_selection = if panel.id == GRADIENTS.id { gradient_export::selection(presets) } else { Selection::default() };
    let (mut shapes_sel, shapes_shown) = if panel.id == SHAPES.id {
        let mut sel = shapes_selection(ui.ctx(), presets);
        // The stored selection stands on the row `look.selected_row` names, also when another shape has got its name.
        let host = presets.selected.get(SHAPES.id);
        let on_row = |key: &PresetKey| match (key, &look.selected_row) {
            (PresetKey::Item(item), Some(row)) if host == Some(item) => PresetKey::Item(row.clone()),
            _ => key.clone(),
        };
        sel.items = sel.items.iter().map(on_row).collect();
        sel.lead = sel.lead.as_ref().map(on_row);
        sel.anchor = sel.anchor.as_ref().map(on_row);
        let rows = source.rows(ui.ctx(), &Env::of(ui));
        let present = |key: &PresetKey| rows.iter().any(|row| &row.key == key);
        sel.items.retain(present);
        if sel.lead.as_ref().is_some_and(|key| !present(key)) {
            sel.lead = sel.items.last().cloned();
        }
        if sel.anchor.as_ref().is_some_and(|key| !present(key)) {
            sel.anchor = sel.items.first().cloned();
        }
        let shown = shown_shape_keys(&rows, &state, &Env::of(ui));
        (sel, shown)
    } else {
        (Selection::default(), Vec::new())
    };
    let shapes_before = shapes_sel.clone();
    let can_delete = if panel.id == GRADIENTS.id {
        matches!(gradient_selection.items.as_slice(), [PresetKey::Item(_)])
    } else if panel.id == SHAPES.id {
        // Trash deletes what the browser shows of the selection, so a selection hidden in a closed group or by the search enables nothing.
        shapes_sel.items.iter().any(|key| shapes_shown.contains(key))
    } else {
        selected.is_some()
    };
    // A set row height leaves the size slider nothing to change. New takes the Layers footer's glyph (#24128).
    let mut footer = PresetFooterOptions::new()
        .new_group(!look.flat)
        .can_delete(can_delete)
        .slider(look.list_style.is_none())
        .new_icon(IconId::new(crate::icons::FOOTER_NEW));
    if let Some(leading) = look.leading {
        footer = footer.leading(leading);
    }
    let mut browser = PresetBrowser::new(tl!(panel.label), Bind::bound(&mut state), source);
    if panel.id == GRADIENTS.id {
        let exportable: Vec<_> = source.rows(ui.ctx(), &Env::of(ui)).iter().filter(|row| row.count != Some(0)).map(|row| row.key.clone()).collect();
        browser = browser
            .selection(Bind::bound(&mut gradient_selection))
            .select(craft::ui::contract::SelectMode::Multi)
            .select_groups(true)
            .row_items(move |target| gradient_export::row_items(exportable.contains(target)));
    } else if panel.id == SHAPES.id {
        browser = browser.selection(Bind::bound(&mut shapes_sel)).select(craft::ui::contract::SelectMode::Multi).select_groups(true);
    } else {
        if panel.id == TOOL_PRESETS.id {
            browser = browser.allow_empty_inline_rename(true);
        }
        if let Some(key) = selected.clone().map(|stored| look.selected_row.clone().map_or(stored, PresetKey::Item)) {
            browser = browser.selection(Bind::given(Selection::single(key)));
        }
    }
    if let Some(height) = look.room_height {
        browser = browser.room_height(height);
    }
    if let Some(cell) = look.cell {
        browser = browser.cell_shape(cell);
    }
    if look.list {
        browser = browser.view_lock(PresetView::List);
    }
    if let Some(style) = look.list_style {
        browser = browser.list_style(style);
    }
    if let Some(aspect) = look.list_columns {
        browser = browser.list_columns(aspect);
    }
    if let Some(text) = look.empty {
        browser = browser.empty(text.to_owned());
    }
    if !look.flat {
        browser = browser.reorder(PresetReorder::items_and_groups());
    }
    if let Some(items) = look.row_items {
        browser = browser.row_items(move |key: &PresetKey| items(key));
    }
    browser = browser.row_menu(look.row_menu);
    if let Some(version) = look.host_version {
        browser = browser.host_version(version);
    }
    if look.row_menu_needs_row {
        browser = browser.row_menu_needs_row(true);
    }
    let out = browser.browser_id(browser_id(panel)).default_open(DefaultOpen::First).thumb_range(THUMB_RANGE).drop_zone(zone).footer(footer).show(ui);
    if panel.id == GRADIENTS.id {
        presets.gradient_selection = Some(gradient_selection);
    } else if panel.id == SHAPES.id {
        let picked = space_picked(ui.ctx(), &shapes_before, &shapes_sel);
        ui.ctx().data_mut(|d| d.insert_temp(shapes_space_id(), ShapesSpacePick(picked)));
        set_shapes_selection(ui.ctx(), shapes_sel, presets.selected.get(SHAPES.id).cloned());
        ui.ctx().data_mut(|d| d.insert_temp(shapes_shown_id(), ShapesShown(shapes_shown)));
    }
    presets.browsers.insert(panel.id.to_string(), state);
    let keys = if out.events.is_empty() { Vec::new() } else { source.rows(ui.ctx(), &Env::of(ui)).iter().map(|row| row.key.clone()).collect() };
    (out.events, keys)
}

pub(crate) fn browser_id(panel: PresetPanel) -> egui::Id {
    egui::Id::unique(("preset-browser", panel.id))
}

/// Paints `image` (cached under `key` in the framework's texture store) into `rect`.
pub(super) fn picture(cx: &ContentPainterCx, rect: Rect, key: impl std::hash::Hash + 'static, image: impl FnOnce() -> ColorImage) {
    let texture = TextureCache::texture(cx.painter.ctx(), key, image);
    cx.picture(texture, rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), 0.0);
}

fn c32(c: [f32; 4]) -> Color32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(q(c[0]), q(c[1]), q(c[2]), q(c[3]))
}

/// The side of a pattern's swatch in pixels.
const PATTERN_SWATCH: u32 = 64;

/// The colour of `pattern`'s pixel (`x`, `y`). Only this pixel is read: a pattern file can declare a padded source of
/// any size, and reading it whole to pick the few thousand pixels of a swatch is gigabytes of floats.
fn pattern_pixel(pattern: &photocraft_doc::Pattern, x: u32, y: u32) -> Color32 {
    let px = pattern.surface.read_region(photocraft_geom::Rect::from_xywh(x as i32, y as i32, 1, 1));
    c32(photocraft_raster::to_rgba(&pattern.surface.format(), &px))
}

/// A square swatch of one tile of `pattern`, scaled to fit with its aspect ratio kept and centred (#31105). What the
/// tile does not cover stays clear, so the cell shows there.
fn pattern_image(pattern: &photocraft_doc::Pattern) -> ColorImage {
    const S: u32 = PATTERN_SWATCH;
    let (w, h) = (u64::from(pattern.width.max(1)), u64::from(pattern.height.max(1)));
    let longer = w.max(h);
    // A side of the tile on the swatch, at least a pixel, and the tile's pixel under the middle of the swatch's pixel `at`.
    let fit = |side: u64| ((side * u64::from(S) + longer / 2) / longer).clamp(1, u64::from(S)) as u32;
    let source = |at: u32, side: u64, shown: u32| ((2 * u64::from(at) + 1) * side / (2 * u64::from(shown))) as u32;
    let (shown_w, shown_h) = (fit(w), fit(h));
    let (left, top) = ((S - shown_w) / 2, (S - shown_h) / 2);
    let mut image = ColorImage::new([S as usize, S as usize], vec![Color32::TRANSPARENT; (S * S) as usize]);
    for y in 0..shown_h {
        for x in 0..shown_w {
            image.pixels[((top + y) * S + left + x) as usize] = pattern_pixel(pattern, source(x, w, shown_w), source(y, h, shown_h));
        }
    }
    image
}

/// A square swatch filled with `pattern`: a tile smaller than the swatch repeats, a larger one is shown shrunk.
fn repeated_pattern_image(pattern: &photocraft_doc::Pattern) -> ColorImage {
    const S: u32 = PATTERN_SWATCH;
    let (w, h) = (pattern.width.max(1), pattern.height.max(1));
    let step = (w.max(h) as f32 / S as f32).max(1.0);
    let mut image = ColorImage::new([S as usize, S as usize], vec![Color32::TRANSPARENT; (S * S) as usize]);
    for y in 0..S {
        for x in 0..S {
            image.pixels[(y * S + x) as usize] = pattern_pixel(pattern, ((x as f32 * step) as u32) % w, ((y as f32 * step) as u32) % h);
        }
    }
    image
}

/// The texture store key of `pattern`'s swatch: its id and its pixels, so a pattern replaced under the same id draws
/// anew, and a swatch drawn while a tile failed to read draws again once it reads (`crate::scratch_reads`).
fn pattern_key(pattern: &photocraft_doc::Pattern) -> PictureKey {
    ("pattern", pattern.id.clone(), crate::scratch_reads::with(pattern.surface.generation()))
}

/// A texture of `pattern`'s swatch that its holder owns: it stays while the handle lives, where a cached texture
/// lasts only while something asks for it every frame.
pub(crate) fn pattern_texture_handle(ctx: &egui::Context, pattern: &photocraft_doc::Pattern) -> egui::TextureHandle {
    ctx.load_texture(format!("photocraft/pattern-swatch/{}", pattern.id), pattern_image(pattern), egui::TextureOptions::LINEAR)
}

/// The swatch of `pattern`, keyed by its id and named by its display name.
fn pattern_swatch(pattern: &Arc<photocraft_doc::Pattern>) -> Swatch {
    Swatch {
        key: pattern.id.clone(),
        name: crate::pattern_names::pattern_label(pattern),
        picture: pattern_key(pattern),
        art: Art::Pattern(Arc::clone(pattern)),
    }
}

/// What the pattern picker's closed field shows of the picked `pattern` when that is not the picture of its row: a
/// pattern that is not square fills the field repeated. How the reference draws that one was not measured (#31105).
fn closed_swatch(pattern: &Arc<photocraft_doc::Pattern>) -> Option<Swatch> {
    let (_, id, pixels) = pattern_key(pattern);
    (pattern.width != pattern.height).then(|| Swatch {
        picture: ("pattern-repeated", id, pixels),
        art: Art::RepeatedPattern(Arc::clone(pattern)),
        ..pattern_swatch(pattern)
    })
}

/// Paints the whole of `texture` into `rect`.
fn paint_texture(cx: &ContentPainterCx, rect: Rect, texture: TextureId) {
    cx.picture(texture, rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), 0.0);
}

/// A pattern panel thumbnail: the preset's swatch.
fn swatch_thumb(inputs: &PanelInputs<Vec<Swatch>>, cx: &ContentPainterCx, rect: Rect, info: ThumbInfo<'_, PresetKey>) {
    if let PresetKey::Item(key) = info.key
        && let Some(swatch) = swatch_of(&inputs.thumbs, key)
    {
        swatch.paint(cx, rect);
    }
}

// ------------------------------------------------------------------ Gradients

/// A horizontal gradient chip for the preset popup and list rows.
fn paint_gradient_strip(cx: &ContentPainterCx, rect: Rect, stops: &[(f32, [f32; 4])]) {
    let colors: Vec<(f32, Srgba)> = stops.iter().map(|&(at, c)| (at, Srgba::new(c[0], c[1], c[2], c[3]))).collect();
    let (radius, edge) = GradientRamp::chip_look(&cx.style_cx());
    GradientRamp::paint_chip(cx, rect, radius, &colors, edge);
}

/// Reorients the existing ramp's premultiplied vertex colours along the square's main diagonal.
fn diagonal_gradient_mesh(rect: Rect, colors: &[(f32, Srgba)]) -> Option<egui::Mesh> {
    use craft::behavior::Axis;
    use craft::ui::primitives::ramp;
    use craft::ui::style::DataColor;

    if !rect.is_finite() || !(rect.width() > 0.0 && rect.height() > 0.0) {
        return None;
    }
    let stops: Vec<_> = colors.iter().map(|&(at, color)| (at, DataColor::new(Color32::from(color)))).collect();
    let strip = ramp(Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), egui::CornerRadius::ZERO, &stops, Axis::X).into_iter().find_map(|shape| match shape {
        egui::Shape::Mesh(mesh) => Some(mesh),
        _ => None,
    })?;
    // The ramp's vertices are pairs; leave an incomplete final pair out of the contour marks.
    let (pairs, _) = strip.vertices.as_chunks::<2>();
    let mut marks: Vec<_> = pairs.iter().map(|[first, _]| (first.pos.x, first.color)).collect();
    let original = marks.clone();
    // Include the contour's turn at 1/2, and enough edge samples for mesh_in's rounded corners.
    // Interpolate premultiplied sRGB vertex values just as the shared ramp does.
    for sample in 1..64 {
        let at = sample as f32 / 64.0;
        let between = original.windows(2).find_map(|pair| {
            let [a, b] = pair else { return None };
            (a.0 < at && b.0 > at).then_some((*a, *b))
        });
        if let Some((a, b)) = between {
            let color = a.1.lerp_to_gamma(b.1, (at - a.0) / (b.0 - a.0));
            marks.push((at, color));
        }
    }
    marks.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut mesh = egui::Mesh::default();
    for (at, color) in marks {
        let (a, b) = if at <= 0.5 { (pos2(2.0 * at, 0.0), pos2(0.0, 2.0 * at)) } else { (pos2(1.0, 2.0 * at - 1.0), pos2(2.0 * at - 1.0, 1.0)) };
        let base = u32::try_from(mesh.vertices.len()).ok()?;
        let second = base.checked_add(1)?;
        let point = |p: Pos2| pos2(rect.left() + p.x * rect.width(), rect.top() + p.y * rect.height());
        mesh.colored_vertex(point(a), color);
        mesh.colored_vertex(point(b), color);
        if base >= 2 {
            mesh.add_triangle(base - 2, base - 1, base);
            mesh.add_triangle(base - 1, second, base);
        }
    }
    Some(mesh)
}

/// A square panel thumbnail over the theme checkerboard, with the shared chip's corners and edge.
fn paint_gradient(cx: &ContentPainterCx, rect: Rect, stops: &[(f32, [f32; 4])]) {
    use craft::ui::primitives::{Checker, PaintShape, StrokeWidth};

    let colors: Vec<_> = stops.iter().map(|&(at, c)| (at, Srgba::new(c[0], c[1], c[2], c[3]))).collect();
    let (radius, edge) = GradientRamp::chip_look(&cx.style_cx());
    if let Some(mesh) = diagonal_gradient_mesh(rect, &colors) {
        if colors.iter().any(|(_, color)| color.a < 1.0) {
            cx.checker_with(&Checker::new(), rect, radius);
        }
        cx.mesh_in(rect, radius, mesh);
    }
    cx.with_draw(|draw| draw.stroke(&PaintShape::Rect(rect, radius), StrokeWidth::Thin, edge));
}

/// Window › Gradients: a click selects the gradient for the Gradient tool, a double click opens its inline rename,
/// and a drop on the canvas applies it.
pub fn gradients_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    // PLAN: the current-gradient strip above the browser needs a painter component; the browser's selected row shows it.
    let (names, inputs) = gradient_inputs(app);
    let grid = app.ui.presets_ui.browsers.get(GRADIENTS.id).is_none_or(|state| state.view == PresetView::Grid);
    let source = gradient_source(inputs, if grid { gradient_diagonal_thumb } else { gradient_thumb });
    let zone = canvas_zone(app);
    let look = Look { cell: Some(if grid { CellShape::Square } else { CellShape::ratio(32, 18) }), ..Look::default() };
    let (events, keys) = show(&mut app.ui.presets_ui, zone, ui, GRADIENTS, &source, look);
    apply(app, ui.ctx(), GRADIENTS, &names, &keys, events);
}

/// The Gradients panel's presets, which the gradient picker shows too: the folder names, and the folders in the panel's
/// order with their stops resolved against the current colours.
fn gradient_inputs(app: &PhotocraftApp) -> (Vec<String>, PanelInputs<Vec<ResolvedGradient>>) {
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let groups = &app.session.presets().gradients;
    fn folder(group: &photocraft_engine::presets::Group<photocraft_engine::presets::gradients::GradientPreset>, prefix: &str) -> Folder {
        let key = if prefix.is_empty() { gradient_component(&group.name) } else { format!("{prefix}{SUBGROUP_SEP}{}", gradient_component(&group.name)) };
        Folder {
            name: group.name.clone(),
            label: group.name.clone(),
            items: group.items.iter().map(|preset| (format!("{key}{SUBGROUP_SEP}{}", gradient_component(&preset.name)), preset.name.clone())).collect(),
            subgroups: group.subgroups.iter().map(|sg| folder(sg, &key)).collect(),
            key,
        }
    }
    fn collect_stops(
        group: &photocraft_engine::presets::Group<photocraft_engine::presets::gradients::GradientPreset>,
        prefix: &str,
        fg: [f32; 4],
        bg: [f32; 4],
        out: &mut Vec<ResolvedGradient>,
    ) {
        let key = if prefix.is_empty() { gradient_component(&group.name) } else { format!("{prefix}{SUBGROUP_SEP}{}", gradient_component(&group.name)) };
        for preset in &group.items {
            out.push((format!("{key}{SUBGROUP_SEP}{}", gradient_component(&preset.name)), preset.folder.clone(), preset.resolve(fg, bg)));
        }
        for sg in &group.subgroups {
            collect_stops(sg, &key, fg, bg, out);
        }
    }
    let folders: Vec<Folder> = groups.iter().map(|g| folder(g, "")).collect();
    let names = names_of(&folders);
    let mut stops: Vec<ResolvedGradient> = Vec::new();
    for group in groups {
        collect_stops(group, "", fg, bg, &mut stops);
    }
    (names, PanelInputs::new(&app.ui.presets_ui, GRADIENTS, folders, stops))
}

/// The library positions of the Gradients panel's top-level folders in the order it draws them (the order the user
/// dragged them into), for the commands that step through the panel's presets.
pub(crate) fn gradient_group_order(app: &PhotocraftApp) -> Vec<usize> {
    let names: Vec<String> = app.session.presets().gradients.iter().map(|group| group.name.clone()).collect();
    app.ui.presets_ui.display_order(GRADIENTS.id, &names)
}

/// A gradient preset's row key (its group and name, or its qualified subgroup key: [`gradient_parts`]), its folder path
/// below its group or subgroup, and its stops (offset, RGBA), resolved against the current colours.
type ResolvedGradient = (String, Vec<String>, Vec<(f32, [f32; 4])>);

/// The folder of `folders`, or of their subgroups, that holds the preset row `item`.
fn folder_holding<'a>(folders: &'a [Folder], item: &str) -> Option<&'a Folder> {
    folders.iter().find_map(|folder| if folder.items.iter().any(|(key, _)| key == item) { Some(folder) } else { folder_holding(&folder.subgroups, item) })
}

/// The presets of `folder` and of its subgroups.
fn folder_count(folder: &Folder) -> usize {
    folder.items.len() + folder.subgroups.iter().map(folder_count).sum::<usize>()
}

fn gradient_source(
    inputs: PanelInputs<Vec<ResolvedGradient>>,
    thumb: ThumbFn<PanelInputs<Vec<ResolvedGradient>>, PresetKey>,
) -> PresetSource<'static, PresetKey> {
    let editable = |_: &PanelInputs<Vec<ResolvedGradient>>, key: &PresetKey| !matches!(key, PresetKey::GradientFolder(_));
    PresetSource::new(
        inputs,
        PresetFns::new(gradient_rows).thumb(thumb).can_rename(editable).can_delete(editable).accepts(|inputs, drag, target, _| {
            if drag.keys.len() != 1 || matches!(drag.grabbed, PresetKey::GradientFolder(_)) {
                return false;
            }
            let PresetKey::Item(name) = &drag.grabbed else {
                return !target.is_some_and(|key| matches!(key, PresetKey::GradientFolder(_)));
            };
            let folder_of = |item: &str| {
                let group = folder_holding(&inputs.folders, item)?;
                let (_, path, _) = inputs.thumbs.iter().find(|(key, _, _)| key == item)?;
                Some((group.key.as_str(), path.as_slice()))
            };
            let Some((group, folder)) = folder_of(name) else { return false };
            match target {
                Some(PresetKey::Item(other)) => {
                    folder_of(other).is_some_and(|(other_group, other_folder)| folder == other_folder && (folder.is_empty() || group == other_group))
                }
                Some(PresetKey::GradientFolder(path)) => {
                    path.split_first().is_some_and(|(other_group, other_folder)| group == other_group && folder == other_folder)
                }
                _ => folder.is_empty(),
            }
        }),
    )
}

fn gradient_rows(inputs: &PanelInputs<Vec<ResolvedGradient>>, _: &Env) -> Vec<PresetRow<PresetKey>> {
    let paths: std::collections::BTreeMap<_, _> = inputs.thumbs.iter().map(|(name, path, _)| (name.as_str(), path.as_slice())).collect();
    let mut rows = Vec::new();
    for group in inputs.order.iter().filter_map(|&at| inputs.folders.get(at)) {
        gradient_folder_rows(group, 0, &paths, &mut rows);
    }
    rows
}

/// The rows of the gradient `folder` at `depth`: its header, its subgroups' rows one level deeper (#17550), then its
/// presets under the folders of their paths.
fn gradient_folder_rows(folder: &Folder, depth: usize, paths: &std::collections::BTreeMap<&str, &[String]>, rows: &mut Vec<PresetRow<PresetKey>>) {
    rows.push(PresetRow::group(PresetKey::Group(folder.key.clone()), folder.label.clone(), depth).count(folder_count(folder)));
    for subgroup in &folder.subgroups {
        gradient_folder_rows(subgroup, depth + 1, paths, rows);
    }
    let mut items: Vec<_> = folder.items.iter().map(|(key, name)| (paths.get(key.as_str()).copied().unwrap_or_default(), key, name)).collect();
    items.sort_by_key(|(left, ..)| *left);
    let mut previous: &[String] = &[];
    for (path, key, name) in items {
        let shared = path.iter().zip(previous).take_while(|(left, right)| left == right).count();
        for (index, label) in path.iter().enumerate().skip(shared) {
            let key = std::iter::once(&folder.key).chain(&path[..=index]).cloned().collect();
            rows.push(PresetRow::group(PresetKey::GradientFolder(key), label.clone(), depth + index + 1));
        }
        rows.push(PresetRow::item(PresetKey::Item(key.clone()), name.clone(), depth + path.len() + 1));
        previous = path;
    }
}

/// A gradient panel thumbnail: the preset's stops, resolved against the current colours.
fn gradient_thumb(inputs: &PanelInputs<Vec<ResolvedGradient>>, cx: &ContentPainterCx, rect: Rect, info: ThumbInfo<'_, PresetKey>) {
    if let PresetKey::Item(name) = info.key
        && let Some((_, _, stops)) = inputs.thumbs.iter().find(|(preset, _, _)| preset == name)
    {
        paint_gradient_strip(cx, rect, stops);
    }
}

fn gradient_diagonal_thumb(inputs: &PanelInputs<Vec<ResolvedGradient>>, cx: &ContentPainterCx, rect: Rect, info: ThumbInfo<'_, PresetKey>) {
    if let PresetKey::Item(name) = info.key
        && let Some((_, _, stops)) = inputs.thumbs.iter().find(|(preset, _, _)| preset == name)
    {
        paint_gradient(cx, rect, stops);
    }
}

// ------------------------------------------------------------------ Patterns

/// Panel rows get their labels from the folders. The swatches carry the full hover text.
fn pattern_panel_rows(inputs: &PanelInputs<Vec<Swatch>>, env: &Env) -> Vec<PresetRow<PresetKey>> {
    let mut rows = panel_rows(inputs, env);
    for row in &mut rows {
        if let PresetKey::Item(key) = &row.key
            && let Some(swatch) = swatch_of(&inputs.thumbs, key)
        {
            row.tooltip = Some(swatch.name.clone());
        }
    }
    rows
}

fn panel_pattern_swatch(pattern: &Arc<photocraft_doc::Pattern>, library: &PatternLibrary) -> Swatch {
    let size = library.stored.get(&pattern.id).copied().unwrap_or((pattern.width, pattern.height));
    let mut swatch = pattern_swatch(pattern);
    swatch.name = super::options_bar::fill::pattern_tip_at(pattern, size, &swatch.name);
    swatch
}

#[cfg(test)]
#[path = "pattern_tooltip_tests.rs"]
mod pattern_tooltip_tests;

/// Window › Patterns: the library's patterns in the panel's folders. A click selects, a double click or a drop on
/// the canvas fills with the pattern.
pub fn patterns_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    // Until the preset store has loaded the saved patterns, their folder entries would look deleted: don't prune
    // them yet.
    if app.services.preset_store.is_none() {
        photocraft_engine::presets::patterns::sync(&mut app.session);
    }
    let library = held_patterns(app);
    let folders: Vec<Folder> = app
        .session
        .presets()
        .pattern_groups
        .iter()
        .map(|group| {
            let items = group
                .items
                .iter()
                .filter_map(|id| library.iter().find(|pattern| &pattern.id == id))
                .map(|pattern| (pattern.id.clone(), crate::pattern_names::pattern_label(pattern)))
                .collect();
            Folder::new(group.name.clone(), items).labelled(crate::pattern_names::group_label(&group.name))
        })
        .collect();
    let names = names_of(&folders);
    let swatches: Vec<Swatch> = folders
        .iter()
        .flat_map(|folder| &folder.items)
        .filter_map(|(id, _)| library.iter().find(|pattern| &pattern.id == id))
        .map(|pattern| panel_pattern_swatch(pattern, &app.session.patterns))
        .collect();
    let inputs = PanelInputs::new(&app.ui.presets_ui, PATTERNS, folders, swatches);
    let source = PresetSource::new(inputs, PresetFns::new(pattern_panel_rows).thumb(swatch_thumb));
    let zone = canvas_zone(app);
    // A right-click below the patterns opens nothing, as in the reference application (#31575).
    let look = Look { row_menu_needs_row: true, ..Look::default() };
    let (events, keys) = show(&mut app.ui.presets_ui, zone, ui, PATTERNS, &source, look);
    apply(app, ui.ctx(), PATTERNS, &names, &keys, events);
}

// ------------------------------------------------------------------ Styles

/// The most height the Styles presets take before they scroll.
const STYLES_HEIGHT: f32 = 300.0;

/// The 64×64 thumbnail of `preset`, drawn over `session`'s patterns.
pub(crate) fn style_image(session: &photocraft_engine::Session, preset: &photocraft_engine::presets::styles::StylePreset) -> ColorImage {
    const S: u32 = 64;
    let px = photocraft_engine::presets::styles::thumbnail(session, preset, S);
    ColorImage::from_rgba_unmultiplied([S as usize, S as usize], &px)
}

/// [`style_image`] on the grey sample tile for any style, effects or not (the Layer Style dialog's preview).
fn sample_image(session: &photocraft_engine::Session, preset: &photocraft_engine::presets::styles::StylePreset) -> ColorImage {
    const S: u32 = 64;
    let px = photocraft_engine::presets::styles::sample_thumbnail(session, preset, S);
    ColorImage::from_rgba_unmultiplied([S as usize, S as usize], &px)
}

/// A copy of `patterns` whose stored large patterns resolve from their in-memory previews instead of
/// needing a preset store, for 64×64 style thumbnails painted inside `'static` closures.
pub(crate) fn preview_patterns(patterns: &PatternLibrary) -> PatternLibrary {
    let mut copy = patterns.clone();
    copy.stored.clear();
    copy
}

/// The 64×64 thumbnail of `preset` painted from `patterns` without a preset store: saved patterns
/// larger than 128 px draw from the preview the library already holds, scaled by the ratio of their
/// full size to the preview size so the pattern tiles at the same visual scale.
pub(crate) fn preview_style_image(patterns: &PatternLibrary, preset: &StylePreset) -> ColorImage {
    let (scratch, adjusted) = preview_scratch(patterns, preset);
    style_image(&scratch, &adjusted)
}

/// [`preview_style_image`] for the Layer Style dialog's live preview: the draft on the grey sample tile, so a
/// draft without effects still shows its blend mode and Fill instead of the saved style's "none" picture.
pub(crate) fn preview_sample_image(patterns: &PatternLibrary, preset: &StylePreset) -> ColorImage {
    let (scratch, adjusted) = preview_scratch(patterns, preset);
    sample_image(&scratch, &adjusted)
}

/// The scratch session holding `patterns` and `preset` with its pattern scales adjusted, as
/// [`preview_style_image`] describes.
fn preview_scratch(patterns: &PatternLibrary, preset: &StylePreset) -> (photocraft_engine::Session, StylePreset) {
    let mut scratch = photocraft_engine::Session::new();
    scratch.patterns = preview_patterns(patterns);
    let mut adjusted = preset.clone();
    for fx in &mut adjusted.effects {
        if let photocraft_doc::Effect::PatternOverlay { name, id, scale, .. } = fx {
            let pat = if id.is_empty() && name.is_empty() {
                patterns.items.first()
            } else {
                let key = if id.is_empty() { name.as_str() } else { id.as_str() };
                photocraft_doc::pattern::find(&patterns.items, key, key)
            };
            if let Some(pat) = pat
                && let Some(&(full_w, full_h)) = patterns.stored.get(&pat.id)
                && pat.width > 0
                && pat.height > 0
            {
                let factor = full_w.max(full_h) as f32 / pat.width.max(pat.height) as f32;
                if factor.is_finite() && factor > 0.0 {
                    *scale *= factor;
                }
            }
        }
    }
    (scratch, adjusted)
}

/// What the style thumbnails draw from: every style with its picture's key, and the patterns their effects use, as the
/// app holds them when the thumbnails' presets are built.
#[derive(PlainData)]
pub(crate) struct StyleLibrary {
    /// Each style and the number its picture is keyed by in the texture store ([`style_stamp`]).
    #[plain_data(assume = "engine presets: owned values with no interior mutability")]
    styles: Vec<(u64, StylePreset)>,
    #[plain_data(assume = "the engine's pattern library: owned patterns with no interior mutability")]
    patterns: PatternLibrary,
}

/// The texture store key of `style`'s picture: everything the style holds and the pixels of the patterns its effects
/// may draw (`patterns`, a [`patterns_stamp`]), so a style or pattern edit under the same name draws anew.
fn style_stamp(style: &StylePreset, patterns: u64) -> u64 {
    let mut hasher = DefaultHasher::new();
    format!("{style:?}").hash(&mut hasher);
    patterns.hash(&mut hasher);
    hasher.finish()
}

impl StyleLibrary {
    /// The app's styles and patterns now: the held library while the presets and the patterns are unchanged, so the
    /// views keyed by it settle.
    pub(crate) fn held(app: &mut PhotocraftApp) -> Arc<Tracked<Self>> {
        let patterns = patterns_stamp(&app.session.patterns);
        let stamp = (app.session.presets().revision(), patterns);
        if let Some((held, library)) = &app.preset_art.styles
            && *held == stamp
        {
            return Arc::clone(library);
        }
        let styles =
            app.session.presets().styles.iter().flat_map(|group| group.items.iter()).map(|style| (style_stamp(style, patterns), style.clone())).collect();
        let library = Arc::new(Tracked::new(StyleLibrary { styles, patterns: app.session.patterns.clone() }));
        app.preset_art.styles = Some((stamp, Arc::clone(&library)));
        library
    }

    /// Paints the thumbnail of the style `name`. A picture is rendered on a texture miss only, under one key for
    /// every place that shows the style, so they share the textures.
    pub(crate) fn paint(&self, cx: &ContentPainterCx, rect: Rect, name: &str) {
        let Some((stamp, style)) = self.styles.iter().find(|(_, style)| style.name == name) else { return };
        picture(cx, rect, ("style", *stamp), || self.render_thumbnail(style));
    }

    pub(crate) fn render_thumbnail(&self, style: &StylePreset) -> ColorImage {
        preview_style_image(&self.patterns, style)
    }
}

/// A Styles panel thumbnail.
fn style_thumb(inputs: &PanelInputs<Arc<Tracked<StyleLibrary>>>, cx: &ContentPainterCx, rect: Rect, info: ThumbInfo<'_, PresetKey>) {
    if let PresetKey::Item(name) = info.key {
        inputs.thumbs.paint(cx, rect, name);
    }
}

/// Window › Styles: a click applies the style to the selected layers (Shift adds its effects), a drop on the canvas
/// applies it to the active layer.
pub fn styles_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let folders = style_folders(app);
    let names = names_of(&folders);
    let outside = styles_outside(app);
    let library = StyleLibrary::held(app);
    let source = panel_source(PanelInputs::new(&app.ui.presets_ui, STYLES, folders, library).top(outside.clone()), style_thumb);
    let zone = canvas_zone(app);
    let look = Look { room_height: Some(STYLES_HEIGHT), ..Look::default() };
    let (mut events, keys) = show(&mut app.ui.presets_ui, zone, ui, STYLES, &source, look);
    events.retain(|event| !drops_outside(event, &keys, &outside));
    apply(app, ui.ctx(), STYLES, &names, &keys, events);
}

/// The styles outside the groups, as (key, name), which stand after the last folder (#32118).
fn styles_outside(app: &PhotocraftApp) -> Vec<(String, String)> {
    let (_, outside) = photocraft_engine::presets::split_outside(&app.session.presets().styles);
    outside.into_iter().map(|style| (style.name.clone(), style.name.clone())).collect()
}

/// Whether `event` drops a preset below one of the presets `outside` the folders. [`act`] would put it into the last
/// folder, where the drop does not point.
fn drops_outside(event: &PresetEvent<PresetKey>, rows: &[PresetKey], outside: &[(String, String)]) -> bool {
    let PresetEvent::Reorder(edit) = event else { return false };
    let Some(mv) = edit.value().filter(|mv| matches!(mv.key, PresetKey::Item(_))) else { return false };
    let above = rows.iter().filter(|key| !mv.keys.contains(key)).take(mv.to).last();
    matches!(above, Some(PresetKey::Item(name)) if outside.iter().any(|(key, _)| key == name))
}

/// The Styles folders: each style group with its styles, keyed and named by the style's name.
fn style_folders(app: &PhotocraftApp) -> Vec<Folder> {
    let (groups, _) = photocraft_engine::presets::split_outside(&app.session.presets().styles);
    groups.iter().map(|group| Folder::new(group.name.clone(), group.items.iter().map(|style| (style.name.clone(), style.name.clone())).collect())).collect()
}

/// The pick purpose of the style library files, which keeps their last folder.
const STYLE_FILES: &str = "styles";

/// The Styles files: Load… reads a style library (`.asl`); Save… writes `export`, offered while there are styles.
fn style_files(any: bool, export: Option<PresetExport>) -> PresetFiles<'static, PresetKey> {
    PresetFiles::new(STYLE_FILES, tl!("Style Library"), &["asl"]).export(move |_| export.clone()).can_export(move |_| any)
}

/// What the Styles panel menu is built from: whether any style exists, the selected style and the browser's view.
fn styles_menu_facts(app: &PhotocraftApp) -> (bool, Option<PresetKey>, PresetView) {
    let any = app.session.presets().styles.iter().any(|group| !group.items.is_empty());
    let selected = app.ui.presets_ui.selected.get(STYLES.id).cloned().map(PresetKey::Item);
    let view = app.ui.presets_ui.browsers.get(STYLES.id).map_or(PresetView::Grid, |state| state.view);
    (any, selected, view)
}

/// The rows of the Styles panel menu: the framework's `PresetPanelMenu` rows. Save… writes the selected style, else
/// every style.
pub(crate) fn styles_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    let (any, selected, view) = styles_menu_facts(app);
    let files = style_files(any, None);
    PresetPanelMenu::new(view).new_group(true).files(&files).selected(selected.as_ref()).rows()
}

/// The state of each command `styles_rows` offers, read from the same rows so the two lists cannot drift.
pub(crate) fn styles_states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    let (any, selected, view) = styles_menu_facts(app);
    let files = style_files(any, None);
    let menu = PresetPanelMenu::new(view).new_group(true).files(&files).selected(selected.as_ref());
    menu.rows()
        .into_iter()
        .filter_map(|row| {
            let PanelRow::Command(command) = row else { return None };
            let id = PresetCommands::from_ref(&command)?;
            let mut state = CommandState::new().enabled(menu.enabled(id));
            if let Some(on) = menu.checked(id) {
                state = state.checked(on);
            }
            Some((command, state))
        })
        .collect()
}

/// [`styles_states`], derived from what it reads: the presets the styles live in, the selected style and the browser's
/// view.
pub(crate) fn styles_source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let view = app.ui.presets_ui.browsers.get(STYLES.id).map_or(PresetView::Grid, |state| state.view);
    let facts = (app.session.presets().revision(), app.ui.presets_ui.selected.get(STYLES.id), view);
    crate::app::framework::derived_states(app, name, &facts, || styles_states(app))
}

/// Runs a Styles panel menu command; `false` when `cmd` is not one of its commands.
pub(crate) fn styles_run(app: &mut PhotocraftApp, ctx: &egui::Context, cmd: &CommandRef) -> bool {
    let Some(command) = PresetCommands::from_ref(cmd) else { return false };
    let (any, selected, view) = styles_menu_facts(app);
    let files = style_files(any, None);
    let menu = PresetPanelMenu::new(view).new_group(true).files(&files).selected(selected.as_ref());
    let action = match command {
        PresetCommands::Save => export_styles(app, selected.as_ref()).and_then(|(export, count)| {
            style_files(any, Some(export)).request(PresetCommands::Save, selected.as_ref()).map(|request| (PresetMenuAction::File(request), count))
        }),
        command => menu.run_command(command).map(|action| (action, 0)),
    };
    let Some((action, count)) = action else { return true };
    let result = match action {
        PresetMenuAction::View(view) => {
            app.ui.presets_ui.browsers.entry(STYLES.id.to_string()).or_default().view = view;
            Ok(Value::Null)
        }
        PresetMenuAction::NewGroup => {
            let names = names_of(&style_folders(app));
            apply(app, ctx, STYLES, &names, &[], vec![PresetEvent::Footer(PresetFooterEvent::NewGroup)]);
            Ok(Value::Null)
        }
        PresetMenuAction::File(request) => style_file(app, request, count),
        _ => Ok(Value::Null),
    };
    if let Err(error) = result
        && error != "cancelled"
    {
        app.ui.status = error;
        app.ui.status_error = true;
    }
    true
}

/// The `.asl` of the `selected` style, else of every style, through `style.presets.exportAsl`, suggested as the
/// style's name (or "Styles") without path-illegal characters; with the number of styles it holds.
fn export_styles(app: &mut PhotocraftApp, selected: Option<&PresetKey>) -> Option<(PresetExport, u64)> {
    let name = match selected {
        Some(PresetKey::Item(name)) => Some(name.as_str()),
        _ => None,
    };
    let reply = run(app, "style.presets.exportAsl", name.map_or_else(|| json!({}), |name| json!({"styles": [name]})))?;
    let bytes = reply["data"].as_str().and_then(photocraft_engine::paint::tile::b64_decode)?;
    let stem: String = name.unwrap_or("Styles").chars().filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect();
    let stem = if stem.trim().is_empty() { "Styles" } else { stem.trim() };
    Some((PresetExport::new(format!("{stem}.asl"), bytes), reply["count"].as_u64().unwrap_or(0)))
}

/// Runs a Styles file request: Load… imports the picked style library, Save… writes the export (`count` styles) where
/// the user picks.
fn style_file(app: &mut PhotocraftApp, request: PresetFileRequest, count: u64) -> Result<Value, String> {
    match request {
        PresetFileRequest::Open { extensions, .. } => {
            let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
            app.pick_file_bytes_filtered(&extensions, |app, name, bytes| match crate::preset_files_ui::open(app, &name, &bytes) {
                Some(result) => result.map(|()| Value::Null),
                None => Err(crate::i18n::fmt(tl!("{file} is not a style library (.asl)"), &[("file", &crate::file_open::display_name(&name))])),
            })
        }
        PresetFileRequest::Save { file_name, bytes, .. } => app.pick_save(&file_name, move |app, path| {
            let write = app.services.write.as_mut().ok_or("no writer configured")?;
            write(&path, &bytes)?;
            app.ui.status_error = false;
            app.ui.status = crate::i18n::fmt(
                &crate::i18n::trn(crate::i18n::current(), count, "Exported {n} style to {file}", "Exported {n} styles to {file}"),
                &[("file", &crate::file_open::display_name(&path))],
            );
            Ok(json!({"path": path, "count": count}))
        }),
        _ => Ok(Value::Null),
    }
}

fn names_of(folders: &[Folder]) -> Vec<String> {
    folders.iter().map(|folder| folder.name.clone()).collect()
}

// ------------------------------------------------------------------ Shapes

/// The 64×64 raster of a shape: its coverage as the alpha of a mid grey, which reads on a light and a dark panel
/// (`ContentPainterCx::picture` takes no tint).
pub(crate) fn shape_image(shape: &photocraft_engine::presets::shapes::ShapePreset) -> ColorImage {
    const S: u32 = 64;
    let coverage = photocraft_engine::presets::shapes::thumbnail(&shape.path, S);
    ColorImage::new(
        [S as usize, S as usize],
        coverage.iter().map(|a| Color32::from_rgba_unmultiplied(150, 150, 150, (a.clamp(0.0, 1.0) * 255.0).round() as u8)).collect(),
    )
}

/// The texture cache key of a shape's raster: its panel key ([`shape_keys`]) and a hash of its outline, so another shape
/// that takes over the key (a delete moves the shapes after it up a place) draws its own picture.
fn shape_key(key: &str, shape: &ShapePreset) -> PictureKey {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let path = &shape.path;
    (std::mem::discriminant(&path.fill_rule), path.inverted, path.subpaths.len()).hash(&mut h);
    for sp in &path.subpaths {
        (sp.closed, std::mem::discriminant(&sp.op), sp.knots.len()).hash(&mut h);
        for k in &sp.knots {
            for p in [k.anchor, k.in_ctrl, k.out_ctrl] {
                (p.x.to_bits(), p.y.to_bits()).hash(&mut h);
            }
            k.smooth.hash(&mut h);
        }
    }
    ("shape", key.to_string(), h.finish())
}

/// The swatch of `shape` under its panel `key`, named by its name.
fn shape_swatch(key: String, shape: ShapePreset) -> Swatch {
    Swatch { picture: shape_key(&key, &shape), key, name: shape.name.clone(), art: Art::Shape(Arc::new(shape)) }
}

/// Separates the parts of the key of a shape whose name another shape has too. A name holding it is keyed by its group
/// and position too, with the separator escaped in the parts ([`escape_key_part`]), so a key that holds it is never a
/// plain name.
const SHAPE_KEY_SEP: char = '\u{1f}';

/// Escapes [`SHAPE_KEY_SEP`] and itself in the name and group of a key.
const SHAPE_KEY_ESC: char = '\u{1e}';

/// `part` (a shape or group name) for a key: [`SHAPE_KEY_ESC`] and [`SHAPE_KEY_SEP`] escaped.
fn escape_key_part(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    for c in part.chars() {
        match c {
            SHAPE_KEY_ESC => out.extend([SHAPE_KEY_ESC, 'e']),
            SHAPE_KEY_SEP => out.extend([SHAPE_KEY_ESC, 's']),
            c => out.push(c),
        }
    }
    out
}

/// The name a key `part` escaped ([`escape_key_part`]).
fn unescape_key_part(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    let mut chars = part.chars();
    while let Some(c) = chars.next() {
        if c != SHAPE_KEY_ESC {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('e') => out.push(SHAPE_KEY_ESC),
            Some('s') => out.push(SHAPE_KEY_SEP),
            Some(other) => out.extend([c, other]),
            None => out.push(c),
        }
    }
    out
}

/// The panel and picker keys of `groups`' shapes, group by group: a shape's name, or, for a name more than one shape
/// has (two custom shapes defined with one name, #14291), the name with its group and position, so each row is its own
/// shape. [`shape_ref`] turns a key back into the params that name the shape. `has_custom`: `groups` ends with the
/// defined custom shapes ([`photocraft_engine::presets::shapes::has_custom_shapes`]).
pub(crate) fn shape_keys(groups: &[photocraft_engine::presets::Group<ShapePreset>], has_custom: bool) -> Vec<Vec<String>> {
    let mut count = std::collections::HashMap::<&str, usize>::new();
    for shape in groups.iter().flat_map(|g| &g.items) {
        *count.entry(shape.name.as_str()).or_default() += 1;
    }
    groups
        .iter()
        .enumerate()
        .map(|(gi, g)| {
            g.items
                .iter()
                .enumerate()
                .map(|(i, shape)| {
                    if count.get(shape.name.as_str()).copied().unwrap_or(0) > 1 || shape.name.contains(SHAPE_KEY_SEP) {
                        // The position counts through every group of this name, so a library group named like the
                        // defined custom shapes' group never shares a key with them.
                        let i = photocraft_engine::presets::shapes::shape_position(groups, gi, i, has_custom).unwrap_or(i);
                        positioned_key(&shape.name, &g.name, i)
                    } else {
                        shape.name.clone()
                    }
                })
                .collect()
        })
        .collect()
}

/// A shape's key with its group and position: the name, the group's name and the position in that group's name.
fn positioned_key(name: &str, group: &str, position: usize) -> String {
    format!("{}{SHAPE_KEY_SEP}{}{SHAPE_KEY_SEP}{position}", escape_key_part(name), escape_key_part(group))
}

/// The key the Custom Shape tool stores for the shape at (group `gi`, index `ii`) of `groups`; `keys` are the
/// [`shape_keys`] of `groups`. A defined custom shape is keyed by group and position also while its name is unique: its
/// positions count the defined shapes first, so a library shape that later gets its name (Migrate Presets, New, an
/// append) neither moves it nor takes its place (#30929). Any other shape has its [`shape_keys`] key.
fn tool_shape_key(groups: &[photocraft_engine::presets::Group<ShapePreset>], has_custom: bool, keys: &[Vec<String>], gi: usize, ii: usize) -> Option<String> {
    let group = groups.get(gi)?;
    let shape = group.items.get(ii)?;
    if has_custom && gi + 1 == groups.len() {
        let position = photocraft_engine::presets::shapes::shape_position(groups, gi, ii, has_custom)?;
        return Some(positioned_key(&shape.name, &group.name, position));
    }
    keys.get(gi)?.get(ii).cloned()
}

/// The key the Custom Shape tool stores when the row `key` ([`shape_keys`]) is chosen: [`tool_shape_key`] of the shape
/// [`shape_at`] finds, and `key` itself while no shape has its name.
pub(crate) fn chosen_tool_key(groups: &[photocraft_engine::presets::Group<ShapePreset>], has_custom: bool, key: &str) -> String {
    let keys = shape_keys(groups, has_custom);
    shape_at(groups, has_custom, key).and_then(|(gi, ii)| tool_shape_key(groups, has_custom, &keys, gi, ii)).unwrap_or_else(|| key.to_string())
}

/// The `shape.presets.place` / `shape.presets.edit` params that name the shape of the panel `key` ([`shape_keys`]):
/// `preset`, plus `group` and `position` for a name more than one shape has. `with_position` false leaves the
/// position out (a move names the shape by name and group).
pub(crate) fn shape_ref(key: &str, with_position: bool) -> Value {
    let parts: Vec<&str> = key.split(SHAPE_KEY_SEP).collect();
    let [name, group, position] = parts.as_slice() else { return json!({"preset": key}) };
    let Ok(position) = position.parse::<u64>() else { return json!({"preset": key}) };
    let (name, group) = (unescape_key_part(name), unescape_key_part(group));
    if with_position { json!({"preset": name, "group": group, "position": position}) } else { json!({"preset": name, "group": group}) }
}

/// Where the shape of the panel `key` ([`shape_keys`]) is in `groups`: (group index, index in the group). A key with a
/// group and position is that shape while it still has the key's name, and otherwise (the library changed since) the
/// first shape of the name, as [`finish_custom_shape`] falls back to. `has_custom` as for [`shape_keys`].
pub(crate) fn shape_at(groups: &[photocraft_engine::presets::Group<ShapePreset>], has_custom: bool, key: &str) -> Option<(usize, usize)> {
    shape_at_as(groups, has_custom, key, None)
}

/// [`shape_at`] for a key chosen when the shape had the outline `path`: a shape of the key's name with another outline
/// is not that shape. A position that now holds such a shape (shapes were deleted or defined since, also by an action or
/// a script) is not taken for it, and of the shapes of the name the one with the outline comes first. Without `path`
/// (`None`, or no shape of the name has it) the name decides, as in [`shape_at`].
pub(crate) fn shape_at_as(
    groups: &[photocraft_engine::presets::Group<ShapePreset>],
    has_custom: bool,
    key: &str,
    path: Option<&photocraft_doc::vector::Path>,
) -> Option<(usize, usize)> {
    let r = shape_ref(key, true);
    let name = r["preset"].as_str().unwrap_or(key);
    let same = |s: &ShapePreset| path.is_none_or(|p| &s.path == p);
    let exact = || {
        let position = usize::try_from(r["position"].as_u64()?).ok()?;
        let (gi, ii) = photocraft_engine::presets::shapes::shape_at_position(groups, r["group"].as_str()?, position, has_custom)?;
        groups.get(gi)?.items.get(ii).filter(|s| s.name == name && same(s)).map(|_| (gi, ii))
    };
    let named = |wanted: &dyn Fn(&ShapePreset) -> bool| {
        groups.iter().enumerate().find_map(|(gi, g)| g.items.iter().position(|s| s.name == name && wanted(s)).map(|ii| (gi, ii)))
    };
    exact().or_else(|| named(&same)).or_else(|| named(&|_| true))
}

/// The outline of the shape the row `key` names, kept with a chosen key ([`shape_at_as`]).
fn shape_path_of(groups: &[photocraft_engine::presets::Group<ShapePreset>], has_custom: bool, key: &str) -> Option<photocraft_doc::vector::Path> {
    let (gi, ii) = shape_at(groups, has_custom, key)?;
    Some(groups.get(gi)?.items.get(ii)?.path.clone())
}

/// The Shape picker's row key of the Custom Shape tool's shape `key` (chosen when the shape had the outline `path`, if
/// known): the [`shape_keys`] key of the shape [`shape_at_as`] finds, which is the one the tool draws. The tool keeps the key it was given, so a name keeps naming its first shape
/// once another shape has that name too (appending the default shapes, Define Custom Shape, #30929), and the field
/// still shows it. `key` itself while no shape has its name.
pub(crate) fn picker_shape_key(
    groups: &[photocraft_engine::presets::Group<ShapePreset>],
    has_custom: bool,
    key: &str,
    path: Option<&photocraft_doc::vector::Path>,
) -> String {
    shape_at_as(groups, has_custom, key, path).and_then(|(gi, ii)| shape_keys(groups, has_custom).get(gi)?.get(ii).cloned()).unwrap_or_else(|| key.to_string())
}

/// Whether the Shapes panel's selection `key`, chosen when its shape had the outline `path`, no longer stands on that
/// shape: `key` has a group and position, and neither that position nor any other shape of the name has the outline
/// now (an action or a script deleted, renamed or redefined the shape since). [`shape_at_as`] then falls back to the
/// first shape of the name, which the user never selected, so the panel clears the selection rather than frame it or
/// act on it. A selection with no outline kept has only its key to go by: a key with a group and position is stale
/// unless that position still holds a shape of the key's name. A bare name is never stale: the name decides there.
fn selection_is_stale(
    groups: &[photocraft_engine::presets::Group<ShapePreset>],
    has_custom: bool,
    key: &str,
    path: Option<&photocraft_doc::vector::Path>,
) -> bool {
    if shape_ref(key, true).get("position").is_none() {
        return false;
    }
    let Some(path) = path else { return !shape_stands_at_position(groups, has_custom, key) };
    shape_at_as(groups, has_custom, key, Some(path)).and_then(|(gi, ii)| groups.get(gi)?.items.get(ii)).is_none_or(|shape| &shape.path != path)
}

/// Whether the position the row `key` names (its group and position) still holds a shape of the key's name.
fn shape_stands_at_position(groups: &[photocraft_engine::presets::Group<ShapePreset>], has_custom: bool, key: &str) -> bool {
    let r = shape_ref(key, true);
    let (Some(name), Some(group), Some(position)) = (r["preset"].as_str(), r["group"].as_str(), r["position"].as_u64().and_then(|p| usize::try_from(p).ok()))
    else {
        return false;
    };
    photocraft_engine::presets::shapes::shape_at_position(groups, group, position, has_custom)
        .and_then(|(gi, ii)| groups.get(gi)?.items.get(ii))
        .is_some_and(|shape| shape.name == name)
}

/// The key of the chosen shape in the params of a command (`shape.presets.place`, the footer's delete). The commands
/// take a name for the first shape of the name. A key with no group and position stays as it is while that first shape
/// is the chosen one ([`shape_at_as`]), so the command finds it by its name, as it did before another shape got the name.
/// Otherwise (a key with a group and position, or a bare name whose outline is now that of a later shape of the name)
/// it is the row key of the chosen shape now ([`picker_shape_key`]): the name alone while no other shape has it, so an
/// action recorded with it plays back on other libraries, and with its group and position while shared, so the command
/// acts on the shape the panel frames and the tool previews (#30929).
fn command_shape_key(
    groups: &[photocraft_engine::presets::Group<ShapePreset>],
    has_custom: bool,
    key: &str,
    path: Option<&photocraft_doc::vector::Path>,
) -> String {
    let bare = shape_ref(key, true).get("position").is_none();
    if bare && shape_at_as(groups, has_custom, key, path) == shape_at(groups, has_custom, key) {
        key.to_string()
    } else {
        picker_shape_key(groups, has_custom, key, path)
    }
}

/// The shape the Custom Shape tool draws: the one the Shapes panel or the picker chose last ([`shape_at`]).
pub(crate) fn chosen_shape(app: &PhotocraftApp) -> Option<ShapePreset> {
    let mut groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
    let (gi, ii) = shape_at_as(&groups, has_custom, app.ui.presets_ui.shape(), app.ui.presets_ui.custom_shape_path.as_ref())?;
    let group = groups.get_mut(gi)?;
    (ii < group.items.len()).then(|| group.items.swap_remove(ii))
}

/// The shape name in the panel `key`.
pub(crate) fn shape_name(key: &str) -> String {
    shape_ref(key, false)["preset"].as_str().unwrap_or(key).to_string()
}

fn panel_group_parts(panel: PresetPanel, key: &str) -> (String, Option<String>) {
    let (name, parent) = group_key_parts(key);
    if panel.id == GRADIENTS.id { (gradient_decode(&name), parent.as_deref().map(gradient_decode)) } else { (name, parent) }
}

/// `params` with the fields of `more` added (both objects).
fn merged(mut params: Value, more: Value) -> Value {
    if let (Some(to), Value::Object(from)) = (params.as_object_mut(), more) {
        to.extend(from);
    }
    params
}

/// The params that name the preset of `key` in `panel`'s commands: `preset`, for a shape its group and position
/// when its name is shared ([`shape_ref`]), and for a subgroup preset its subgroup (`group`, [`item_key_parts`]).
fn item_ref(panel: PresetPanel, key: &str, with_position: bool) -> Value {
    if panel.id == SHAPES.id {
        return shape_ref(key, with_position);
    }
    if panel.id == GRADIENTS.id {
        return gradient_ref(json!({}), key);
    }
    let (preset, subgroup, _) = item_key_parts(key);
    with_qualifier(json!({"preset": preset}), subgroup, None)
}

/// A Shapes panel thumbnail: the shape's raster, inset from the tile's edge.
fn shape_thumb(inputs: &PanelInputs<Vec<Swatch>>, cx: &ContentPainterCx, rect: Rect, info: ThumbInfo<'_, PresetKey>) {
    if let PresetKey::Item(key) = info.key
        && let Some(swatch) = swatch_of(&inputs.thumbs, key)
    {
        swatch.paint(cx, rect.shrink(2.0));
    }
}

/// Window › Shapes: a click picks the shape for the Custom Shape tool, a double click places it, and a drop on the
/// canvas places it where it lands.
pub fn shapes_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let (folders, top, swatches) = shapes_panel_data(&app.session);
    let names = names_of(&folders);
    let source = panel_source(PanelInputs::new(&app.ui.presets_ui, SHAPES, folders, swatches).top(top), shape_thumb);
    let zone = canvas_zone(app);
    // The row of the selected shape, also when its stored key is a name another shape now shares (#30929).
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
    // A selection an action left without its shape is cleared, not moved to another shape of its name.
    if let Some(key) = app.ui.presets_ui.selected.get(SHAPES.id)
        && selection_is_stale(&groups, has_custom, key, app.ui.presets_ui.selected_shape_path.as_ref())
    {
        app.ui.presets_ui.selected.remove(SHAPES.id);
        app.ui.presets_ui.selected_shape_path = None;
    }
    let selected_row =
        app.ui.presets_ui.selected.get(SHAPES.id).map(|key| picker_shape_key(&groups, has_custom, key, app.ui.presets_ui.selected_shape_path.as_ref()));
    let (events, keys) = show(&mut app.ui.presets_ui, zone, ui, SHAPES, &source, Look { selected_row, ..Look::default() });
    apply(app, ui.ctx(), SHAPES, &names, &keys, events);
}

/// What the Shapes panel lists: the library's groups with their swatches, and the Define Custom Shape results at the
/// top level after the last group, as the Shape picker lists them (#14296, #22432). They come from their own list,
/// not from a group's name, so a library group named like their old group keeps its folder. Each shape has its
/// [`shape_keys`] key, so two shapes of one name stay apart (#14291).
fn shapes_panel_data(session: &photocraft_engine::Session) -> (Vec<Folder>, Vec<(String, String)>, Vec<Swatch>) {
    let mut groups = photocraft_engine::presets::shapes::all_groups(session);
    let mut keys = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(session));
    // `all_groups` adds the defined shapes as one last group, after the library's.
    let defined = if groups.len() > session.presets().shapes.len() { groups.pop().zip(keys.pop()) } else { None };
    let item = |keys: &[String], group: &photocraft_engine::presets::Group<ShapePreset>| -> Vec<(String, String)> {
        keys.iter().cloned().zip(group.items.iter().map(|shape| shape.name.clone())).collect()
    };
    let folders: Vec<Folder> = groups.iter().zip(&keys).map(|(group, keys)| Folder::new(group.name.clone(), item(keys, group))).collect();
    let top = defined.as_ref().map(|(group, keys)| item(keys, group)).unwrap_or_default();
    let swatches: Vec<Swatch> = groups
        .into_iter()
        .zip(keys)
        .chain(defined)
        .flat_map(|(group, keys)| keys.into_iter().zip(group.items))
        .map(|(key, shape)| shape_swatch(key, shape))
        .collect();
    (folders, top, swatches)
}

/// The tool's own fill as an RGBA array, alpha included, as the Shape tool sends it (`vector_ui`, #6695).
fn shape_fill(app: &PhotocraftApp) -> Value {
    let o = &app.ui.tool_options;
    if o.shape_fill { json!(o.shape_fill_color) } else { Value::Null }
}

/// The `shape.presets.place` params of `key`: at its default place, or in a square centred on the document point under
/// the drop at `at`.
fn shape_place(app: &PhotocraftApp, key: &str, at: Option<Pos2>) -> Value {
    let mut params = merged(shape_ref(key, true), json!({"fill": shape_fill(app), "useAlignedRendering": app.ui.tool_options.align_edges}));
    if at.is_some() && app.ui.tool_options.shape_mode == craft::draw::ui::shape::VectorMode::Shape {
        // The shape tools' stroke, whichever tool is active: the live stroke fields are the Pen tools' when one is.
        let mut options = (*app.ui.tool_options).clone();
        options.sync_shape_stroke(Tool::CustomShape);
        let stroke = crate::tools::vector_ui::shapes::stroke_param_of(app, &options);
        if !stroke.is_null() {
            params["stroke"] = stroke;
        }
    }
    if let Some(pos) = at
        && let (Some(c), Some(d)) = (crate::canvas::document_display::doc_point_at(app, pos), app.session.active())
    {
        let side = (d.doc.size.width.min(d.doc.size.height) as f64 * 0.3).max(8.0);
        params["rect"] = json!([c.x - side / 2.0, c.y - side / 2.0, side, side]);
    }
    // A drop onto the canvas is the reference's one "Make Shape from Path" step (#31961).
    if at.is_some() {
        params["historyName"] = json!("Make Shape from Path");
    }
    params
}

/// The pickers' view state, from the panel state's `browsers` (keyed by preset kind there, by `String` here).
fn picker_state(presets: &PresetUi, id: &str) -> PresetState<String> {
    let mut state = PresetState::new();
    if let Some(saved) = presets.browsers.get(id) {
        state.view = saved.view;
        state.zoom = saved.zoom;
        state.filter = saved.filter.clone();
        if id == SHAPE_PICKER {
            state.toggled = saved
                .toggled
                .iter()
                .filter_map(|key| match key {
                    PresetKey::Group(name) => Some(format!("{SHAPE_GROUP}{name}")),
                    PresetKey::Item(_) | PresetKey::GradientFolder(_) => None,
                })
                .collect();
        }
    }
    state
}

/// Keeps the view state of a picker's popover in `browsers[id]`.
// Other pickers retain their existing view-only policy; Shape folders map their stable prefixed keys explicitly.
fn keep_picker_state(presets: &mut PresetUi, id: &str, state: PresetState<String>) {
    let saved = presets.browsers.entry(id.to_string()).or_default();
    saved.view = state.view;
    saved.zoom = state.zoom;
    saved.filter = state.filter;
    if id == SHAPE_PICKER {
        saved.toggled = state.toggled.into_iter().filter_map(|key| key.strip_prefix(SHAPE_GROUP).map(|name| PresetKey::Group(name.to_owned()))).collect();
    }
}

/// Options-bar shape picker for the Custom Shape tool.
pub fn shape_picker(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    show_shape_picker(app, ui, None);
}

/// The Shape picker's saved view state, shared by the options bar's field and the canvas popover.
const SHAPE_PICKER: &str = "shapePicker";

/// The Shape picker: the options bar's field, or with `at` the popover a right-click on the canvas opens there with no
/// field (#13463). A pick sets the Custom Shape tool's shape. Returns whether the popover is still open.
fn show_shape_picker(app: &mut PhotocraftApp, ui: &mut egui::Ui, at: Option<Pos2>) -> bool {
    let source = PresetSource::new(shape_picker_data(&app.session), PresetFns::new(shape_rows));
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
    // The row of the shape the tool draws, also when its key is a name another shape now shares (#30929).
    let mut value = Some(picker_shape_key(&groups, has_custom, app.ui.presets_ui.shape(), app.ui.presets_ui.custom_shape_path.as_ref()));
    let before = value.clone();
    let mut state = picker_state(&app.ui.presets_ui, SHAPE_PICKER);
    let mut open = true;
    let picker = PresetPicker::new(tl!("Shape"), Bind::bound(&mut value), &source, Bind::bound(&mut state))
        .columns(5)
        .default_open(DefaultOpen::None)
        .keep_open()
        .resizable(craft::ui::runtime::memory::SaveKey::new("photocraft.shapePicker.size"));
    // The picked value comes back through `value`.
    let shown = match at {
        Some(at) => picker.at(at).opened(Bind::bound(&mut open)).show(ui).open,
        None => {
            let _ = picker.show(ui);
            true
        }
    };
    keep_picker_state(&mut app.ui.presets_ui, SHAPE_PICKER, state);
    if let Some(picked) = value.filter(|picked| before.as_ref() != Some(picked) && !picked.starts_with(SHAPE_GROUP)) {
        let chosen = chosen_tool_key(&groups, has_custom, &picked);
        app.ui.presets_ui.custom_shape_path = shape_path_of(&groups, has_custom, &chosen);
        app.ui.presets_ui.custom_shape = chosen;
    }
    open && shown
}

/// Where the canvas Shape picker is open, in screen points: kept for the session in the context's memory.
fn shape_popover_id() -> egui::Id {
    egui::Id::unique("photocraft.customShape.canvasPicker")
}

/// Opens the Shape picker at screen point `at`, as a right-click on the canvas with the Custom Shape tool does (#13463).
pub(crate) fn open_shape_popover(app: &PhotocraftApp, at: [f32; 2]) {
    app.ctx().data_mut(|d| d.insert_temp(shape_popover_id(), at));
}

/// Where the canvas Shape picker is open; `None` while it is closed.
pub(crate) fn shape_popover_at(app: &PhotocraftApp) -> Option<[f32; 2]> {
    app.ctx().data(|d| d.get_temp(shape_popover_id()))
}

/// The canvas Shape picker while it is open; it closes on an outside press, Escape, activation, or another tool.
pub(crate) fn show_shape_popover(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    // The picker is an overlay, not part of the canvas's measured size. Its sizing result is
    // not a live dismissal and must not clear the anchor before the real pass draws it.
    if ui.is_sizing_pass() {
        return;
    }
    let Some(at) = shape_popover_at(app) else { return };
    let still = app.ui.tool == crate::state::Tool::CustomShape && show_shape_picker(app, ui, Some(pos2(at[0], at[1])));
    if !still {
        app.ctx().data_mut(|d| d.remove_temp::<[f32; 2]>(shape_popover_id()));
    }
}

/// The key prefix of a shape group's row in the shape picker.
const SHAPE_GROUP: &str = "group:";

/// What the Shape picker lists: the library's groups with their swatches, and the Define Custom Shape results, which sit
/// at the top level after the last group, as in the reference application (#14296). They come from their own list, not
/// from a group's name, so a library group named like them keeps its folder. Each swatch has its [`shape_keys`] key,
/// so two shapes of one name stay apart (#14291).
fn shape_picker_data(session: &photocraft_engine::Session) -> (Vec<(String, Vec<Swatch>)>, Vec<Swatch>) {
    let all = photocraft_engine::presets::shapes::all_groups(session);
    let keys = shape_keys(&all, photocraft_engine::presets::shapes::has_custom_shapes(session));
    let library = session.presets().shapes.len();
    let mut groups: Vec<(String, Vec<Swatch>)> = all
        .into_iter()
        .zip(keys)
        .map(|(group, keys)| (group.name, keys.into_iter().zip(group.items).map(|(key, shape)| shape_swatch(key, shape)).collect()))
        .collect();
    // `all_groups` adds the defined shapes as one last group, after the library's.
    let top = if groups.len() > library { groups.pop().map(|(_, shapes)| shapes).unwrap_or_default() } else { Vec::new() };
    (groups, top)
}

/// The Shape picker's rows: each library group with its shapes, then the defined shapes at the top level.
fn shape_rows((groups, top): &(Vec<(String, Vec<Swatch>)>, Vec<Swatch>), _: &Env) -> Vec<PresetRow<String>> {
    let row = |shape: &Swatch, depth| {
        PresetRow::item(shape.key.clone(), shape.name.clone(), depth).tooltip(shape.name.clone()).preview_face(ThumbAspect::SQUARE, shape.face(2.0))
    };
    let mut rows = Vec::new();
    for (group, shapes) in groups {
        rows.push(PresetRow::group(format!("{SHAPE_GROUP}{group}"), group.clone(), 0));
        rows.extend(shapes.iter().map(|shape| row(shape, 1)));
    }
    rows.extend(top.iter().map(|shape| row(shape, 0)));
    rows
}

/// Custom Shape tool drag: places the selected shape in the dragged rect (⇧ keeps proportions).
/// `add_to` joins the shape to that shape layer with the given path operation instead of making a
/// new layer: the tool's `fill` and `stroke` are then not sent, and no placement is recorded (a
/// join into the layer just placed retires its record).
pub fn finish_custom_shape(
    app: &mut PhotocraftApp,
    rect: [f64; 4],
    keep: bool,
    fill: Value,
    stroke: Value,
    add_to: Option<(photocraft_doc::LayerId, &'static str)>,
) {
    // The shape the tool draws by the key the commands take: the name alone unless the tool's key has a group and
    // position and another shape has the name, so a recorded action finds it by name when it is played back on other
    // shapes (#30929).
    let key = {
        let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
        let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
        command_shape_key(&groups, has_custom, app.ui.presets_ui.shape(), app.ui.presets_ui.custom_shape_path.as_ref())
    };
    let name = shape_name(&key);
    let mut params = json!({"rect": rect, "keepAspect": keep, "useAlignedRendering": app.ui.tool_options.align_edges, "historyName": "Custom Shape Tool"});
    if let Some((target, op)) = add_to {
        params["addTo"] = json!(target.0);
        params["op"] = json!(op);
    } else {
        params["fill"] = fill;
        params["stroke"] = stroke;
    }
    // A shape picked by position whose library changed since falls back to the first shape of its name.
    let r = match app.run("shape.presets.place", merged(shape_ref(&key, true), params.clone())) {
        Ok(v) => Some(v),
        Err(_) if key != name => run(app, "shape.presets.place", merged(json!({"preset": name}), params)),
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            None
        }
    };
    if let Some(r) = &r {
        // Remember which layer this drag placed: the canvas box with its eight handles goes on the
        // shape just drawn (#13472). The command's answer names the layer.
        let doc = app.session.active().map(|st| st.doc.id);
        let layer = r.get("layer").and_then(Value::as_u64);
        if let (Some(doc), Some(layer)) = (doc, layer) {
            if add_to.is_none() {
                app.ui.presets_ui.placed_custom_shape = Some((doc, layer));
            } else if app.ui.presets_ui.placed_custom_shape == Some((doc, layer)) {
                // A join edits the existing layer: its earlier placement must not keep a box round the combined path.
                app.ui.presets_ui.placed_custom_shape = None;
            }
        }
    }
    if r.is_none() && !photocraft_engine::presets::shapes::all_groups(&app.session).iter().any(|g| g.items.iter().any(|s| s.name == name)) {
        let template = "No custom shape \"{name}\": pick one in the options bar or Window › Shapes";
        app.ui.status = crate::i18n::fmt(tl!(template), &[("name", &name)]);
    }
}

// ------------------------------------------------------------------ Tool Presets

#[cfg(test)]
#[path = "tool_presets_panel_menu_tests.rs"]
mod tool_presets_panel_menu_tests;

#[cfg(test)]
#[path = "tool_presets_empty_area_right_click_tests.rs"]
mod tool_presets_empty_area_right_click_tests;

#[cfg(test)]
#[path = "pattern_empty_area_menu_tests.rs"]
mod pattern_empty_area_menu_tests;

/// The command value of the Tool Presets row menu's Convert to Brush Preset.
const CONVERT_TO_BRUSH_PRESET: &str = "convertToBrushPreset";

/// Convert to Brush Preset in a tool preset's right-click menu, greyed for a preset of another tool than the Brush.
/// `presets` are the listed presets as (name, tool name).
fn tool_preset_convert_item(presets: &[(String, String)], key: &PresetKey) -> Vec<Entry<String>> {
    let PresetKey::Item(name) = key else { return Vec::new() };
    let Some((_, tool)) = presets.iter().find(|(preset, _)| preset == name) else { return Vec::new() };
    let entry = Entry::new(CONVERT_TO_BRUSH_PRESET.to_owned(), tl!("Convert to Brush Preset").to_owned());
    if photocraft_engine::presets::tools::converts_to_brush_preset(tool) {
        vec![entry]
    } else {
        vec![entry.enabled(false).disabled_reason(tl!("Only presets of the brush tools convert to brush presets.").to_owned())]
    }
}

/// The row menu of the Tool Presets panel (#31474) and of the options bar's tool preset picker (#19787): New Tool
/// Preset…, Rename Tool Preset… and Delete Tool Preset, a divider, then Convert to Brush Preset. `presets` are the
/// listed presets as (name, tool name); a key that names none of them has no menu.
pub(crate) fn tool_preset_row_items(presets: &[(String, String)], key: &PresetKey) -> Vec<Entry<String>> {
    let convert = tool_preset_convert_item(presets, key);
    if convert.is_empty() {
        return Vec::new();
    }
    let row = |command: ToolPresetsCommand| Entry::new(CommandRef::from(command).id.to_string(), tool_presets_title(command).to_owned());
    let mut entries = vec![row(ToolPresetsCommand::New), row(ToolPresetsCommand::Rename), row(ToolPresetsCommand::Delete), Entry::separator()];
    entries.extend(convert);
    entries
}

/// Says why a pick in the tool preset picker's row menu did nothing: the presets changed after the menu opened.
pub(crate) fn report_stale_tool_preset(app: &mut PhotocraftApp) {
    crate::dialogs::alerts::report_error(app, tl!("The tool preset changed. Select it again."));
}

/// Runs the row `command` of the row menu of the preset `name` ([`tool_preset_row_items`]). Rename, Delete and Convert
/// act on `name` itself: the right-click that opened the menu selects the row only when its preset could be applied, so
/// the selected preset can be another one.
pub(crate) fn tool_preset_row_run(app: &mut PhotocraftApp, ctx: &egui::Context, name: &str, command: &str) {
    // `name` is the browser's row key, which stands for one of several presets of a name.
    if tool_presets::row_index(app, name).is_none() {
        report_stale_tool_preset(app);
        return;
    }
    let is = |known: ToolPresetsCommand| CommandRef::from(known).id == command;
    if is(ToolPresetsCommand::New) {
        let _ = tool_presets_run(app, ctx, &CommandRef::from(ToolPresetsCommand::New));
    } else if is(ToolPresetsCommand::Rename) {
        open_tool_preset_name(app, name);
    } else if is(ToolPresetsCommand::Delete) {
        ask_to_delete_tool_preset(app, name);
    } else if command == CONVERT_TO_BRUSH_PRESET && run(app, "tool.presets.convert", tool_presets::row_params(name)).is_some() {
        // The new brush preset shows in the Brushes panel.
        let _ = crate::panels::panel_docking::show_panel(app, "brushes", Some(true));
    }
    ctx.request_repaint();
}

/// Window › Tool Presets: a click applies the preset's tool and options, and so does the right-click that opens its
/// menu. Current Tool Only lists the current tool's presets.
pub fn tool_presets_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    tool_presets::reconcile_selection(app);
    // A key that now stands for another preset gets a different one for a pass, so an open inline rename ends as for a
    // deleted row instead of renaming the row that took its place.
    let real = super::region_versions::real_pass(ui);
    let moved = if real { tool_presets::take_moved_rows(app) } else { Default::default() };
    let changes = tool_presets::rows_changes(app);
    let only = current_tool_only(app);
    let mut presets = tool_presets::listed(app);
    for (key, _) in presets.iter_mut().filter(|(key, _)| moved.contains(key)) {
        *key = tool_presets::moved_row_key(key);
    }
    // The row the right-click menu is open on, as the list was then. A new right-click starts anew.
    let kept = app.ui.presets_ui.tool_row_menu.take().filter(|_| !ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary)));
    // While a menu is open the rows are asked for in every pass, which tells when it has closed.
    let menu_open = kept.is_some();
    let menu = std::cell::RefCell::new(kept);
    let menu_seen = std::cell::Cell::new(!real || !moved.is_empty());
    let source = PresetSource::new(presets.as_slice(), PresetFns::new(tool_preset_rows));
    // The footer's closure is `Fn`, so the check box's value goes through a cell.
    let flag = std::cell::Cell::new(only);
    let leading = |ui: &mut egui::Ui| {
        let mut on = flag.get();
        Checkbox::new(Bind::bound(&mut on)).label(tl!("Current Tool Only")).show(ui);
        flag.set(on);
    };
    let zone = canvas_zone(app);
    let style = tool_presets_list_style(app);
    let list_style = tool_presets_rows_style(style, &Env::of(ui));
    let mut version = DefaultHasher::new();
    presets.hash(&mut version);
    let look = Look {
        list: true,
        flat: true,
        empty: Some(if only { tl!("No tool presets are defined for the current tool.") } else { tl!("No tool presets.") }),
        leading: Some(Box::new(leading)),
        list_style: Some(list_style),
        list_columns: Some(tool_presets_columns(style, &Env::of(ui))),
        row_items: Some(Box::new(|key: &PresetKey| {
            if let PresetKey::Item(name) = key {
                menu_seen.set(true);
                tool_presets::observe_menu(&mut menu.borrow_mut(), name, changes);
            }
            tool_preset_row_items(&presets, key)
        })),
        row_menu: PresetRowMenu::Host,
        host_version: (!menu_open).then(|| version.finish()),
        // A right-click below the rows opens nothing, as in the reference application (#19815).
        row_menu_needs_row: true,
        ..Look::default()
    };
    let panel = ui.max_rect();
    let (mut events, keys) = show(&mut app.ui.presets_ui, zone, ui, TOOL_PRESETS, &source, look);
    let menu = menu.into_inner().filter(|_| menu_seen.get());
    if !moved.is_empty() {
        // What the user picked was aimed at the rows before the change.
        events.retain(|event| matches!(event, PresetEvent::Footer(PresetFooterEvent::New)));
        ui.ctx().request_repaint();
    }
    let picked = events.iter().find_map(|event| match event {
        PresetEvent::Menu { target: PresetKey::Item(name), .. } => Some(name),
        _ => None,
    });
    let stale = picked.is_some_and(|name| menu.as_ref().is_none_or(|(target, then)| target != name || *then != changes));
    app.ui.presets_ui.tool_row_menu = menu.filter(|_| picked.is_none());
    if stale {
        events.retain(|event| !matches!(event, PresetEvent::Menu { .. }));
        report_stale_tool_preset(app);
    }
    keys_to_canvas_after_click(ui, panel);
    remember_current_tool_only(app, flag.get());
    apply(app, ui.ctx(), TOOL_PRESETS, &[], &keys, events);
}

/// A click in the Tool Presets panel, whose body is `panel`, leaves the keys with the canvas (#31171): once the pointer is
/// up, the list gives up the key focus the press gave it, so Space, Enter, Delete and Escape reach the tool. The same
/// goes for the focus that comes back to the list from a row menu or a rename. A list reached with Tab
/// ([`TabAfterClick`]) or by assistive technology keeps the focus and its keys.
fn keys_to_canvas_after_click(ui: &egui::Ui, panel: Rect) {
    if !super::region_versions::real_pass(ui) {
        return;
    }
    let ctx = ui.ctx();
    let clicked_id = tool_presets_clicked();
    let (pressed, down, by_access) = ctx.input(|i| {
        let pressed = i.pointer.any_pressed() && i.pointer.press_origin().is_some_and(|at| panel.contains(at));
        let by_access =
            i.events.iter().any(|event| matches!(event, egui::Event::AccessKitActionRequest(request) if request.action == egui::accesskit::Action::Focus));
        (pressed, i.pointer.any_down(), by_access)
    });
    let was_clicked: bool = ctx.data(|d| d.get_temp(clicked_id)).unwrap_or(false);
    let clicked = pressed || (was_clicked && !by_access);
    if clicked != was_clicked {
        ctx.data_mut(|d| d.insert_temp(clicked_id, clicked));
    }
    let list = PresetBrowser::<PresetKey>::list_id(browser_id(TOOL_PRESETS));
    let on_list = focus::focused_rec(ctx).is_some_and(|rec| rec.stop.id == list || rec.stop.root == list);
    if clicked && on_list && !down {
        focus::release_keyboard(ctx);
    }
}

/// Whether a click in the Tool Presets panel was the last thing to move the key focus there.
fn tool_presets_clicked() -> egui::Id {
    egui::Id::unique("photocraft.tool-presets.clicked")
}

/// Ends the effect of a click in the Tool Presets panel at the next Tab, in any window, so a list Tab reaches keeps the
/// keys. The runtime takes Tab out of the pass's input, so this must be added ahead of its plugin
/// (`app::framework::install`).
pub(crate) struct TabAfterClick;

impl egui::Plugin for TabAfterClick {
    fn debug_name(&self) -> &'static str {
        "photocraft.tab_after_click"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if input.events.iter().any(|event| matches!(event, egui::Event::Key { key: egui::Key::Tab, pressed: true, .. })) {
            ctx.data_mut(|d| d.remove::<bool>(tool_presets_clicked()));
        }
    }
}

/// The Tool Presets rows: each preset, as (name, tool name), with its tool's icon. The options bar's tool preset picker
/// and the Preset Manager show the same rows.
pub(crate) fn tool_preset_rows(presets: &&[(String, String)], _: &Env) -> Vec<PresetRow<PresetKey>> {
    presets
        .iter()
        .map(|(name, tool)| {
            let kind = Tool::from_name(tool);
            let icon = kind.map_or_else(|| IconId::new("settings"), crate::icons::tool_icon);
            let mut key = DefaultHasher::new();
            icon.hash(&mut key);
            let face = FacePaint::new(key.finish(), move |cx, rect| {
                cx.with_draw(|draw| draw.icon(rect.shrink(rect.height() * 0.18), &IconSpec::svg(icon.clone())));
            });
            // The preset browser draws list thumbnails from their preview face.
            let display = tool_presets::row_parts(name).0;
            let row = PresetRow::item(PresetKey::Item(name.clone()), display.clone(), 0).preview_face(ThumbAspect::SQUARE, face);
            match kind {
                Some(tool) => row.accessible_name(if display.is_empty() {
                    tl!(tool.label()).to_string()
                } else {
                    crate::i18n::fmt(tl!("{preset}, {tool}"), &[("preset", &display), ("tool", tl!(tool.label()))])
                }),
                None if display.is_empty() => row.accessible_name(tool.clone()),
                None => row,
            }
            .tooltip(display)
        })
        .collect()
}

struct PendingToolPresetDelete(String, Value);

fn ask_to_delete_tool_preset(app: &mut PhotocraftApp, name: &str) {
    let Some(index) = tool_presets::row_index(app, name) else { return };
    let preset = &app.session.presets().tool_presets[index];
    let question = crate::i18n::fmt(tl!("Delete the tool preset \"{name}\"?"), &[("name", &preset.name)]);
    let prompt = StandardPrompt::custom(question)
        .title(tl!("Delete Tool Preset").to_owned())
        .icon(craft::behavior::IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(PendingToolPresetDelete(name.to_owned(), tool_presets::dialog_snapshot(app)));
    // One question at a time: with another one open, say why nothing happened rather than drop the request.
    if crate::dialogs::alerts::open_prompt(app, prompt).is_err() {
        crate::dialogs::alerts::report_error(app, tl!("Answer the open question first, then delete the tool preset again."));
    }
}

/// Handles the hosted prompt even if the Tool Presets panel is no longer being drawn.
pub(crate) fn answer_tool_preset_delete(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(PendingToolPresetDelete(key, preset)) = answer.take_tag::<PendingToolPresetDelete>() else { return false };
    if answer.choice == PromptChoice::Proceed {
        if !tool_presets::dialog_matches(app, &preset) {
            crate::dialogs::alerts::report_error(app, tl!("The tool preset changed. Select it again to delete it."));
        } else if run(app, "tool.presets.edit", merged(json!({"action": "delete"}), tool_presets::row_params(&key))).is_some()
            // A row menu can delete another preset than the selected one, whose highlight stays.
            && app.ui.presets_ui.selected.get(TOOL_PRESETS.id) == Some(&key)
        {
            app.ui.presets_ui.selected.remove(TOOL_PRESETS.id);
        }
    }
    true
}

/// The Tool Presets list's cell width over the height of its own rows under `style`: the cells are as wide as the
/// reference application measures them (#19844: 175, 191 and 245 pt for Text Only, Small List and Large List), and the
/// list flows a cell as wide as its row height times this ratio (a text row for Text Only, a control row otherwise). Once the list is as wide as two cells, its rows keep the
/// cell width and fill a column as tall as the list shows before the next one to the right; a narrower list keeps one
/// column across its width.
fn tool_presets_columns(style: ToolPresetsListStyle, env: &Env) -> f32 {
    let size = &env.tokens.size;
    let (cell, row) = match style {
        ToolPresetsListStyle::TextOnly => (175.0, size.row.text),
        ToolPresetsListStyle::SmallList => (191.0, size.row.item),
        // The list lays every row out a control row high; the thumbnail sits inside it.
        ToolPresetsListStyle::LargeList => (245.0, size.row.item),
    };
    cell / row.max(1.0)
}

/// How the Tool Presets list shows its rows under `style`: names alone, or the tool icon in rows a picked row's height
/// (Small List) or a small fitted thumbnail with a tight gap above and below (Large List) high, from the theme's sizes.
fn tool_presets_rows_style(style: ToolPresetsListStyle, env: &Env) -> PresetListStyle {
    let size = &env.tokens.size;
    let points = |length: f32| length.round().clamp(0.0, f32::from(u16::MAX)) as u16;
    match style {
        ToolPresetsListStyle::TextOnly => PresetListStyle::TextOnly,
        ToolPresetsListStyle::SmallList => PresetListStyle::ThumbnailRows(points(size.row.item)),
        ToolPresetsListStyle::LargeList => PresetListStyle::ThumbnailRows(points(size.thumb.fit.sm + 2.0 * env.tokens.space.gap.tight)),
    }
}

/// The Tool Presets panel's own menu rows; the dock adds Close and the group rows after them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::CommandSet, MemoProps)]
#[command(prefix = "toolPresetsPanel")]
pub(crate) enum ToolPresetsCommand {
    /// Store the current tool's options as a new preset, as the footer's New button does.
    #[command(label = "New Tool Preset…")]
    New,
    /// Rename the selected preset in the Tool Preset Name dialog.
    #[command(label = "Rename Tool Preset…")]
    Rename,
    /// Delete the selected preset, after the confirmation.
    #[command(label = "Delete Tool Preset")]
    Delete,
    /// Sort the list by tool, then by name, and keep later presets in sorted place while on (#17819).
    #[command(label = "Sort by Tool")]
    SortByTool,
    /// List every tool's presets: Current Tool Only off.
    #[command(label = "Show All Tool Presets", kind = "radio", group = "toolPresetsPanel.shown")]
    ShowAll,
    /// List the current tool's presets: Current Tool Only on.
    #[command(label = "Show Current Tool Presets", kind = "radio", group = "toolPresetsPanel.shown")]
    ShowCurrent,
    /// Names alone.
    #[command(label = "Text Only", kind = "radio", group = "toolPresetsPanel.view")]
    TextOnly,
    /// A small tool icon beside each name.
    #[command(label = "Small List", kind = "radio", group = "toolPresetsPanel.view")]
    SmallList,
    /// A larger tool icon in taller rows.
    #[command(label = "Large List", kind = "radio", group = "toolPresetsPanel.view")]
    LargeList,
    /// Reset the current tool's options (`tool.reset`).
    #[command(label = "Reset Tool")]
    ResetTool,
    /// Reset every tool's options after asking (`tool.resetAll`).
    #[command(label = "Reset All Tools")]
    ResetAllTools,
    /// Open the Preset Manager.
    #[command(label = "Preset Manager…")]
    PresetManager,
    /// Ask to replace the list with the default presets, or append them (#17820).
    #[command(label = "Reset Tool Presets…")]
    ResetPresets,
    /// Append the tool presets of a chosen file.
    #[command(label = "Load Tool Presets…")]
    LoadPresets,
    /// Save every tool preset to a file, which the menu then lists.
    #[command(label = "Save Tool Presets…")]
    SavePresets,
    /// Ask to save the list, then put a chosen file's tool presets in its place.
    #[command(label = "Replace Tool Presets…")]
    ReplacePresets,
    /// Make a brush preset of the selected tool preset, enabled for a preset of a brush tool.
    #[command(label = "Convert to Brush Preset")]
    ConvertOne,
    /// Ask, then make brush presets of the tool presets that can become one (#19840); enabled even when none can.
    #[command(label = "Convert All to Brush Presets…")]
    ConvertAll,
    /// Ask to replace the list with the bundled print-size set, or append it.
    #[command(label = "Print Size Presets")]
    PrintSizeSet,
    /// Ask to replace the list with the bundled type set, or append it.
    #[command(label = "Type Size Presets")]
    TypeSet,
    /// Ask to replace the list with a saved set, or append it; its row carries the set's `path`.
    #[command(label = "Saved Tool Preset Set")]
    SavedSet,
}

/// The selected tool preset when the panel lists it: Rename and Delete act on it alone, so a preset that Current Tool
/// Only hides is never renamed or deleted unseen.
fn visible_tool_preset(app: &PhotocraftApp) -> Option<String> {
    if !tool_presets::selection_is_current(app) {
        return None;
    }
    let selected = app.ui.presets_ui.selected.get(TOOL_PRESETS.id)?;
    tool_presets::listed(app).iter().any(|(name, _)| name == selected).then(|| selected.clone())
}

/// The Tool Presets panel menu's rows, in the reference application's order; the saved sets come last, by name, each
/// under its file name.
pub(crate) fn tool_presets_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    let mut rows = tool_presets_fixed_rows();
    let saved = tool_preset_sets::listed(app);
    if !saved.is_empty() {
        rows.push(PanelRow::Separator);
    }
    for (name, path) in saved.iter() {
        let mut command = CommandRef::from(ToolPresetsCommand::SavedSet);
        command.params = json!({"path": path});
        rows.push(PanelRow::Labelled(name.clone().into(), command));
    }
    rows
}

/// The rows of [`tool_presets_rows`] that are there whatever sets the user saved.
pub(crate) fn tool_presets_fixed_rows() -> Vec<PanelRow> {
    use ToolPresetsCommand as C;
    let groups: [&[ToolPresetsCommand]; 9] = [
        &[C::New],
        &[C::Rename, C::Delete],
        &[C::SortByTool, C::ShowAll, C::ShowCurrent],
        &[C::TextOnly, C::SmallList, C::LargeList],
        &[C::ResetTool, C::ResetAllTools],
        &[C::PresetManager],
        &[C::ResetPresets, C::LoadPresets, C::SavePresets, C::ReplacePresets],
        &[C::ConvertOne, C::ConvertAll],
        &[C::PrintSizeSet, C::TypeSet],
    ];
    let mut rows = Vec::new();
    for (at, group) in groups.iter().enumerate() {
        if at > 0 {
            rows.push(PanelRow::Separator);
        }
        rows.extend(group.iter().map(|&command| PanelRow::Command(CommandRef::from(command))));
    }
    rows
}

/// The Tool Presets panel menu's rows as menu entries, with the panel menu's titles and enabled and checked rules and
/// no shortcuts: the options bar's tool preset picker shows them in its gear menu (#16797). The dock's Close rows and
/// the saved sets, which a picker entry cannot name, are not among them.
pub(crate) fn tool_presets_menu_entries(app: &PhotocraftApp) -> Vec<Entry<ToolPresetsCommand>> {
    let states = ToolPresetsMenuFacts::of(app).states();
    tool_presets_fixed_rows()
        .into_iter()
        .filter_map(|row| match row {
            PanelRow::Command(command) => {
                let value = ToolPresetsCommand::from_ref(&command)?;
                let state = states.iter().find(|(listed, _)| *listed == command).map(|(_, state)| state.clone()).unwrap_or_default();
                let entry = Entry::new(value, tool_presets_title(value).to_owned()).enabled(state.is_enabled());
                Some(match state.is_checked() {
                    Some(on) => entry.checked(on),
                    None => entry,
                })
            }
            PanelRow::Separator => Some(Entry::separator()),
            _ => None,
        })
        .collect()
}

/// What the Tool Presets menu's states read: whether a listed preset is selected, Sort by Tool, Current Tool Only and the
/// list style.
#[derive(MemoProps)]
struct ToolPresetsMenuFacts {
    selected: bool,
    /// The selected listed preset belongs to a tool that converts to a brush preset.
    convertible: bool,
    sorted: bool,
    current_tool_only: bool,
    style: ToolPresetsListStyle,
    /// The interface language: the states carry translated titles.
    lang: String,
}

impl ToolPresetsMenuFacts {
    fn of(app: &PhotocraftApp) -> Self {
        ToolPresetsMenuFacts {
            selected: visible_tool_preset(app).is_some(),
            convertible: visible_tool_preset(app)
                .and_then(|name| tool_presets::listed(app).into_iter().find(|(preset, _)| *preset == name))
                .is_some_and(|(_, tool)| photocraft_engine::presets::tools::converts_to_brush_preset(&tool)),
            sorted: app.session.presets().tool_presets_sorted,
            current_tool_only: current_tool_only(app),
            style: tool_presets_list_style(app),
            lang: crate::i18n::current().code().to_owned(),
        }
    }

    /// The state of each command: Rename and Delete need a listed selected preset; Sort by Tool is checked while on; the
    /// radio pairs mark the filter and the list style.
    fn states(&self) -> Vec<(CommandRef, CommandState)> {
        use ToolPresetsCommand as C;
        let checked = |on: bool| CommandState::new().checked(on);
        vec![
            (C::Rename.into(), CommandState::new().enabled(self.selected)),
            (C::Delete.into(), CommandState::new().enabled(self.selected)),
            (C::ConvertOne.into(), CommandState::new().enabled(self.convertible)),
            (C::SortByTool.into(), checked(self.sorted)),
            (C::ShowAll.into(), checked(!self.current_tool_only)),
            (C::ShowCurrent.into(), checked(self.current_tool_only)),
            (C::TextOnly.into(), checked(self.style == ToolPresetsListStyle::TextOnly)),
            (C::SmallList.into(), checked(self.style == ToolPresetsListStyle::SmallList)),
            (C::LargeList.into(), checked(self.style == ToolPresetsListStyle::LargeList)),
        ]
    }
}

/// The state of each command the Tool Presets menu offers, derived from [`ToolPresetsMenuFacts`].
/// Every state carries its row's translated title, so the cache is keyed by the language too and a language switch
/// refreshes the menu. A saved set's row needs no state (it is always enabled and carries its own label), so these states,
/// which every frame asks for, never read the folder.
pub(crate) fn tool_presets_source_states(app: &PhotocraftApp, name: &'static str) -> Arc<crate::app::framework::SourceStates> {
    let facts = ToolPresetsMenuFacts::of(app);
    crate::app::framework::derived_states(app, name, &facts, || {
        let mut states = facts.states();
        for command in tool_presets_fixed_rows().into_iter().filter_map(|row| match row {
            PanelRow::Command(command) => Some(command),
            _ => None,
        }) {
            if !states.iter().any(|(listed, _)| *listed == command) {
                states.push((command, CommandState::new()));
            }
        }
        states
            .into_iter()
            .map(|(command, state)| {
                let title = ToolPresetsCommand::from_ref(&command).map(tool_presets_title);
                (
                    command,
                    match title {
                        Some(title) => state.title(title),
                        None => state,
                    },
                )
            })
            .collect()
    })
}

/// The translated title of a Tool Presets menu row.
fn tool_presets_title(command: ToolPresetsCommand) -> &'static str {
    use ToolPresetsCommand as C;
    match command {
        C::New => tl!("New Tool Preset…"),
        C::Rename => tl!("Rename Tool Preset…"),
        C::Delete => tl!("Delete Tool Preset"),
        C::SortByTool => tl!("Sort by Tool"),
        C::ShowAll => tl!("Show All Tool Presets"),
        C::ShowCurrent => tl!("Show Current Tool Presets"),
        C::TextOnly => tl!("Text Only"),
        C::SmallList => tl!("Small List"),
        C::LargeList => tl!("Large List"),
        C::ResetTool => tl!("Reset Tool"),
        C::ResetAllTools => tl!("Reset All Tools"),
        C::PresetManager => tl!("Preset Manager…"),
        C::ResetPresets => tl!("Reset Tool Presets…"),
        C::LoadPresets => tl!("Load Tool Presets…"),
        C::SavePresets => tl!("Save Tool Presets…"),
        C::ReplacePresets => tl!("Replace Tool Presets…"),
        C::ConvertOne => tl!("Convert to Brush Preset"),
        C::ConvertAll => tl!("Convert All to Brush Presets…"),
        C::PrintSizeSet => tool_preset_sets::bundled_label(photocraft_engine::presets::tools::PRINT_SIZE_SET),
        C::TypeSet => tool_preset_sets::bundled_label(photocraft_engine::presets::tools::TYPE_SET),
        C::SavedSet => tl!("Saved Tool Preset Set"),
    }
}

/// Runs a Tool Presets menu command; `false` when `cmd` is not one of its commands.
pub(crate) fn tool_presets_run(app: &mut PhotocraftApp, ctx: &egui::Context, cmd: &CommandRef) -> bool {
    let Some(command) = ToolPresetsCommand::from_ref(cmd) else { return false };
    let menu_command = |app: &mut PhotocraftApp, id: &str| {
        if let Err(error) = crate::menus::invoke(app, ctx, id, json!({})) {
            crate::dialogs::alerts::report_error(app, error);
        }
    };
    match command {
        ToolPresetsCommand::New => apply(app, ctx, TOOL_PRESETS, &[], &[], vec![PresetEvent::Footer(PresetFooterEvent::New)]),
        ToolPresetsCommand::Rename => {
            if let Some(name) = visible_tool_preset(app) {
                open_tool_preset_name(app, &name);
            }
        }
        ToolPresetsCommand::Delete if visible_tool_preset(app).is_some() => {
            apply(app, ctx, TOOL_PRESETS, &[], &[], vec![PresetEvent::Footer(PresetFooterEvent::Delete)]);
        }
        ToolPresetsCommand::Delete => {
            app.ui.status = tl!("Select a tool preset shown in the list first.").to_owned();
            app.ui.status_error = true;
        }
        ToolPresetsCommand::SortByTool => {
            // Turning it on sorts the list and clears the selection (#17819); turning it off keeps the order and the
            // selection.
            let was_sorted = app.session.presets().tool_presets_sorted;
            if run(app, "tool.presets.sortByTool", json!({})).is_some() && !was_sorted {
                app.ui.presets_ui.selected.remove(TOOL_PRESETS.id);
            }
        }
        ToolPresetsCommand::ShowAll => remember_current_tool_only(app, false),
        ToolPresetsCommand::ShowCurrent => remember_current_tool_only(app, true),
        ToolPresetsCommand::TextOnly => remember_tool_presets_list_style(app, ToolPresetsListStyle::TextOnly),
        ToolPresetsCommand::SmallList => remember_tool_presets_list_style(app, ToolPresetsListStyle::SmallList),
        ToolPresetsCommand::LargeList => remember_tool_presets_list_style(app, ToolPresetsListStyle::LargeList),
        ToolPresetsCommand::ResetTool => menu_command(app, crate::tools::tool_reset::RESET),
        ToolPresetsCommand::ResetAllTools => menu_command(app, crate::tools::tool_reset::RESET_ALL),
        ToolPresetsCommand::PresetManager => match crate::menus::invoke(app, ctx, "edit.presets.presetManager", json!({})) {
            Ok(_) => crate::prefs_ui::presets::show_tools(app, ctx),
            Err(error) => crate::dialogs::alerts::report_error(app, error),
        },
        ToolPresetsCommand::ResetPresets => tool_preset_sets::ask_replace(app, tool_preset_sets::Source::Defaults),
        ToolPresetsCommand::LoadPresets => tool_preset_sets::load(app, "append"),
        ToolPresetsCommand::SavePresets => tool_preset_sets::save(app, None),
        ToolPresetsCommand::ReplacePresets => tool_preset_sets::ask_save(app, tool_preset_sets::Then::LoadInstead),
        ToolPresetsCommand::ConvertOne => {
            // The picker stays as it is; the panel menu reveals the new brush preset, as its row menu does.
            if let Some(name) = visible_tool_preset(app)
                && run(app, "tool.presets.convert", tool_presets::row_params(&name)).is_some()
                && !app.ui.tool_preset_picker
            {
                let _ = crate::panels::panel_docking::show_panel(app, "brushes", Some(true));
            }
        }
        ToolPresetsCommand::ConvertAll => {
            crate::dialogs::convert_tool_presets_dialog::open(app);
        }
        ToolPresetsCommand::PrintSizeSet => {
            tool_preset_sets::ask_replace(app, tool_preset_sets::Source::Bundled(photocraft_engine::presets::tools::PRINT_SIZE_SET));
        }
        ToolPresetsCommand::TypeSet => tool_preset_sets::ask_replace(app, tool_preset_sets::Source::Bundled(photocraft_engine::presets::tools::TYPE_SET)),
        ToolPresetsCommand::SavedSet => match cmd.params.get("path").and_then(Value::as_str) {
            Some(path) => tool_preset_sets::ask_replace(app, tool_preset_sets::Source::Saved(path.to_owned())),
            None => crate::dialogs::alerts::report_error(app, tl!("Choose a saved tool preset set from the Tool Presets panel menu.")),
        },
    }
    ctx.request_repaint();
    true
}

/// The key of the Tool Preset Name dialog.
const TOOL_PRESET_NAME: &str = "toolPresets.name";

/// The Tool Preset Name dialog's result handler.
pub(crate) const TOOL_PRESET_NAME_FAMILY: crate::dialogs::params::ParamFamily = crate::dialogs::params::ParamFamily {
    check: Some(check_tool_preset_name),
    ..crate::dialogs::params::ParamFamily::new(|key| key == TOOL_PRESET_NAME, run_tool_preset_name)
};

/// Rename Tool Preset…: the Tool Preset Name dialog over the preset `name`, its name selected.
fn open_tool_preset_name(app: &mut PhotocraftApp, name: &str) {
    use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind};
    let Some(index) = tool_presets::row_index(app, name) else { return };
    let current = app.session.presets().tool_presets[index].name.clone();
    let snapshot = tool_presets::dialog_snapshot(app);
    crate::dialogs::params::open_param_unsaved(
        app,
        TOOL_PRESET_NAME,
        DialogFields::new(),
        json!({"key": name, "snapshot": snapshot}),
        move |fields: &mut DialogFields| {
            let rows = vec![Param::new("name", tl!("Name:"), ParamKind::text(current.clone())).select_on_focus()];
            ParamDialog::command(TOOL_PRESET_NAME, tl!("Tool Preset Name"), rows).values(Bind::bound(fields))
        },
    );
}

/// Tags the alert an empty Tool Preset Name opens.
struct ToolPresetNameAlert;

/// The message of the alert an empty Tool Preset Name opens.
const TOOL_PRESET_NAME_ALERT: &str = "You must specify a name for the tool preset.";

/// Keeps the dialog open on an empty or blank name, and says why in an alert.
fn check_tool_preset_name(app: &mut PhotocraftApp, result: &craft::ui::patterns::form_dialogs::ParamResult) -> Result<(), craft::ui::runtime::env::Label> {
    if result.fields.text("name").is_some_and(|name| !name.trim().is_empty()) {
        return Ok(());
    }
    let message = tl!(TOOL_PRESET_NAME_ALERT).to_owned();
    let alert = StandardPrompt::custom(message.clone())
        .title(tl!("PhotoCraft").to_owned())
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .tag(ToolPresetNameAlert);
    // One alert at a time: an OK pressed again while it is up opens no second one.
    let _ = crate::dialogs::alerts::open_prompt(app, alert);
    Err(craft::ui::runtime::env::Label::from(message))
}

/// Takes the answer of the empty-name alert, which only closes it.
pub(crate) fn answer_tool_preset_name_alert(_app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    answer.take_tag::<ToolPresetNameAlert>().is_some()
}

/// OK: renames the preset the dialog opened on (the engine cuts a long name), and the selection follows it.
fn run_tool_preset_name(app: &mut PhotocraftApp, _ctx: &egui::Context, result: craft::ui::patterns::form_dialogs::ParamResult) {
    let captured = crate::dialogs::params::captured(app, TOOL_PRESET_NAME);
    let Some(preset) = captured["key"].as_str().map(str::to_owned) else { return };
    if !captured.get("snapshot").is_some_and(|snapshot| tool_presets::dialog_matches(app, snapshot)) {
        crate::dialogs::alerts::report_error(app, tl!("The tool preset changed. Select it again to rename it."));
        return;
    }
    let name = result.fields.text("name").unwrap_or_default().to_owned();
    let Some(reply) = run(app, "tool.presets.edit", merged(json!({"action": "rename", "name": name}), tool_presets::row_params(&preset))) else { return };
    if let Some(renamed) = reply["name"].as_str()
        && app.ui.presets_ui.selected.get(TOOL_PRESETS.id) == Some(&preset)
    {
        tool_presets::remember_selection(app, &tool_presets::renamed_row_key(&preset, renamed));
    }
}

// ------------------------------------------------------------------ events

/// What an event does: an engine command, a change of the panel's folder order (app UI state, no command), or a
/// switch of the app's tool.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Act {
    Run(String, Value),
    MoveFolder {
        from: String,
        before: Option<String>,
    },
    /// Picking a shape switches to the Custom Shape tool.
    CustomShapeTool,
    /// Apply the tool preset of this name.
    ToolPreset(String),
    ConfirmToolPresetDelete(String),
    /// Open the rename of the preset of this name.
    Rename(String),
    /// The Tool Presets New button: the name dialog, after the Brush tool's brush preset question.
    NewToolPreset,
}

/// A subgroup item's row key split apart: `(preset name, subgroup name, top group name)`. An unqualified key
/// (every other panel, and top-level presets) comes back whole with `None`s.
fn item_key_parts(key: &str) -> (String, Option<String>, Option<String>) {
    let parts: Vec<&str> = key.split(SUBGROUP_SEP).collect();
    if parts.len() >= 3 {
        (parts[parts.len() - 1].to_string(), Some(parts[parts.len() - 2].to_string()), Some(parts[0].to_string()))
    } else {
        (key.to_string(), None, None)
    }
}

/// Escape gradient row components before joining them with the row separator.
fn gradient_component(name: &str) -> String {
    name.replace('\u{1e}', "\u{1e}e").replace(SUBGROUP_SEP, "\u{1e}s")
}

fn gradient_decode(part: &str) -> String {
    part.replace("\u{1e}s", "\u{1f}").replace("\u{1e}e", "\u{1e}")
}

/// A gradient row key split apart: `(preset name, subgroup name, top group name)`. A top-level preset's key is
/// `Group<sep>Preset` (its group is part of it, as two groups can hold presets of one name: the default library
/// appended twice), a subgroup preset's `Group<sep>Subgroup<sep>Preset`; a bare key (no group) comes back whole.
fn gradient_parts(key: &str) -> (String, Option<String>, Option<String>) {
    let parts: Vec<&str> = key.split(SUBGROUP_SEP).collect();
    if let [parent, name] = parts.as_slice() {
        return (gradient_decode(name), None, Some(gradient_decode(parent)));
    }
    let (name, subgroup, parent) = item_key_parts(key);
    (gradient_decode(&name), subgroup.as_deref().map(gradient_decode), parent.as_deref().map(gradient_decode))
}

/// Whether the gradient row key names a preset of a subgroup (a Legacy Gradients folder) rather than of a top group.
fn gradient_in_subgroup(key: &str) -> bool {
    key.split(SUBGROUP_SEP).count() >= 3
}

/// The row key of the preset `name` of the top group `group`.
pub(crate) fn gradient_item_key(group: &str, name: &str) -> String {
    format!("{}{SUBGROUP_SEP}{}", gradient_component(group), gradient_component(name))
}

/// The exact row path: `[group, name]` for a top-level preset (the group tells equal names in two groups apart),
/// `[group, subgroup, name]` for a subgroup's, and `[name]` for a bare key.
pub(crate) fn gradient_path(key: &str) -> Value {
    let (name, subgroup, parent) = gradient_parts(key);
    match (parent, subgroup) {
        (Some(parent), Some(subgroup)) => json!([parent, subgroup, name]),
        (Some(parent), None) => json!([parent, name]),
        _ => json!([name]),
    }
}

fn gradient_ref(mut params: Value, key: &str) -> Value {
    let (preset, subgroup, _) = gradient_parts(key);
    params["preset"] = json!(preset);
    params["presetPath"] = gradient_path(key);
    with_qualifier(params, subgroup, None)
}

/// The gradient preset a picker row key names: a top group's preset by its key `Group<sep>Preset`, or a subgroup's preset
/// (a legacy gradient) by its qualified key `Parent<sep>Subgroup<sep>Preset` (#23542). A bare name is the first top-level
/// preset of that name.
pub(crate) fn gradient_of_key<'a>(
    groups: &'a [photocraft_engine::presets::Group<photocraft_engine::presets::gradients::GradientPreset>],
    key: &str,
) -> Option<&'a photocraft_engine::presets::gradients::GradientPreset> {
    match gradient_parts(key) {
        (name, Some(subgroup), Some(parent)) => groups
            .iter()
            .filter(|group| group.name == parent)
            .flat_map(|group| &group.subgroups)
            .filter(|sub| sub.name == subgroup)
            .flat_map(|sub| &sub.items)
            .find(|preset| preset.name == name),
        (name, None, Some(parent)) => groups.iter().filter(|group| group.name == parent).flat_map(|group| &group.items).find(|preset| preset.name == name),
        (name, ..) => groups.iter().flat_map(|group| &group.items).find(|preset| preset.name == name),
    }
}

/// A subgroup folder's row key split apart: `(subgroup name, top group name)`.
fn group_key_parts(key: &str) -> (String, Option<String>) {
    let parts: Vec<&str> = key.split(SUBGROUP_SEP).collect();
    if parts.len() >= 2 { (parts[parts.len() - 1].to_string(), Some(parts[0].to_string())) } else { (key.to_string(), None) }
}

/// `params` with `"group"` set when the row key named a subgroup (the engine's lookup qualifier).
fn with_qualifier(mut params: Value, group: Option<String>, parent: Option<String>) -> Value {
    if let Some(group) = group {
        params["group"] = json!(group);
    }
    if let Some(parent) = parent {
        params["parent"] = json!(parent);
    }
    params
}

/// The command `panel` runs for `event`, `None` for the events the browser keeps (open state) or that change nothing.
/// `rows` is the browser's rows in display order, `selected` the panel's selected preset. Shared by every preset panel;
/// a panel's own Select, Activate and DropAt come first in `panel_act`.
pub(crate) fn act(panel: PresetPanel, event: &PresetEvent<PresetKey>, rows: &[PresetKey], selected: Option<&str>) -> Option<Act> {
    let edit = format!("{}.edit", panel.prefix);
    let run = |params: Value| Some(Act::Run(edit.clone(), params));
    let delete = |key: &str| {
        if panel.id == TOOL_PRESETS.id {
            Some(Act::ConfirmToolPresetDelete(key.to_owned()))
        } else {
            run(merged(json!({"action": "delete"}), item_ref(panel, key, true)))
        }
    };
    match event {
        PresetEvent::Rename { key: PresetKey::Item(key), text, .. } => {
            let mut params = merged(
                json!({"action": "rename", "name": text}),
                if panel.id == TOOL_PRESETS.id { tool_presets::row_params(key) } else { item_ref(panel, key, true) },
            );
            if panel.id == TOOL_PRESETS.id {
                params["allowEmptyName"] = json!(true);
            }
            run(params)
        }
        PresetEvent::Rename { key: PresetKey::Group(group), text, .. } => {
            let (name, parent) = panel_group_parts(panel, group);
            run(with_qualifier(json!({"action": "renameGroup", "group": name, "name": text}), None, parent))
        }
        PresetEvent::Delete(PresetKey::Item(key)) => delete(key),
        PresetEvent::Delete(PresetKey::Group(group)) => {
            let (name, parent) = panel_group_parts(panel, group);
            run(with_qualifier(json!({"action": "deleteGroup", "group": name}), None, parent))
        }
        PresetEvent::MoveTo { key: PresetKey::Item(key), group: PresetKey::Group(group), .. } => {
            let (to, parent) = panel_group_parts(panel, group);
            run(with_qualifier(merged(json!({"action": "move", "to": to}), item_ref(panel, key, false)), None, parent))
        }
        PresetEvent::Footer(PresetFooterEvent::NewGroup) => run(json!({"action": "newGroup", "name": "Group"})),
        PresetEvent::Footer(PresetFooterEvent::New) => {
            let mut params = (panel.new_params)();
            // A new pattern goes right after the selected one, in its folder (#31578).
            if panel.id == PATTERNS.id
                && let Some(key) = selected
                && let Some(map) = params.as_object_mut()
            {
                map.insert("after".into(), json!(key));
            }
            Some(Act::Run(format!("{}.new", panel.prefix), params))
        }
        PresetEvent::Footer(PresetFooterEvent::Delete) => selected.and_then(delete),
        PresetEvent::Reorder(edit) if matches!(edit.phase(), Some(craft::behavior::GesturePhase::Commit) | None) => {
            let mv = edit.value()?;
            // The Shapes panel selects several rows, and a drag carries them all. Its move runs for the one grabbed
            // row, whose landing place counts the rows without all of them, so a drag of several moves nothing.
            if panel.id == SHAPES.id && mv.keys.len() != 1 {
                return None;
            }
            // `to` counts the rows left once the moved ones, with a moved folder's presets, are taken out.
            let mut moving_folder = false;
            let remaining: Vec<&PresetKey> = rows
                .iter()
                .filter(|key| {
                    let moved = mv.keys.contains(key);
                    if matches!(key, PresetKey::Group(_)) {
                        moving_folder = moved;
                    }
                    !moved && !moving_folder
                })
                .collect();
            match &mv.key {
                PresetKey::Group(from) => {
                    // Subgroup folders have no place in the top-level folder order; their drags do nothing.
                    if from.contains(SUBGROUP_SEP) {
                        return None;
                    }
                    // The next top-level folder after the landing place, in the order without the moved one.
                    let before = remaining[mv.to.min(remaining.len())..].iter().find_map(|key| match key {
                        PresetKey::Group(name) if !name.contains(SUBGROUP_SEP) => Some(name.clone()),
                        PresetKey::Group(_) | PresetKey::Item(_) | PresetKey::GradientFolder(_) => None,
                    });
                    let (from, before) =
                        if panel.id == GRADIENTS.id { (gradient_decode(from), before.as_deref().map(gradient_decode)) } else { (from.clone(), before) };
                    Some(Act::MoveFolder { from, before })
                }
                PresetKey::Item(key) => {
                    let head = &remaining[..mv.to.min(remaining.len())];
                    let folder = head.iter().rposition(|key| matches!(key, PresetKey::Group(_)))?;
                    let PresetKey::Group(group) = head[folder] else { return None };
                    let index = if panel.id == GRADIENTS.id {
                        head[folder + 1..].iter().filter(|key| matches!(key, PresetKey::Item(_))).count()
                    } else {
                        head.len() - folder - 1
                    };
                    let (to, parent) = panel_group_parts(panel, group);
                    run(with_qualifier(merged(json!({"action": "move", "to": to, "index": index}), item_ref(panel, key, false)), None, parent))
                }
                PresetKey::GradientFolder(_) => None,
            }
        }
        _ => None,
    }
}

/// The document pixel under the drop at `at`, `None` outside the canvas, where a drop does nothing.
fn canvas_pixel(app: &PhotocraftApp, at: Pos2) -> Option<[i32; 2]> {
    let point = crate::canvas::document_display::doc_point_at(app, at)?;
    let (x, y) = (point.x.floor() as i32, point.y.floor() as i32);
    app.session.active()?.doc.bounds().contains(x, y).then_some([x, y])
}

/// `panel`'s own handling of the events that use a preset (and, for Tool Presets, of New): Patterns select and fill,
/// Styles apply, Gradients select, rename on a double click and apply on a drop, Shapes pick and place, Tool Presets
/// apply (a double click there renames, see `apply`).
fn panel_act(app: &PhotocraftApp, panel: PresetPanel, event: &PresetEvent<PresetKey>) -> Option<Act> {
    if panel.id == TOOL_PRESETS.id && matches!(event, PresetEvent::Footer(PresetFooterEvent::New)) {
        return Some(Act::NewToolPreset);
    }
    let (key, add, multi_mod, at) = match event {
        PresetEvent::Select { key: PresetKey::Item(key), mods, .. } => (key, mods.shift, mods.shift || mods.cmd || mods.ctrl, None),
        PresetEvent::Activate { key: PresetKey::Item(key), mods, .. } => (key, mods.shift, mods.shift || mods.cmd || mods.ctrl, None),
        PresetEvent::DropAt { key: PresetKey::Item(key), at, .. } => (key, false, false, Some(*at)),
        _ => return None,
    };
    let select = matches!(event, PresetEvent::Select { .. });
    Some(match panel.id {
        "patterns" if select => Act::Run("pattern.presets.select".into(), json!({"pattern": key})),
        // A double click's first click has selected the pattern; the second opens its rename, adding no fill layer.
        "patterns" if at.is_none() => Act::Rename(key.clone()),
        "patterns" => {
            let mut params = json!({"pattern": key});
            if let Some(at) = at {
                params["at"] = json!(canvas_pixel(app, at)?);
            }
            Act::Run("pattern.presets.apply".into(), params)
        }
        "gradients" if select => Act::Run("gradient.presets.select".into(), gradient_ref(json!({}), key)),
        // A double click's first click has selected the gradient; the second opens its rename (#17724).
        "gradients" if at.is_none() => Act::Rename(key.clone()),
        "gradients" => Act::Run("gradient.presets.apply".into(), gradient_ref(json!({"at": canvas_pixel(app, at?)?}), key)),
        // Shift or Ctrl/Cmd changes the Shapes selection only: a click, and the second click of a double click or Enter,
        // pick and place nothing.
        "shapes" if multi_mod => return None,
        "shapes" if select => Act::CustomShapeTool,
        "shapes" => {
            if let Some(pos) = at {
                let doc = &app.session.active()?.doc;
                if doc.mode == photocraft_color::ColorMode::Indexed {
                    return None;
                }
                // Before the first canvas pass there is no transform. Keep the default placement then.
                if !doc.has_artboards()
                    && let Some(view) = crate::canvas::document_display::active_view(app)
                {
                    let point = view.to_doc(pos);
                    if !canvas_drop_rect(app).contains(pos) || !doc.bounds().contains(point.x.floor() as i32, point.y.floor() as i32) {
                        // A pasteboard drop still picks the shape for the tool.
                        return Some(Act::CustomShapeTool);
                    }
                }
            }
            Act::Run("shape.presets.place".into(), shape_place(app, key, at))
        }
        "toolPresets" if at.is_some() => return None,
        "toolPresets" => Act::ToolPreset(key.clone()),
        // A drop styles the active layer; a click the selected layers, Shift adding the effects.
        _ if at.is_some() => Act::Run("style.presets.apply".into(), json!({"preset": key})),
        _ => Act::Run("style.presets.apply".into(), json!({"preset": key, "add": add})),
    })
}

/// Translate the displayed offset within a gradient folder to the library's index after removing the moved item.
fn gradient_move_params(
    library: &[photocraft_engine::presets::Group<photocraft_engine::presets::gradients::GradientPreset>],
    mv: &ReorderMove<PresetKey>,
    rows: &[PresetKey],
) -> Option<Value> {
    let PresetKey::Item(name) = &mv.key else { return None };
    if mv.keys.len() != 1 {
        return None;
    }
    let (raw_name, _, source) = gradient_parts(name);
    let (from, preset) = library
        .iter()
        .filter(|group| source.as_deref().is_none_or(|source| group.name == source))
        .find_map(|group| group.items.iter().find(|item| item.name == raw_name).map(|item| (group, item)))?;
    let remaining: Vec<_> = rows.iter().filter(|key| !mv.keys.contains(key)).collect();
    let at = mv.to.min(remaining.len());
    let parent = mv.parent.as_ref().or_else(|| remaining[..at].iter().rev().copied().find(|key| matches!(key, PresetKey::Group(_))))?;
    let (group, folder) = match parent {
        PresetKey::Group(group) => (group, &[][..]),
        PresetKey::GradientFolder(path) => path.split_first()?,
        PresetKey::Item(_) => return None,
    };
    let (_, raw_group) = panel_group_parts(GRADIENTS, group);
    let raw_group = raw_group.unwrap_or_else(|| gradient_decode(group));
    if preset.folder != folder || (!folder.is_empty() && from.name != raw_group) {
        return None;
    }
    let destination = library.iter().find(|entry| entry.name == raw_group)?;
    let peers: std::collections::BTreeMap<_, _> = destination
        .items
        .iter()
        .filter(|item| item.name != raw_name)
        .enumerate()
        .filter(|(_, item)| item.folder == folder)
        .map(|(index, item)| (item.name.as_str(), index))
        .collect();
    let index = remaining[at..].iter().find_map(|key| match key {
        // A preset of another group with a peer's name is not that peer.
        PresetKey::Item(next) => {
            let (next, subgroup, group) = gradient_parts(next);
            peers.get(next.as_str()).copied().filter(|_| subgroup.is_none() && group.as_deref().is_none_or(|group| group == raw_group))
        }
        _ => None,
    });
    let index = index.unwrap_or_else(|| peers.values().max().map_or(0, |last| last + 1));
    Some(json!({"action": "move", "preset": raw_name, "presetPath": gradient_path(name), "to": raw_group, "index": index}))
}

/// Whether the gradient reorder `mv` moves a preset of a Legacy Gradients subgroup or lands in one (#17550): such a
/// move names the subgroup ([`act`]), where [`gradient_move_params`] knows only the top groups.
fn subgroup_move(mv: &ReorderMove<PresetKey>, rows: &[PresetKey]) -> bool {
    let qualified = |key: &PresetKey| match key {
        PresetKey::Item(key) => gradient_in_subgroup(key),
        PresetKey::Group(key) => key.contains(SUBGROUP_SEP),
        PresetKey::GradientFolder(path) => path.first().is_some_and(|root| root.contains(SUBGROUP_SEP)),
    };
    if qualified(&mv.key) {
        return true;
    }
    let remaining: Vec<_> = rows.iter().filter(|key| !mv.keys.contains(key)).collect();
    let at = mv.to.min(remaining.len());
    mv.parent.as_ref().or_else(|| remaining[..at].iter().rev().copied().find(|key| matches!(key, PresetKey::Group(_)))).is_some_and(qualified)
}

#[cfg(test)]
mod gradient_folder_move_tests {
    use super::*;
    use photocraft_engine::presets::{Group, gradients::GradientPreset};

    #[test]
    fn literal_separators_and_escape_markers_do_not_name_subgroup_rows() {
        let literal = "A\u{1f}B\u{1f}C";
        let key = gradient_component(literal);
        let nested = format!("A{SUBGROUP_SEP}B{SUBGROUP_SEP}C");
        assert_eq!(gradient_path(&key), json!([literal]));
        assert_eq!(gradient_path(&nested), json!(["A", "B", "C"]));
        let component = "X\u{1e}s\u{1f}Y";
        let encoded = gradient_component(component);
        let qualified = format!("{encoded}{SUBGROUP_SEP}{encoded}{SUBGROUP_SEP}{encoded}");
        assert_eq!(gradient_path(&qualified), json!([component, component, component]));
        assert_eq!(gradient_path("Red"), json!(["Red"]));
    }

    #[test]
    fn a_gradient_drop_uses_the_destination_peer_in_library_order() {
        let item = |name: &str, folder: &str| {
            let mut preset = GradientPreset::new(name, &["000000", "ffffff"]);
            preset.folder = vec![folder.to_owned()];
            preset
        };
        let library = vec![Group::new("Imported", vec![item("First Z", "Z"), item("First A", "A"), item("Second Z", "Z"), item("Second A", "A")])];
        let group = |folder: &str| PresetKey::GradientFolder(vec!["Imported".into(), folder.into()]);
        let key = |name: &str| PresetKey::Item(name.to_owned());
        let rows = [PresetKey::Group("Imported".into()), group("A"), key("First A"), key("Second A"), group("Z"), key("First Z"), key("Second Z")];
        let moved = key("First Z");
        let to_end = ReorderMove::new(moved.clone(), vec![moved.clone()], 6, false).in_group(Some(group("Z")));
        assert_eq!(gradient_move_params(&library, &to_end, &rows).unwrap()["index"], 2);
        assert!(gradient_move_params(&library, &to_end.in_group(Some(group("A"))), &rows).is_none());
        let moved = key("Second Z");
        let before_first = ReorderMove::new(moved.clone(), vec![moved], 5, false).in_group(Some(group("Z")));
        assert_eq!(gradient_move_params(&library, &before_first, &rows).unwrap()["index"], 0);
    }
}

/// Whether the pointer, not Enter, activated a row in the running pass: a button went down or up in it, or is held, and
/// Enter was not pressed. The raw events are read because the browser takes the key it acts on out of the others.
fn activated_by_pointer(ctx: &egui::Context) -> bool {
    let enter = |event: &egui::Event| matches!(event, egui::Event::Key { key: egui::Key::Enter, pressed: true, .. });
    if ctx.input(|i| i.raw.events.iter().any(enter)) {
        return false;
    }
    let state = craft::ui::runtime::pointer::press_state(ctx);
    state.press.is_some() || state.release.is_some() || !state.buttons.is_empty()
}

/// The shape a Space press in the running pass toggled in the Shapes browser's selection, for `apply` to pick.
#[derive(Clone, Default)]
struct ShapesSpacePick(Option<String>);

fn shapes_space_id() -> egui::Id {
    egui::Id::unique("shapes-panel-space")
}

/// The shape row that a plain Space press in the running pass added to or took out of the Shapes selection, `before` the
/// browser's pass and `after` it. The Shapes browser holds several rows, where Space toggles the lead row.
fn space_picked(ctx: &egui::Context, before: &Selection<PresetKey>, after: &Selection<PresetKey>) -> Option<String> {
    if !space_pressed(ctx) {
        return None;
    }
    let added = after.items.iter().filter(|key| !before.items.contains(key));
    let removed = before.items.iter().filter(|key| !after.items.contains(key));
    match added.chain(removed).collect::<Vec<_>>().as_slice() {
        [PresetKey::Item(key)] => Some(key.clone()),
        _ => None,
    }
}

/// Whether Space, with no Shift, Ctrl or Cmd, went down in the running pass. The raw events are read because the browser
/// takes the key it acts on out of the others.
fn space_pressed(ctx: &egui::Context) -> bool {
    let plain_space = |event: &egui::Event| {
        matches!(event, egui::Event::Key { key: egui::Key::Space, pressed: true, modifiers, .. }
            if !(modifiers.shift || modifiers.ctrl || modifiers.command || modifiers.mac_cmd))
    };
    ctx.input(|i| i.raw.events.iter().any(plain_space))
}

/// Whether the secondary pointer button went down or up in this pass.
fn secondary_click(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary) || i.pointer.button_released(egui::PointerButton::Secondary))
}

/// Runs `events` for `panel`, in order, and keeps the panel's selection and folder order. `rows` are the keys of the
/// rows the browser showed, which the events' positions count in.
fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, panel: PresetPanel, names: &[String], rows: &[PresetKey], events: Vec<PresetEvent<PresetKey>>) {
    if panel.id == SHAPES.id
        && let Some(ShapesSpacePick(Some(key))) = ctx.data_mut(|d| d.remove_temp::<ShapesSpacePick>(shapes_space_id()))
    {
        // Space on a shape picks it, as it did before the panel took several rows: the browser toggles the row in the
        // selection it holds and reports neither a `Select` nor the change ([`space_picked`]).
        let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
        let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
        let chosen = chosen_tool_key(&groups, has_custom, &key);
        let path = shape_path_of(&groups, has_custom, &chosen);
        app.ui.presets_ui.selected.insert(SHAPES.id.into(), chosen.clone());
        app.ui.presets_ui.selected_shape_path = path.clone();
        app.ui.presets_ui.custom_shape = chosen.clone();
        app.ui.presets_ui.custom_shape_path = path;
        set_shapes_selection(ctx, Selection::single(PresetKey::Item(key)), Some(chosen));
        crate::tool_memory::select(app, Tool::CustomShape);
    }
    let mut events = events.into_iter().peekable();
    while let Some(event) = events.next() {
        if panel.id == SHAPES.id {
            match event {
                PresetEvent::Delete(first) => {
                    let mut batch = vec![first];
                    while let Some(PresetEvent::Delete(_)) = events.peek() {
                        if let Some(PresetEvent::Delete(next)) = events.next() {
                            batch.push(next);
                        }
                    }
                    request_delete_shapes(app, ctx, batch);
                    continue;
                }
                PresetEvent::Footer(PresetFooterEvent::Delete) => {
                    let keys = shapes_deletable(ctx, &app.ui.presets_ui);
                    if !keys.is_empty() {
                        request_delete_shapes(app, ctx, keys);
                    }
                    continue;
                }
                _ => {}
            }
        }
        if panel.id == GRADIENTS.id
            && let PresetEvent::Reorder(edit) = &event
            && let Some(mv) = edit.value()
            && matches!(mv.key, PresetKey::Item(_))
            && !subgroup_move(mv, rows)
        {
            if matches!(edit.phase(), Some(craft::behavior::GesturePhase::Commit) | None)
                && let Some(params) = gradient_move_params(&app.session.presets().gradients, mv, rows)
            {
                run(app, "gradient.presets.edit", params);
            }
            continue;
        }
        if panel.id == GRADIENTS.id
            && let PresetEvent::Menu { target, command, .. } = &event
            && command == gradient_export::COMMAND
        {
            gradient_export::run_context(app, target);
            continue;
        }
        // A style's context menu changes the Delete target without applying the style.
        if panel.id == STYLES.id
            && let PresetEvent::Selection(SelectionChange::Set(keys)) = &event
            && let Some(PresetKey::Item(name)) = keys.last()
            && secondary_click(ctx)
        {
            app.ui.presets_ui.selected.insert(panel.id.into(), name.clone());
            continue;
        }
        if panel.id == TOOL_PRESETS.id {
            match &event {
                // A right-click selects the row its menu acts on, and applies it as a click does (#31474).
                PresetEvent::Selection(SelectionChange::Set(keys)) if secondary_click(ctx) => {
                    if let Some(PresetKey::Item(name)) = keys.last() {
                        tool_presets::pick(app, name);
                    }
                    continue;
                }
                PresetEvent::Menu { target: PresetKey::Item(name), command, .. } => {
                    tool_preset_row_run(app, ctx, name, command);
                    continue;
                }
                _ => {}
            }
        }
        let selected = if panel.id == GRADIENTS.id {
            match gradient_export::selection(&app.ui.presets_ui).items.as_slice() {
                [PresetKey::Item(name)] => Some(name.clone()),
                _ => None,
            }
        } else if panel.id == SHAPES.id {
            // The stored selection of a defined shape has its group and position also while its name is unique. The
            // footer's Delete names the shape as `finish_custom_shape` does ([`command_shape_key`], #30929).
            let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
            let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
            let path = app.ui.presets_ui.selected_shape_path.as_ref();
            // A selection whose shape an action deleted or changed names nothing: the footer has no shape to act on.
            app.ui
                .presets_ui
                .selected
                .get(panel.id)
                .filter(|key| !selection_is_stale(&groups, has_custom, key, path))
                .map(|key| command_shape_key(&groups, has_custom, key, path))
        } else {
            app.ui.presets_ui.selected.get(panel.id).cloned()
        };
        // A second empty inline name used to close quietly. Check the full store, including rows hidden by Current Tool Only.
        if panel.id == TOOL_PRESETS.id
            && let PresetEvent::Rename { key: PresetKey::Item(key), text, .. } = &event
            && text.is_empty()
            && !key.is_empty()
            && app.session.presets().tool_presets.iter().any(|preset| preset.name.is_empty())
        {
            continue;
        }
        // The first click of a double click on a tool preset has applied it; the second opens its rename (#31437). Enter
        // on a row reports the same event and still applies the preset. A fast second press is reported a pass late, with
        // its release or the held button, so any of the three tells the pointer from the key.
        if panel.id == TOOL_PRESETS.id
            && let PresetEvent::Activate { key: key @ PresetKey::Item(_), .. } = &event
            && activated_by_pointer(ctx)
        {
            PresetBrowser::request_rename(ctx, browser_id(panel), key);
            continue;
        }
        let Some(act) = panel_act(app, panel, &event).or_else(|| act(panel, &event, rows, selected.as_deref())) else { continue };
        let row_before = app.ui.presets_ui.selected.get(panel.id).cloned();
        if let PresetEvent::Select { key: PresetKey::Item(key), .. }
        | PresetEvent::Activate { key: PresetKey::Item(key), .. }
        | PresetEvent::DropAt { key: PresetKey::Item(key), .. } = &event
        {
            // A tool preset can fail while preparing a stored brush. Commit its row selection
            // only after the same command has committed the preset to the app.
            if panel.id != TOOL_PRESETS.id {
                app.ui.presets_ui.selected.insert(panel.id.into(), key.clone());
            }
            // The Custom Shape tool draws the shape the panel last used. The panel's selection takes the same key, so a
            // library shape that later gets a defined shape's name neither takes its row nor its Delete (#30929).
            if panel.id == SHAPES.id {
                let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
                let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
                let chosen = chosen_tool_key(&groups, has_custom, key);
                let path = shape_path_of(&groups, has_custom, &chosen);
                app.ui.presets_ui.selected.insert(panel.id.into(), chosen.clone());
                app.ui.presets_ui.selected_shape_path = path.clone();
                app.ui.presets_ui.custom_shape = chosen.clone();
                app.ui.presets_ui.custom_shape_path = path;
                set_shapes_selection(ctx, Selection::single(PresetKey::Item(key.clone())), Some(chosen));
            }
        }
        match act {
            Act::MoveFolder { from, before } => app.ui.presets_ui.move_group(panel.id, names, &from, before.as_deref()),
            Act::CustomShapeTool => crate::tool_memory::select(app, Tool::CustomShape),
            Act::ToolPreset(name) => {
                tool_presets::select_row(app, &name);
            }
            Act::ConfirmToolPresetDelete(name) => ask_to_delete_tool_preset(app, &name),
            Act::Rename(name) => PresetBrowser::request_rename(ctx, browser_id(panel), &PresetKey::Item(name)),
            Act::NewToolPreset => {
                let _ = super::preset_panels::new_tool_preset::ask(app);
            }
            Act::Run(command, params) => {
                let chosen = shapes_before_edit(app, panel, &event, &params);
                let shapes_sel_before =
                    (panel.id == SHAPES.id && !matches!(event, PresetEvent::Footer(PresetFooterEvent::New))).then(|| snapshot_shapes_selection(app, ctx));
                let drops_shape = panel.id == SHAPES.id && matches!(event, PresetEvent::DropAt { .. });
                // The box still open from the drop before is applied first, so that this one gets its own.
                if drops_shape && app.ui.transform.is_some() {
                    crate::transform_tool::commit(app);
                    if app.ui.transform.is_some() {
                        // A commit that failed says why itself; one that still runs has said nothing yet.
                        if crate::transform_tool::committing(app).is_some() {
                            // A notice, as the end of that commit takes the status line.
                            let message = tl!("The shape was not placed: the transform before it is still being applied. Drop it again.");
                            crate::notices::error(app, message.into());
                        }
                        continue;
                    }
                }
                // The Pattern Stamp keeps its own pattern (#12868), and a pick in the panel sets it whatever tool is
                // active, also with no document open (#31574).
                let picked = (command == "pattern.presets.select").then(|| params.get("pattern").and_then(Value::as_str).map(str::to_owned)).flatten();
                let Some(reply) = run(app, &command, params) else {
                    // A refused pattern is not picked: the panel keeps the one the engine keeps (#31571).
                    if picked.is_some() {
                        match row_before {
                            Some(key) => app.ui.presets_ui.selected.insert(panel.id.into(), key),
                            None => app.ui.presets_ui.selected.remove(panel.id),
                        };
                    }
                    continue;
                };
                if picked.is_some() {
                    app.ui.tool_options.pattern_stamp_pattern = picked;
                }
                after(app, ctx, panel, &event, &reply, rows);
                if let Some(chosen) = chosen {
                    let moved = chosen.moved.clone();
                    keep_chosen_shapes(app, chosen);
                    if let Some(before) = shapes_sel_before {
                        rekey_shapes_selection(app, ctx, before, moved.as_ref());
                    }
                }
                if drops_shape {
                    transform_dropped_shape(app, ctx, &reply);
                }
            }
        }
    }
}

/// Opens Free Transform on the layer a Shapes panel drop made (#31958, measured). It is a transform of its own: Escape keeps
/// the layer.
fn transform_dropped_shape(app: &mut PhotocraftApp, ctx: &egui::Context, reply: &Value) {
    let active = app.session.active().and_then(|st| st.active_layer).map(|layer| layer.0);
    if active.is_none() || reply["layer"].as_u64() != active {
        return;
    }
    // Nor is it a targeted channel's: the new layer takes the target and the colour channels show, as with a click on its
    // row. In Quick Mask the box would be the mask's, so none opens, unless the colour channels are active there.
    use photocraft_engine::channel_cmds::{ChannelTarget, target_composite};
    let Some(st) = app.session.active().filter(|st| !st.channel_view.quick_mask_takes_composite(&st.doc)) else { return };
    if st.channel_view.target != ChannelTarget::Composite {
        target_composite(&mut app.session);
    }
    app.sync_mask_targets();
    // The box is the new layer's, not the one of the path or the anchors selected before the drop.
    app.ui.selected_path = Some("layer".into());
    app.ui.selected_path_saved = false;
    app.ui.direct_selection.anchors.clear();
    if let Err(e) = crate::menus::invoke(app, ctx, "edit.freeTransform", json!({})) {
        crate::notices::error(app, e);
    }
}

/// Where the Shapes panel's selection and the Custom Shape tool's shape are before a Shapes panel rename, delete or
/// move, as (group index, index in the group), and what a delete removes: (group index, index of the shape), or the
/// whole group without an index, or what a move moves ([`shapes_before_edit`], [`shapes_before_manager_edit`]).
pub(crate) struct ChosenShapes {
    selected: Option<(usize, usize)>,
    tool: Option<(usize, usize)>,
    deleted: Option<(usize, Option<usize>)>,
    moved: Option<ShapeMove>,
    /// The index of the defined custom shapes' group before a New, which can add a library group before it.
    added: Option<usize>,
    /// The Shapes panel's multiple selection before an edit made outside the panel (Preset Manager, Define Custom Shape),
    /// which [`keep_chosen_shapes`] re-keys. `None` for the panel's own edits, which re-key it themselves.
    panel_selection: Option<ShapesSelSnapshot>,
}

/// A Shapes panel move (Move To, or a drag that reorders): the moved shape's place before it, the group names before
/// it, and the group and index (`None`: the end) it goes to, as `shape.presets.edit` moves it.
#[derive(Clone)]
struct ShapeMove {
    from: (usize, usize),
    groups: Vec<String>,
    /// Whether the last of `groups` is the defined custom shapes, which stay the last group after the move.
    custom: bool,
    to: String,
    index: Option<usize>,
}

/// [`ChosenShapes`] before a Shapes panel rename, delete or move of `event` (run with `params`): a rename moves no shape
/// but can change any shape's key ([`shape_keys`]), a delete moves the shapes after the deleted one in its group up a
/// place (a group's delete, the groups after it), and a move takes a shape out of its group and puts it in another
/// place.
fn shapes_before_edit(app: &PhotocraftApp, panel: PresetPanel, event: &PresetEvent<PresetKey>, params: &Value) -> Option<ChosenShapes> {
    if panel.id != SHAPES.id {
        return None;
    }
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let (selected, tool) = chosen_now(app, &groups);
    if params["action"] == "move" {
        let moved = shape_move(app, &groups, params)?;
        return Some(ChosenShapes { selected, tool, deleted: None, moved: Some(moved), added: None, panel_selection: None });
    }
    match event {
        // New can give a defined custom shape's name to a library shape, which comes first, so the tool's shape is
        // keyed by group and position after it. The new row is selected ([`after`]).
        PresetEvent::Footer(PresetFooterEvent::New) => {
            let custom = (groups.len() > app.session.presets().shapes.len()).then(|| groups.len() - 1);
            Some(ChosenShapes { selected: None, tool, deleted: None, moved: None, added: custom, panel_selection: None })
        }
        PresetEvent::Rename { .. } => Some(ChosenShapes { selected, tool, deleted: None, moved: None, added: None, panel_selection: None }),
        // A delete clears the selection ([`after`]).
        PresetEvent::Delete(PresetKey::Item(key)) => Some(ChosenShapes {
            selected: None,
            tool,
            deleted: shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), key).map(|(gi, ii)| (gi, Some(ii))),
            moved: None,
            added: None,
            panel_selection: None,
        }),
        PresetEvent::Footer(PresetFooterEvent::Delete) => {
            Some(ChosenShapes { selected: None, tool, deleted: selected.map(|(gi, ii)| (gi, Some(ii))), moved: None, added: None, panel_selection: None })
        }
        PresetEvent::Delete(PresetKey::Group(group)) => {
            let deleted = groups.iter().position(|g| &g.name == group).map(|gi| (gi, None));
            Some(ChosenShapes { selected, tool, deleted, moved: None, added: None, panel_selection: None })
        }
        _ => None,
    }
}

/// The [`ShapeMove`] of the `shape.presets.edit` move `params`: the shape it moves is the first of its `preset` name
/// (in `group` when given) among the preset groups, which come before the custom shapes in `groups`, as the command
/// finds it. `None` when there is no such shape (the command fails too).
fn shape_move(app: &PhotocraftApp, groups: &[photocraft_engine::presets::Group<ShapePreset>], params: &Value) -> Option<ShapeMove> {
    use photocraft_engine::presets::PresetsExt;
    let name = params["preset"].as_str()?;
    let group = params["group"].as_str();
    let from = groups
        .iter()
        .take(app.session.presets().shapes.len())
        .enumerate()
        .filter(|(_, g)| group.is_none_or(|n| g.name == n))
        .find_map(|(gi, g)| Some((gi, g.items.iter().position(|s| s.name == name)?)))?;
    let index = params["index"].as_u64().map(|i| usize::try_from(i).unwrap_or(usize::MAX));
    let custom = groups.len() > app.session.presets().shapes.len();
    Some(ShapeMove { from, groups: groups.iter().map(|g| g.name.clone()).collect(), custom, to: params["to"].as_str()?.to_string(), index })
}

/// A shape's place in `all_groups`: (group index, index in the group).
type ShapeAt = Option<(usize, usize)>;

/// Where the Shapes panel's selection and the Custom Shape tool's shape are in `groups` ([`shape_at`]).
fn chosen_now(app: &PhotocraftApp, groups: &[photocraft_engine::presets::Group<ShapePreset>]) -> (ShapeAt, ShapeAt) {
    let ui = &app.ui.presets_ui;
    let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
    (
        ui.selected
            .get(SHAPES.id)
            .filter(|key| !selection_is_stale(groups, has_custom, key, ui.selected_shape_path.as_ref()))
            .and_then(|key| shape_at_as(groups, has_custom, key, ui.selected_shape_path.as_ref())),
        shape_at_as(groups, has_custom, &ui.custom_shape, ui.custom_shape_path.as_ref()),
    )
}

/// [`ChosenShapes`] before Edit › Presets › Preset Manager renames a custom shape, or deletes the one at `deleted` (its
/// index among the custom shapes, which are the last group of `all_groups`), and before Define Custom Shape adds one
/// at their end (`deleted` `None`). The Preset Manager edits custom shapes by
/// index, and its delete moves the ones after it up a place as the panel's does, so the selection and the tool's
/// shape follow their shapes the same way ([`keep_chosen_shapes`]).
pub(crate) fn shapes_before_manager_edit(app: &PhotocraftApp, deleted: Option<usize>) -> ChosenShapes {
    use photocraft_engine::presets::PresetsExt;
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let (selected, tool) = chosen_now(app, &groups);
    let custom = app.session.presets().shapes.len();
    let panel_selection = Some(snapshot_shapes_selection(app, app.ctx()));
    ChosenShapes { selected, tool, deleted: deleted.map(|i| (custom, Some(i))), moved: None, added: None, panel_selection }
}

fn shape_after_move(groups: &[photocraft_engine::presets::Group<ShapePreset>], moved: Option<&ShapeMove>, at: (usize, usize)) -> (usize, usize) {
    let Some(m) = moved else { return at };
    let follow = || {
        let to = groups.iter().position(|g| g.name == m.to)?;
        let last = groups.get(to)?.items.len().checked_sub(1)?;
        let landed = m.index.map_or(last, |i| i.min(last));
        if at == m.from {
            return Some((to, landed));
        }
        let (gi, ii) = at;
        // A move neither removes nor reorders the library groups (it may add one at their end), so a library
        // group keeps its index, also when another group has its name. The defined custom shapes stay the last
        // group, after any group the move added.
        let group = if m.custom && gi + 1 == m.groups.len() { groups.len().checked_sub(1)? } else { gi };
        let ii = if gi == m.from.0 && ii > m.from.1 { ii - 1 } else { ii };
        Some((group, if group == to && ii >= landed { ii + 1 } else { ii }))
    };
    follow().unwrap_or(at)
}

/// After a Shapes panel rename or delete, the selection and the Custom Shape tool's shape, at `chosen` before it
/// ([`shapes_before_edit`]), get their shapes' keys now ([`tool_shape_key`]): a defined custom shape by group and position also
/// while its name is unique, any other shape by its [`shape_keys`] key (a name that became shared with group and position,
/// one no longer shared by the name alone), and a shape a delete or a move put in another place by its new position, so
/// each stays on its shape and the panel still shows it (#14291, #30929). A selection whose group was deleted is cleared, and a tool
/// whose shape (or its group) was deleted goes back to its default shape. An edit from outside the panel also re-keys the
/// panel's multiple selection (`chosen.panel_selection`).
pub(crate) fn keep_chosen_shapes(app: &mut PhotocraftApp, mut chosen: ChosenShapes) {
    let panel_selection = chosen.panel_selection.take();
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
    let keys = shape_keys(&groups, has_custom);
    let after_delete = |(gi, ii): (usize, usize)| match chosen.deleted {
        Some((dg, None)) if dg == gi => None,
        Some((dg, None)) if dg < gi => Some((gi - 1, ii)),
        Some((dg, Some(di))) if dg == gi && di == ii => None,
        Some((dg, Some(di))) if dg == gi && di < ii => Some((gi, ii - 1)),
        _ => Some((gi, ii)),
    };
    // A New adds a shape at the end of a library group (and a group when there is none), before the custom shapes.
    let after_new = |(gi, ii): (usize, usize)| match chosen.added {
        Some(custom) if gi == custom => (groups.len().saturating_sub(1), ii),
        _ => (gi, ii),
    };
    let tool_key = |(gi, ii): (usize, usize)| tool_shape_key(&groups, has_custom, &keys, gi, ii);
    let ui = &mut app.ui.presets_ui;
    let moved = |at| after_delete(shape_after_move(&groups, chosen.moved.as_ref(), after_new(at)));
    let path_at = |(gi, ii): (usize, usize)| Some(groups.get(gi)?.items.get(ii)?.path.clone());
    match chosen.selected.map(moved) {
        Some(None) => {
            ui.selected.remove(SHAPES.id);
            ui.selected_shape_path = None;
        }
        Some(Some(at)) => {
            if let Some(new) = tool_key(at) {
                ui.selected.insert(SHAPES.id.into(), new);
                ui.selected_shape_path = path_at(at);
            }
        }
        None => {}
    }
    match chosen.tool.map(moved) {
        Some(None) => {
            ui.custom_shape.clear();
            ui.custom_shape_path = None;
        }
        Some(Some(at)) => {
            if let Some(new) = tool_key(at) {
                ui.custom_shape = new;
                ui.custom_shape_path = path_at(at);
            }
        }
        None => {}
    }
    // The panel's multiple selection holds keys, which an edit from outside the panel changes like the ones above:
    // each selected row follows its shape to its new key, and a deleted one leaves the selection.
    if let Some(mut panel_selection) = panel_selection {
        if let Some((group, index)) = chosen.deleted {
            shift_sel_after_delete(&mut panel_selection, group, index);
        }
        let ctx = app.ctx().clone();
        rekey_shapes_selection(app, &ctx, panel_selection, chosen.moved.as_ref());
    }
}

/// The live Shapes panel multi-selection (shapes and groups), stored in egui memory so Shift+click
/// and Ctrl+click update the panel selection without touching `PresetUi::selected` or `custom_shape`.
/// `synced` remembers the last `PresetUi::selected["shapes"]` observed so external changes (e.g.
/// Preset Manager or tests) reseed the selection.
#[derive(Clone, Default)]
struct ShapesSelection {
    selection: Selection<PresetKey>,
    synced: Option<String>,
}

fn shapes_selection_id() -> egui::Id {
    egui::Id::unique("shapes-panel-selection")
}

pub(crate) fn shapes_selection(ctx: &egui::Context, presets: &PresetUi) -> Selection<PresetKey> {
    let host = presets.selected.get(SHAPES.id).cloned();
    if let Some(stored) = ctx.data(|d| d.get_temp::<ShapesSelection>(shapes_selection_id()))
        && stored.synced == host
    {
        return stored.selection;
    }
    host.map(|key| Selection::single(PresetKey::Item(key))).unwrap_or_default()
}

/// The keys of the rows the Shapes browser showed in its last pass, in egui memory: a selected shape in a closed group,
/// or one the search hides, is not among them.
#[derive(Clone, Default)]
struct ShapesShown(Vec<PresetKey>);

fn shapes_shown_id() -> egui::Id {
    egui::Id::unique("shapes-panel-shown")
}

/// The keys of the rows the browser shows of `rows` under `state`, as its own list does: without a search the rows
/// outside closed groups; with one the shapes whose name matches it and their groups.
fn shown_shape_keys(rows: &[PresetRow<PresetKey>], state: &PresetState<PresetKey>, env: &Env) -> Vec<PresetKey> {
    let query = state.filter.trim();
    if !query.is_empty() {
        let matcher = craft::i18n::matcher::Matcher::new(&env.folder(), query);
        let found = |text: &str| matcher.score(text).is_some();
        let mut keep = vec![false; rows.len()];
        let mut path: Vec<usize> = Vec::new();
        for (at, row) in rows.iter().enumerate() {
            while path.last().is_some_and(|&ancestor| rows[ancestor].depth >= row.depth) {
                path.pop();
            }
            if !row.is_group() && (found(&row.label) || row.search_name.as_deref().is_some_and(found) || row.keywords.iter().any(|word| found(word))) {
                keep[at] = true;
                for &ancestor in &path {
                    keep[ancestor] = true;
                }
            }
            path.push(at);
        }
        return rows.iter().zip(keep).filter(|&(_, keep)| keep).map(|(row, _)| row.key.clone()).collect();
    }
    let open = state.open_test(rows, DefaultOpen::First);
    let mut out = Vec::with_capacity(rows.len());
    let mut at = 0;
    while at < rows.len() {
        out.push(rows[at].key.clone());
        at = if rows[at].is_group() && !open(at) { children_end(rows, at) } else { at + 1 };
    }
    out
}

/// The selected shapes and groups the Shapes browser shows: Trash deletes these, as the browser's own Delete key does,
/// and keeps a selected shape in a closed group or one the search hides. Every selected one before the browser's first
/// pass, which has shown none.
fn shapes_deletable(ctx: &egui::Context, presets: &PresetUi) -> Vec<PresetKey> {
    let shown = ctx.data(|d| d.get_temp::<ShapesShown>(shapes_shown_id()));
    let mut items = shapes_selection(ctx, presets).items;
    if let Some(shown) = shown {
        items.retain(|key| shown.0.contains(key));
    }
    items
}

fn set_shapes_selection(ctx: &egui::Context, selection: Selection<PresetKey>, synced: Option<String>) {
    ctx.data_mut(|d| d.insert_temp(shapes_selection_id(), ShapesSelection { selection, synced }));
}

#[derive(Clone, Copy)]
enum ShapeSelTarget {
    Group(usize),
    Item(usize, usize),
}

struct ShapesSelSnapshot {
    items: Vec<ShapeSelTarget>,
    lead: Option<ShapeSelTarget>,
    anchor: Option<ShapeSelTarget>,
}

fn resolve_shape_sel_key(
    groups: &[photocraft_engine::presets::Group<ShapePreset>],
    stored: usize,
    has_custom: bool,
    key: &PresetKey,
    path: Option<&photocraft_doc::vector::Path>,
) -> Option<ShapeSelTarget> {
    match key {
        PresetKey::Group(name) => groups.iter().take(stored).position(|g| &g.name == name).map(ShapeSelTarget::Group),
        // A row whose shape an action deleted or changed names nothing, not its first namesake ([`selection_is_stale`]).
        PresetKey::Item(item_key) if selection_is_stale(groups, has_custom, item_key, path) => None,
        PresetKey::Item(item_key) => shape_at_as(groups, has_custom, item_key, path).map(|(gi, ii)| ShapeSelTarget::Item(gi, ii)),
        PresetKey::GradientFolder(_) => None,
    }
}

fn snapshot_shapes_selection(app: &PhotocraftApp, ctx: &egui::Context) -> ShapesSelSnapshot {
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
    let stored = app.session.presets().shapes.len();
    let sel = shapes_selection(ctx, &app.ui.presets_ui);
    // Only the stored selection keeps the outline of its shape.
    let host = app.ui.presets_ui.selected.get(SHAPES.id);
    let resolve = |key: &PresetKey| {
        let path = match key {
            PresetKey::Item(item_key) if host == Some(item_key) => app.ui.presets_ui.selected_shape_path.as_ref(),
            _ => None,
        };
        resolve_shape_sel_key(&groups, stored, has_custom, key, path)
    };
    ShapesSelSnapshot {
        items: sel.items.iter().filter_map(resolve).collect(),
        lead: sel.lead.as_ref().and_then(resolve),
        anchor: sel.anchor.as_ref().and_then(resolve),
    }
}

fn rekey_shapes_selection(app: &PhotocraftApp, ctx: &egui::Context, snap: ShapesSelSnapshot, moved: Option<&ShapeMove>) {
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
    let stored = app.session.presets().shapes.len();
    let keys = shape_keys(&groups, has_custom);
    let rebuild = |target: ShapeSelTarget| -> Option<PresetKey> {
        match target {
            ShapeSelTarget::Group(gi) => groups.get(gi).filter(|_| gi < stored).map(|g| PresetKey::Group(g.name.clone())),
            ShapeSelTarget::Item(gi, ii) => {
                let (gi, ii) = shape_after_move(&groups, moved, (gi, ii));
                keys.get(gi)?.get(ii).cloned().map(PresetKey::Item)
            }
        }
    };
    let items: Vec<PresetKey> = snap.items.into_iter().filter_map(rebuild).collect();
    let lead = snap.lead.and_then(rebuild).or_else(|| items.last().cloned());
    let anchor = snap.anchor.and_then(rebuild).or_else(|| items.first().cloned());
    set_shapes_selection(ctx, Selection::new(items, lead, anchor), app.ui.presets_ui.selected.get(SHAPES.id).cloned());
}

fn shift_sel_target_after_delete(target: ShapeSelTarget, dg: usize, di: Option<usize>) -> Option<ShapeSelTarget> {
    match (target, di) {
        (ShapeSelTarget::Group(gi), None) if gi == dg => None,
        (ShapeSelTarget::Group(gi), None) if gi > dg => Some(ShapeSelTarget::Group(gi - 1)),
        (ShapeSelTarget::Group(gi), _) => Some(ShapeSelTarget::Group(gi)),
        (ShapeSelTarget::Item(gi, _), None) if gi == dg => None,
        (ShapeSelTarget::Item(gi, ii), None) if gi > dg => Some(ShapeSelTarget::Item(gi - 1, ii)),
        (ShapeSelTarget::Item(gi, ii), Some(di)) if gi == dg && ii == di => None,
        (ShapeSelTarget::Item(gi, ii), Some(di)) if gi == dg && ii > di => Some(ShapeSelTarget::Item(gi, ii - 1)),
        (ShapeSelTarget::Item(gi, ii), _) => Some(ShapeSelTarget::Item(gi, ii)),
    }
}

fn shift_sel_after_delete(snap: &mut ShapesSelSnapshot, dg: usize, di: Option<usize>) {
    snap.items = std::mem::take(&mut snap.items).into_iter().filter_map(|t| shift_sel_target_after_delete(t, dg, di)).collect();
    snap.lead = snap.lead.and_then(|t| shift_sel_target_after_delete(t, dg, di));
    snap.anchor = snap.anchor.and_then(|t| shift_sel_target_after_delete(t, dg, di));
}

#[derive(PartialEq)]
struct ShapesDeleteSnapshot {
    presets_revision: craft::tracked::Revision,
    custom_shapes: Vec<(String, photocraft_doc::vector::Path)>,
}

fn shapes_delete_snapshot(app: &PhotocraftApp) -> ShapesDeleteSnapshot {
    ShapesDeleteSnapshot {
        presets_revision: app.session.presets().revision(),
        custom_shapes: app.session.edit_state.custom_shapes.iter().map(|s| (s.name.clone(), s.path.clone())).collect(),
    }
}

pub(crate) struct PendingShapesDelete {
    keys: Vec<PresetKey>,
    snapshot: ShapesDeleteSnapshot,
}

/// Deletes a single shape immediately, or asks once before deleting multiple items or any group.
fn request_delete_shapes(app: &mut PhotocraftApp, ctx: &egui::Context, keys: Vec<PresetKey>) {
    if keys.len() > 1 || keys.iter().any(|key| matches!(key, PresetKey::Group(_))) {
        ask_to_delete_shapes(app, keys);
    } else {
        delete_shapes(app, ctx, &keys);
    }
}

/// Asks once before deleting a shape group or a multi-selection of shapes and groups.
fn ask_to_delete_shapes(app: &mut PhotocraftApp, keys: Vec<PresetKey>) {
    let lang = crate::i18n::current();
    let (title, question) = match keys.as_slice() {
        [PresetKey::Group(group)] => (tl!("Delete Group"), crate::i18n::fmt(tl!("Delete the group “{group}” and its shapes?"), &[("group", group.as_str())])),
        _ if keys.iter().all(|key| matches!(key, PresetKey::Item(_))) => {
            (tl!("Delete Shapes"), crate::i18n::trn(lang, keys.len() as u64, "Delete the {n} selected shape?", "Delete the {n} selected shapes?"))
        }
        _ if keys.iter().all(|key| matches!(key, PresetKey::Group(_))) => (
            tl!("Delete Groups"),
            crate::i18n::trn(lang, keys.len() as u64, "Delete the {n} selected group and its shapes?", "Delete the {n} selected groups and their shapes?"),
        ),
        _ => (
            tl!("Delete Shapes"),
            crate::i18n::trn(lang, keys.len() as u64, "Delete the {n} selected shape or group?", "Delete the {n} selected shapes and groups?"),
        ),
    };
    let prompt = StandardPrompt::custom(question.clone())
        .title(title.to_owned())
        .icon(craft::behavior::IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(PendingShapesDelete { keys, snapshot: shapes_delete_snapshot(app) });
    match crate::dialogs::alerts::open_prompt(app, prompt) {
        Ok(_) => craft::ui::runtime::access::announce(app.ctx(), question, craft::ui::runtime::access::Politeness::Assertive),
        Err(_) => crate::dialogs::alerts::report_error(app, tl!("Answer the open question first, then delete the shapes again.")),
    }
}

/// Handles the Shapes delete confirmation prompt even if the Shapes panel is no longer being drawn.
pub(crate) fn answer_shapes_delete(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(pending) = answer.take_tag::<PendingShapesDelete>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    if shapes_delete_snapshot(app) != pending.snapshot {
        crate::dialogs::alerts::report_error(app, tl!("The shape presets changed. Please request deletion again."));
        return true;
    }
    if delete_shapes(app, ctx, &pending.keys) {
        craft::ui::runtime::access::announce(ctx, tl!("Shapes deleted."), craft::ui::runtime::access::Politeness::Polite);
    }
    true
}

/// Deletes every shape and group in `keys` from the Shapes panel via `shape.presets.edit`,
/// removing individual shapes in reverse group-name position order first (so duplicate-named
/// shapes never shift each other's positions) and skipping shapes inside a deleted group,
/// then removing groups in reverse index order (a group whose name has spaces around it is left and reported in the status
/// line, as the command reads group names trimmed). Keeps `custom_shape` and any surviving selection items pointing at their shapes.
/// Returns `true` when at least one item or group was deleted and none failed or were skipped.
fn delete_shapes(app: &mut PhotocraftApp, ctx: &egui::Context, keys: &[PresetKey]) -> bool {
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
    let stored = app.session.presets().shapes.len();

    let mut group_indices: Vec<usize> = Vec::new();
    for key in keys {
        if let PresetKey::Group(name) = key
            && let Some(gi) = groups.iter().take(stored).position(|g| &g.name == name)
            && !group_indices.contains(&gi)
        {
            group_indices.push(gi);
        }
    }
    group_indices.sort_unstable_by(|a, b| b.cmp(a));

    // The stored selection keeps the outline of its shape ([`shape_at_as`]): that row is found by it, and a row whose
    // shape an action deleted or changed names nothing (#30929).
    let host = app.ui.presets_ui.selected.get(SHAPES.id).cloned();
    let host_path = app.ui.presets_ui.selected_shape_path.clone();
    let mut items: Vec<(usize, usize, Value, usize)> = Vec::new();
    for key in keys {
        if let PresetKey::Item(item_key) = key {
            let path = host_path.as_ref().filter(|_| host.as_deref() == Some(item_key.as_str()));
            if selection_is_stale(&groups, has_custom, item_key, path) {
                continue;
            }
            if let Some((gi, ii)) = shape_at_as(&groups, has_custom, item_key, path)
                && !group_indices.contains(&gi)
                && !items.iter().any(|(g, i, ..)| *g == gi && *i == ii)
            {
                let pos = photocraft_engine::presets::shapes::shape_position(&groups, gi, ii, has_custom).unwrap_or(ii);
                // The command names the shape as the footer's Delete does: by its name alone while no other shape has it,
                // so a recorded action does not depend on the shape's place in the list (#30929).
                let shape = merged(json!({"action": "delete"}), shape_ref(&command_shape_key(&groups, has_custom, item_key, path), true));
                items.push((gi, ii, shape, pos));
            }
        }
    }
    items.sort_unstable_by(|a, b| b.3.cmp(&a.3).then_with(|| b.0.cmp(&a.0)).then_with(|| b.1.cmp(&a.1)));

    let mut snap = snapshot_shapes_selection(app, ctx);
    let attempted = items.len() + group_indices.len();
    let mut deleted = 0usize;

    for (gi, ii, params, _) in items {
        let now_groups = photocraft_engine::presets::shapes::all_groups(&app.session);
        let (selected, tool) = chosen_now(app, &now_groups);
        let chosen = ChosenShapes { selected, tool, deleted: Some((gi, Some(ii))), moved: None, added: None, panel_selection: None };
        if run(app, "shape.presets.edit", params).is_some() {
            keep_chosen_shapes(app, chosen);
            shift_sel_after_delete(&mut snap, gi, Some(ii));
            deleted += 1;
        }
    }

    let mut skipped: Vec<String> = Vec::new();
    for gi in group_indices {
        let Some(group_name) = app.session.presets().shapes.get(gi).map(|g| g.name.clone()) else { continue };
        // The command reads the group's name trimmed, so for a name with spaces around it, it would delete the group of
        // the trimmed name, if there is one. Such a group is left alone and reported below.
        if group_name.trim() != group_name {
            skipped.push(group_name);
            continue;
        }
        let now_groups = photocraft_engine::presets::shapes::all_groups(&app.session);
        let (selected, tool) = chosen_now(app, &now_groups);
        let chosen = ChosenShapes { selected, tool, deleted: Some((gi, None)), moved: None, added: None, panel_selection: None };
        let params = json!({"action": "deleteGroup", "group": group_name});
        if run(app, "shape.presets.edit", params).is_some() {
            keep_chosen_shapes(app, chosen);
            shift_sel_after_delete(&mut snap, gi, None);
            deleted += 1;
        }
    }

    rekey_shapes_selection(app, ctx, snap, None);
    if !skipped.is_empty() {
        let names = skipped.iter().map(|name| format!("“{name}”")).collect::<Vec<_>>().join(", ");
        crate::dialogs::alerts::report_error(
            app,
            crate::i18n::fmt(tl!("The group could not be deleted because its name has spaces around it: {groups}"), &[("groups", names.as_str())]),
        );
    }
    deleted > 0 && deleted == attempted
}

/// The key the row `key` has once the row `old` is renamed `text`: `old` itself (`itself`), whose qualified key keeps its
/// path with the new name last, or a row under the folder `old` (`under`, #17550), whose key starts with that path.
/// `None` for any other row.
fn renamed_row_key(old: &str, text: &str, key: &str, itself: bool, under: bool) -> Option<String> {
    let renamed = || match old.rfind(SUBGROUP_SEP) {
        Some(at) => format!("{}{SUBGROUP_SEP}{text}", &old[..at]),
        None => text.to_owned(),
    };
    if key == old {
        return itself.then(renamed);
    }
    let rest = key.strip_prefix(old).filter(|rest| under && rest.starts_with(SUBGROUP_SEP))?;
    Some(format!("{}{rest}", renamed()))
}

/// The selected key of the preset named by `item_key` once it stands in folder `dest` (a top group's bare name, or
/// a subgroup's qualified path). The Gradients panel's top-level presets are keyed by their group too.
fn moved_key(panel: PresetPanel, item_key: &str, dest: &str) -> String {
    if panel.id == GRADIENTS.id {
        let preset = item_key.rsplit(SUBGROUP_SEP).next().unwrap_or(item_key);
        return format!("{dest}{SUBGROUP_SEP}{preset}");
    }
    let (preset, _, _) = item_key_parts(item_key);
    if dest.contains(SUBGROUP_SEP) { format!("{dest}{SUBGROUP_SEP}{preset}") } else { preset }
}

/// What a command's reply changes in the panel: the selection follows a rename (of the preset, its subgroup or its
/// folder) and a move to the preset's new folder, a delete clears it, and a new group and a new preset open their
/// rename. A pattern's key is its id, which a rename keeps.
fn after(app: &mut PhotocraftApp, ctx: &egui::Context, panel: PresetPanel, event: &PresetEvent<PresetKey>, reply: &Value, rows: &[PresetKey]) {
    // A pattern New placed after the selection (#31578) stands in that pattern's folder, which may be closed.
    if panel.id == PATTERNS.id && matches!(event, PresetEvent::Footer(PresetFooterEvent::New)) && app.ui.presets_ui.selected.contains_key(panel.id) {
        open_pattern_folder(app, reply, rows);
    }
    // A new shape is the last of its group; its name may be shared (a defined custom shape's), so it has its own key.
    let new_shape = (panel.id == SHAPES.id && matches!(event, PresetEvent::Footer(PresetFooterEvent::New))).then(|| new_shape_key(app, reply)).flatten();
    let (new_shape, new_path) = new_shape.unzip();
    if panel.id == TOOL_PRESETS.id
        && let PresetEvent::Rename { key: PresetKey::Item(key), .. } = event
        && app.ui.presets_ui.selected.get(panel.id) == Some(key)
    {
        if let Some(name) = reply["name"].as_str() {
            tool_presets::remember_selection(app, &tool_presets::renamed_row_key(key, name));
        }
        return;
    }
    let ui = &mut app.ui.presets_ui;
    if panel.id == GRADIENTS.id
        && let Some(selection) = &mut ui.gradient_selection
        && let PresetEvent::Rename { key, text, .. } = event
    {
        for selected in selection.items.iter_mut().chain(selection.lead.iter_mut()).chain(selection.anchor.iter_mut()) {
            let (name, itself) = match (key, selected) {
                (PresetKey::Item(_), PresetKey::Item(name)) => (Some(name), true),
                (PresetKey::Group(_), PresetKey::Group(name)) => (Some(name), true),
                // A preset named like the renamed folder is a preset, not the folder: only a subgroup preset follows.
                (PresetKey::Group(_), PresetKey::Item(name)) => (Some(name), false),
                (PresetKey::Group(_), PresetKey::GradientFolder(path)) => (path.first_mut(), true),
                _ => (None, false),
            };
            let (PresetKey::Item(old) | PresetKey::Group(old)) = key else { continue };
            if let Some(name) = name
                && let Some(renamed) = renamed_row_key(old, &gradient_component(text), name.as_str(), itself, matches!(key, PresetKey::Group(_)))
            {
                *name = renamed;
            }
        }
    }
    if panel.id == GRADIENTS.id
        && let Some(selection) = &mut ui.gradient_selection
    {
        match event {
            PresetEvent::Delete(key @ PresetKey::Item(_)) => {
                selection.items.retain(|item| item != key);
                if selection.lead.as_ref() == Some(key) {
                    selection.lead = selection.items.last().cloned();
                }
                if selection.anchor.as_ref() == Some(key) {
                    selection.anchor = selection.items.first().cloned();
                }
            }
            PresetEvent::Footer(PresetFooterEvent::Delete) => *selection = Selection::default(),
            _ => {}
        }
    }
    match event {
        // A pattern row is keyed by id, not by name: its selection needs no change.
        PresetEvent::Rename { key: PresetKey::Item(key), text, .. } if panel.id != PATTERNS.id && ui.selected.get(panel.id) == Some(key) => {
            // A subgroup preset keeps its qualified key, with the new name in the last segment.
            let text = if panel.id == GRADIENTS.id { gradient_component(text) } else { text.clone() };
            let renamed = match key.rfind(SUBGROUP_SEP) {
                Some(at) => format!("{}{SUBGROUP_SEP}{}", &key[..at], text),
                None => text.clone(),
            };
            ui.selected.insert(panel.id.into(), renamed);
        }
        PresetEvent::MoveTo { key: PresetKey::Item(key), group: PresetKey::Group(group), .. } if ui.selected.get(panel.id) == Some(key) => {
            let moved = moved_key(panel, key, group);
            ui.selected.insert(panel.id.into(), moved);
        }
        PresetEvent::Reorder(edit) => {
            // The moved preset's selection follows it into its landing folder (the last folder above the
            // landing row, as `act` reads it); a moved folder's presets keep their keys.
            if let Some(mv) = edit.value()
                && let PresetKey::Item(key) = &mv.key
                && ui.selected.get(panel.id) == Some(key)
            {
                let mut moving_folder = false;
                let remaining: Vec<&PresetKey> = rows
                    .iter()
                    .filter(|key| {
                        let moved = mv.keys.contains(key);
                        if matches!(key, PresetKey::Group(_)) {
                            moving_folder = moved;
                        }
                        !moved && !(moving_folder && matches!(key, PresetKey::Item(_)))
                    })
                    .collect();
                let head = &remaining[..mv.to.min(remaining.len())];
                if let Some(folder) = head.iter().rposition(|key| matches!(key, PresetKey::Group(_)))
                    && let PresetKey::Group(group) = head[folder]
                    && let PresetKey::Item(key) = &mv.key
                {
                    let moved = moved_key(panel, key, group);
                    ui.selected.insert(panel.id.into(), moved);
                }
            }
        }
        PresetEvent::Rename { key: PresetKey::Group(group), text, .. } => {
            // A subgroup preset's key starts with its folder's qualified path: a rename rewrites that prefix. So does
            // a Gradients panel top-level preset's, which is keyed by its group (the other panels' top-level presets
            // key by bare name, so they are not affected). The selection holds item keys only, so a preset whose bare
            // name equals the renamed group is not inside it (#23542 review).
            if let Some(selected) = ui.selected.get(panel.id).cloned()
                && selected.starts_with(&format!("{group}{SUBGROUP_SEP}"))
            {
                let text = if panel.id == GRADIENTS.id { gradient_component(text) } else { text.clone() };
                let renamed_group = match group.rfind(SUBGROUP_SEP) {
                    Some(at) => format!("{}{SUBGROUP_SEP}{}", &group[..at], text),
                    None => text.clone(),
                };
                let renamed = format!("{}{}", renamed_group, &selected[group.len()..]);
                ui.selected.insert(panel.id.into(), renamed);
            }
        }
        PresetEvent::Delete(PresetKey::Item(_)) | PresetEvent::Footer(PresetFooterEvent::Delete) => {
            ui.selected.remove(panel.id);
        }
        PresetEvent::Footer(PresetFooterEvent::NewGroup) => {
            let group = reply["group"].as_str().unwrap_or_default().to_string();
            PresetBrowser::request_rename(ctx, browser_id(panel), &PresetKey::Group(group));
        }
        PresetEvent::Footer(PresetFooterEvent::New) => {
            let name = new_shape.unwrap_or_else(|| reply.get("name").or(reply.get("pattern")).and_then(Value::as_str).unwrap_or_default().to_string());
            let name = if panel.id == GRADIENTS.id { gradient_item_key(reply["group"].as_str().unwrap_or_default(), &name) } else { name };
            ui.selected.insert(panel.id.into(), name.clone());
            if panel.id == SHAPES.id {
                // The selection keeps the new shape's outline, so a later reset of the library cannot move it to a
                // defined shape of the same name.
                ui.selected_shape_path = new_path;
            }
            if panel.id == GRADIENTS.id {
                ui.gradient_selection = Some(Selection::single(PresetKey::Item(name.clone())));
            } else if panel.id == SHAPES.id {
                set_shapes_selection(ctx, Selection::single(PresetKey::Item(name.clone())), Some(name.clone()));
            }
            if panel.rename_new {
                PresetBrowser::request_rename(ctx, browser_id(panel), &PresetKey::Item(name));
            }
        }
        _ => {}
    }
}

/// Opens the Patterns panel's folder holding the pattern `reply` names. `rows` are the browser's rows, whose first
/// folder is the one open by default.
fn open_pattern_folder(app: &mut PhotocraftApp, reply: &Value, rows: &[PresetKey]) {
    let Some(id) = reply["pattern"].as_str() else { return };
    let Some(group) = app.session.presets().pattern_groups.iter().find(|group| group.items.iter().any(|item| item == id)) else { return };
    let folder = PresetKey::Group(group.name.clone());
    let mut folders: Vec<PresetRow<PresetKey>> =
        rows.iter().filter(|key| matches!(key, PresetKey::Group(_))).map(|key| PresetRow::group(key.clone(), String::new(), 0)).collect();
    // A folder the New made is not among the rows yet; it comes after them.
    let at = folders.iter().position(|row| row.key == folder).unwrap_or_else(|| {
        folders.push(PresetRow::group(folder, String::new(), 0));
        folders.len() - 1
    });
    if let Some(state) = app.ui.presets_ui.browsers.get_mut(PATTERNS.id) {
        state.set_open(&folders, at, DefaultOpen::First, true);
    }
}

/// The panel key ([`shape_keys`]) and outline of the shape `shape.presets.new` added, as its `reply` names it: the last
/// shape of the first group of the reply's group name, which the command appends to. `None` when that is not a shape of
/// the reply's name.
fn new_shape_key(app: &PhotocraftApp, reply: &Value) -> Option<(String, photocraft_doc::vector::Path)> {
    let (name, group) = (reply["name"].as_str()?, reply["group"].as_str()?);
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let gi = groups.iter().position(|g| g.name == group)?;
    let ii = groups.get(gi)?.items.len().checked_sub(1)?;
    let path = groups.get(gi)?.items.get(ii).filter(|s| s.name == name)?.path.clone();
    let key = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session)).get(gi)?.get(ii).cloned()?;
    Some((key, path))
}

// ------------------------------------------------------------------ pattern picker

/// The library's patterns as swatches, in library order. The pattern picker and the dialogs' pattern lists show these
/// through [`pattern_source`].
pub(crate) fn pattern_swatches(app: &mut PhotocraftApp) -> Vec<Swatch> {
    held_patterns(app).iter().map(pattern_swatch).collect()
}

/// The presets of `swatches`: one row per pattern, keyed by its id, with its swatch and its name as the tooltip.
pub(crate) fn pattern_source(swatches: Vec<Swatch>) -> PresetSource<'static, String> {
    PresetSource::new(swatches, PresetFns::new(|swatches, env| swatch_rows(swatches, env)))
}

/// The rows of [`pattern_source`].
fn swatch_rows(swatches: &[Swatch], _: &Env) -> Vec<PresetRow<String>> {
    swatches
        .iter()
        .map(|swatch| {
            PresetRow::item(swatch.key.clone(), swatch.name.clone(), 0).tooltip(swatch.name.clone()).preview_face(ThumbAspect::SQUARE, swatch.face(0.0))
        })
        .collect()
}

/// The pattern picker's key in `PresetUi::browsers`, where its view and zoom are kept.
const PATTERN_PICKER: &str = "patternPicker";

/// Photoshop's pattern picker: a swatch of the library pattern `selected` (an id) that opens the library's swatches,
/// each named in its tooltip. Returns the id of a newly picked pattern.
pub(crate) fn pattern_picker(app: &mut PhotocraftApp, ui: &mut egui::Ui, selected: &str) -> Option<String> {
    pattern_picker_with_tip(app, ui, selected, None)
}

/// [`pattern_picker`] with `tip` as the swatch's tooltip when there is one.
pub(crate) fn pattern_picker_with_tip(app: &mut PhotocraftApp, ui: &mut egui::Ui, selected: &str, tip: Option<String>) -> Option<String> {
    const ID: &str = PATTERN_PICKER;
    let source = pattern_source(pattern_swatches(app));
    let closed = held_patterns(app).iter().find(|pattern| pattern.id == selected).and_then(closed_swatch);
    let mut value = Some(selected.to_string()).filter(|id| app.session.patterns.items.iter().any(|pattern| &pattern.id == id));
    let before = value.clone();
    let mut state = picker_state(&app.ui.presets_ui, ID);
    let mut picker = PresetPicker::new(tl!("Patterns"), Bind::bound(&mut value), &source, Bind::bound(&mut state));
    if let Some(swatch) = closed {
        picker = picker.face_thumb(swatch.face(0.0));
    }
    let _ = match tip {
        Some(tip) => picker.tooltip(tip).show(ui),
        None => picker.show(ui),
    };
    keep_picker_state(&mut app.ui.presets_ui, ID, state);
    value.filter(|picked| before.as_ref() != Some(picked))
}

// ------------------------------------------------------------------ gradient picker

/// The gradient picker's key in `PresetUi::browsers`, where its view and zoom are kept apart from the panel's.
const GRADIENT_PICKER: &str = "gradientPicker";
/// The key of the gradient fill task bar's picker in `PresetUi::browsers`: its own view, zoom and renames.
const GRADIENT_FILL_PICKER: &str = "gradientFillPicker";

/// The id of a gradient picker's browser (`key`: its key in `PresetUi::browsers`), which its renames name.
fn gradient_picker_browser(key: &str) -> egui::Id {
    egui::Id::unique(("preset-picker", key))
}

/// What a gradient picker picks for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum GradientPickerFor {
    /// The Gradient tool: a pick selects the gradient (`gradient.presets.select`) and the Gradients panel's selection
    /// follows.
    Tool,
    /// A gradient fill layer's task bar: a pick goes back to the caller and rings the picked preset, apart from the
    /// Gradients panel's selection, which it leaves alone.
    Fill(FillPicker),
}

/// The gradient fill layer a [`GradientPickerFor::Fill`] picker is for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FillPicker {
    /// The layer.
    pub layer: u64,
    /// The `gradient.presets.new` stops of its gradient (`stops`, `transparency`): New makes a preset of them.
    pub stops: Value,
}

/// Where a fill picker keeps the preset it rings for `layer`.
fn fill_ring_id(layer: u64) -> egui::Id {
    egui::Id::unique(("gradient-fill-picker-ring", layer))
}

/// Rings the gradient preset `name` of the top group `group` in the fill picker of `layer`.
pub(super) fn ring_fill_preset(app: &PhotocraftApp, layer: u64, group: &str, name: &str) {
    app.ctx().data_mut(|data| data.insert_temp(fill_ring_id(layer), gradient_item_key(group, name)));
}

/// A row of the gradient picker's gear menu, or its New button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum GradientGear {
    New,
    Rename,
    Delete,
    View(PickerView),
    AppendDefaults,
    Import,
    Export,
}

/// The gradient picker's toolbar: the gear menu, then the New button (#18646). `selected`: a gradient is selected,
/// which Rename, Delete and Export Selected Gradients act on.
fn gradient_gear(ui: &mut egui::Ui, view: PickerView, selected: bool) -> Option<GradientGear> {
    let label = tl!("Gradient Options").to_string();
    let gear = IconButton::new(IconId::new("settings")).label(label.clone()).tooltip(label.clone()).popup(PopupKind::Menu).show(ui);
    let new = tl!("New Gradient Preset…").to_string();
    let mut entries = vec![
        Entry::new(GradientGear::New, new.clone()),
        Entry::separator(),
        Entry::new(GradientGear::Rename, tl!("Rename Gradient…").to_string()).enabled(selected),
        Entry::new(GradientGear::Delete, tl!("Delete Gradient…").to_string()).enabled(selected),
        Entry::separator(),
    ];
    entries.extend(PickerView::ALL.map(|each| Entry::new(GradientGear::View(each), tl!(each.label()).to_string()).checked(each == view)));
    entries.extend([
        Entry::separator(),
        Entry::new(GradientGear::AppendDefaults, tl!("Append Default Gradients…").to_string()),
        Entry::new(GradientGear::Import, tl!("Import Gradients…").to_string()),
        Entry::new(GradientGear::Export, tl!("Export Selected Gradients…").to_string()).enabled(selected),
    ]);
    let picked = Menu::new(label).opened_by(&gear, Trigger::Press).pick(ui, &entries).picked;
    let add = IconButton::new(IconId::new("plus")).label(new.clone()).tooltip(new).show(ui).clicked();
    picked.or(add.then_some(GradientGear::New))
}

/// How a gradient picker in `view` shows its presets: the browser's view, its thumbnail zoom and its list rows. Small
/// Thumbnail is the browser's default zoom and Large Thumbnail twice it, as the reference's thumbnails are; the lists
/// take the Tool Presets list's rows, from the theme's sizes.
fn picker_look(view: PickerView, env: &Env) -> (PresetView, f64, PresetListStyle) {
    let small = THUMB_RANGE.default_value();
    let large = (2.0 * small).min(*THUMB_RANGE.range().end());
    match view {
        PickerView::TextOnly => (PresetView::List, small, PresetListStyle::TextOnly),
        PickerView::SmallThumbnail => (PresetView::Grid, small, PresetListStyle::Zoom),
        PickerView::LargeThumbnail => (PresetView::Grid, large, PresetListStyle::Zoom),
        PickerView::SmallList => (PresetView::List, small, tool_presets_rows_style(ToolPresetsListStyle::SmallList, env)),
        PickerView::LargeList => (PresetView::List, small, tool_presets_rows_style(ToolPresetsListStyle::LargeList, env)),
    }
}

/// The prompt tag of Append Default Gradients….
struct PendingAppendDefaultGradients;

/// Append Default Gradients…: asks first, then appends the default library (`gradient.presets.reset {"append":true}`).
fn ask_append_default_gradients(app: &mut PhotocraftApp) {
    let prompt = StandardPrompt::custom(tl!("Add the default gradients to the end of the gradient presets?").to_owned())
        .title(tl!("Append Default Gradients").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(PendingAppendDefaultGradients);
    if crate::dialogs::alerts::open_prompt(app, prompt).is_err() {
        crate::dialogs::alerts::report_error(app, tl!("Answer the open question first, then append the default gradients again."));
    }
}

/// Handles the Append Default Gradients… prompt: OK appends, Cancel changes nothing.
pub(crate) fn answer_append_default_gradients(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(PendingAppendDefaultGradients) = answer.take_tag::<PendingAppendDefaultGradients>() else { return false };
    if answer.choice == PromptChoice::Proceed {
        let _ = run(app, "gradient.presets.reset", json!({"append": true}));
    }
    true
}

/// Export Selected Gradients…: `name`'s preset as a `.grd` (`gradient.presets.exportGrd`), written where the save
/// dialog says, suggested under the preset's name.
fn export_selected_gradient(app: &mut PhotocraftApp, name: &str) {
    let Some(reply) = run(app, "gradient.presets.exportGrd", json!({"presets": [gradient_path(name)]})) else { return };
    let Some(bytes) = reply["data"].as_str().and_then(photocraft_engine::paint::tile::b64_decode) else {
        crate::dialogs::alerts::report_error(app, tl!("The gradients could not be exported."));
        return;
    };
    let count = reply["count"].as_u64().unwrap_or(1);
    let stem: String = gradient_parts(name).0.chars().filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect();
    let stem = if stem.trim().is_empty() { "Gradients" } else { stem.trim() };
    let picked = app.pick_save(&format!("{stem}.grd"), move |app, path| {
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        app.ui.status_error = false;
        app.ui.status = crate::i18n::fmt(
            &crate::i18n::trn(crate::i18n::current(), count, "Exported {n} gradient to {file}", "Exported {n} gradients to {file}"),
            &[("file", &crate::file_open::display_name(&path))],
        );
        Ok(json!({"path": path}))
    });
    if let Err(error) = picked
        && error != "cancelled"
    {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

/// The gradient preset picker, open at screen point `at` while `open` holds; every close writes `false`. It shows the
/// Gradients panel's presets in the panel's folders and order, Basics open, with a gear menu and a New button. A
/// click picks a gradient and keeps the picker open; a double click or Enter picks it and closes. Escape or a press
/// outside closes it and picks nothing. Renames, deletes and new presets run as the panel's do.
///
/// For the Gradient tool (`GradientPickerFor::Tool`) a pick selects the gradient (`gradient.presets.select`: no
/// history state, and the panel's selection follows). For a gradient fill layer's task bar (`GradientPickerFor::Fill`)
/// the picked preset's name is returned for the caller to apply, the picker rings it apart from the panel's selection,
/// and New asks for a name and makes a preset of the layer's gradient. Returns the name picked in this pass.
pub(crate) fn gradient_picker_at(app: &mut PhotocraftApp, ui: &mut egui::Ui, at: Pos2, open: &mut bool, target: &GradientPickerFor) -> Option<String> {
    let fill = match target {
        GradientPickerFor::Tool => None,
        GradientPickerFor::Fill(fill) => Some(fill),
    };
    let key = if fill.is_some() { GRADIENT_FILL_PICKER } else { GRADIENT_PICKER };
    let browser = gradient_picker_browser(key);
    let ring = fill.map(|fill| fill_ring_id(fill.layer));
    let current = |app: &PhotocraftApp, ui: &egui::Ui| match ring {
        Some(ring) => ui.data(|data| data.get_temp::<String>(ring)).map(PresetKey::Item),
        None => app.ui.presets_ui.selected.get(GRADIENTS.id).cloned().map(PresetKey::Item),
    };
    let set_current = |app: &mut PhotocraftApp, ui: &egui::Ui, name: String| match ring {
        Some(ring) => {
            ui.data_mut(|data| data.insert_temp(ring, name));
        }
        None => {
            app.ui.presets_ui.selected.insert(GRADIENTS.id.into(), name);
        }
    };
    let (names, inputs) = gradient_inputs(app);
    let source = gradient_source(inputs, gradient_thumb);
    let selected = current(app, ui);
    let mut value = selected.clone();
    let mut state = app.ui.presets_ui.browsers.get(key).cloned().unwrap_or_else(|| {
        let mut state = PresetState::new();
        state.zoom = THUMB_RANGE.default_value();
        state
    });
    // The gear menu's view sets the browser's view and zoom (#18646).
    let picker_view = app.ui.presets_ui.picker_views.get(key).copied().unwrap_or_default();
    let (view, zoom, list_style) = picker_look(picker_view, &Env::of(ui));
    state.view = view;
    state.zoom = zoom;
    let mut gear = None;
    let out = PresetPicker::new(tl!("Gradients"), Bind::bound(&mut value), &source, Bind::bound(&mut state))
        .cell_shape(CellShape::ratio(32, 18))
        .view(view)
        .list_style(list_style)
        .default_open(DefaultOpen::First)
        .thumb_range(THUMB_RANGE)
        .toolbar(true)
        .search(false)
        .tools(|ui: &mut egui::Ui| gear = gradient_gear(ui, picker_view, selected.is_some()).or(gear))
        .browser_id(browser)
        .keep_open()
        .at(at)
        .opened(Bind::bound(open))
        .show(ui);
    app.ui.presets_ui.browsers.insert(key.to_string(), state);
    let ctx = ui.ctx().clone();
    let mut picked = None;
    if let Some(PresetKey::Item(name)) = out.picked {
        if fill.is_some() {
            set_current(app, ui, name.clone());
            picked = Some(name);
        } else {
            // A picked row's key names its group (Group<sep>Preset), or a subgroup path (Parent<sep>Subgroup<sep>Preset)
            // for a legacy gradient; the engine command takes the preset name with that row path, as the panel's click
            // does (#23542), so a preset of a group appended later is not taken for the same name in an earlier one.
            if run(app, "gradient.presets.select", gradient_ref(json!({"applyToLayer": false}), &name)).is_some() {
                app.ui.presets_ui.gradient_selection = Some(Selection::single(PresetKey::Item(name.clone())));
                set_current(app, ui, name);
            }
        }
    }
    if !out.events.is_empty() {
        // A rename of the ringed preset keeps its ring.
        if ring.is_some() {
            for event in &out.events {
                if let PresetEvent::Rename { key: PresetKey::Item(from), text, .. } = event
                    && current(app, ui) == Some(PresetKey::Item(from.clone()))
                    && let Some(renamed) = renamed_row_key(from, &gradient_component(text), from, true, false)
                {
                    set_current(app, ui, renamed);
                }
            }
        }
        let keys: Vec<PresetKey> = source.rows(&ctx, &Env::of(ui)).iter().map(|row| row.key.clone()).collect();
        apply(app, &ctx, GRADIENTS, &names, &keys, out.events);
    }
    let selected = current(app, ui);
    match gear {
        Some(GradientGear::New) => match fill {
            // The layer's gradient asks for its name first, so Cancel adds nothing (#23451). The ringed row's key is
            // qualified for a legacy (subgroup) gradient: the dialog starts with its bare name.
            Some(fill) => {
                let name = match &selected {
                    Some(PresetKey::Item(key)) => gradient_parts(key).0,
                    _ => "Custom".to_string(),
                };
                let _ = super::preset_panels::new_gradient_preset::open(app, fill, name);
            }
            // The tool's new gradient opens its rename in the picker, not in the Gradients panel.
            None => {
                if let Some(reply) = run(app, &format!("{}.new", GRADIENTS.prefix), (GRADIENTS.new_params)())
                    && let Some(name) = reply.get("name").and_then(Value::as_str)
                {
                    let name = gradient_item_key(reply.get("group").and_then(Value::as_str).unwrap_or_default(), name);
                    set_current(app, ui, name.clone());
                    app.ui.presets_ui.gradient_selection = Some(Selection::single(PresetKey::Item(name.clone())));
                    PresetBrowser::request_rename(&ctx, browser, &PresetKey::Item(name));
                }
            }
        },
        Some(GradientGear::Rename) => {
            if let Some(key) = selected {
                PresetBrowser::request_rename(&ctx, browser, &key);
            }
        }
        Some(GradientGear::Delete) => match (ring, selected) {
            // The ringed preset, leaving the panel's selection alone unless it was that preset.
            (Some(ring), Some(PresetKey::Item(name))) => {
                if run(app, &format!("{}.edit", GRADIENTS.prefix), gradient_ref(json!({"action": "delete"}), &name)).is_some() {
                    ui.data_mut(|data| data.remove::<String>(ring));
                    if app.ui.presets_ui.selected.get(GRADIENTS.id) == Some(&name) {
                        app.ui.presets_ui.selected.remove(GRADIENTS.id);
                    }
                }
            }
            (Some(_), _) | (None, None) => {}
            // The picker's selected preset, which the panel's own selection may not be.
            (None, Some(key)) => apply(app, &ctx, GRADIENTS, &names, &[], vec![PresetEvent::Delete(key)]),
        },
        Some(GradientGear::View(view)) => {
            let (shown, zoom, _) = picker_look(view, &Env::of(ui));
            let state = app.ui.presets_ui.browsers.entry(key.to_string()).or_default();
            state.view = shown;
            state.zoom = zoom;
            if view == PickerView::default() {
                app.ui.presets_ui.picker_views.remove(key);
            } else {
                app.ui.presets_ui.picker_views.insert(key.to_string(), view);
            }
        }
        Some(GradientGear::AppendDefaults) => ask_append_default_gradients(app),
        Some(GradientGear::Export) => {
            if let Some(PresetKey::Item(name)) = selected {
                export_selected_gradient(app, &name);
            }
        }
        Some(GradientGear::Import) => {
            let loaded = app.pick_file_bytes_filtered(&["grd"], |app, name, bytes| match crate::preset_files_ui::open(app, &name, &bytes) {
                Some(result) => result.map(|()| Value::Null),
                None => Err(crate::i18n::fmt(tl!("{file} is not a gradient library (.grd)"), &[("file", &crate::file_open::display_name(&name))])),
            });
            if let Err(error) = loaded
                && error != "cancelled"
            {
                app.ui.status = error;
                app.ui.status_error = true;
            }
        }
        None => {}
    }
    picked
}

#[cfg(test)]
#[path = "shapes_drop_outside_tests.rs"]
mod shapes_drop_outside_tests;
#[cfg(test)]
#[path = "shapes_drop_transform_tests.rs"]
mod shapes_drop_transform_tests;
#[cfg(test)]
#[path = "styles_panel_right_click_tests.rs"]
mod styles_panel_right_click_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "shapes_drop_stroke_tests.rs"]
mod shapes_drop_stroke_tests;

#[cfg(test)]
#[path = "preset_browser/custom_shape_duplicate_tests.rs"]
mod custom_shape_duplicate_tests;
#[cfg(test)]
#[path = "shapes_drop_history_tests.rs"]
mod shapes_drop_history_tests;

#[cfg(test)]
#[path = "preset_browser/pattern_new_after_selection_tests.rs"]
mod pattern_new_after_selection_tests;

#[cfg(test)]
#[path = "preset_browser/custom_shape_key_after_append_tests.rs"]
mod custom_shape_key_after_append_tests;

#[cfg(test)]
#[path = "shape_picker_groups_tests.rs"]
mod shape_picker_groups_tests;

#[cfg(test)]
#[path = "shape_panel_groups_tests.rs"]
mod shape_panel_groups_tests;

#[cfg(test)]
#[path = "tool_presets_delete_confirm_tests.rs"]
mod tool_presets_delete_confirm_tests;

#[cfg(test)]
#[path = "tool_presets_keys_after_click_tests.rs"]
mod tool_presets_keys_after_click_tests;

#[cfg(test)]
#[path = "tool_presets_row_tooltip_tests.rs"]
mod tool_presets_row_tooltip_tests;

#[cfg(test)]
#[path = "tool_presets_row_menu_tests.rs"]
mod tool_presets_row_menu_tests;

#[cfg(test)]
#[path = "tool_presets_row_icon_tests.rs"]
mod tool_presets_row_icon_tests;

#[cfg(test)]
#[path = "tool_presets_columns_tests.rs"]
mod tool_presets_columns_tests;

#[cfg(test)]
#[path = "preset_panels/tool_presets_highlight_tests.rs"]
mod tool_presets_highlight_tests;

#[cfg(test)]
#[path = "preset_panels/tool_presets_new_dialog_tests.rs"]
mod tool_presets_new_dialog_tests;

#[cfg(test)]
#[path = "preset_panels/tool_presets_prompt_yes_tests.rs"]
mod tool_presets_prompt_yes_tests;

#[cfg(test)]
#[path = "preset_panels/tool_preset_sets_tests.rs"]
mod tool_preset_sets_tests;

#[cfg(test)]
#[path = "gradients_panel_thumbnail_tests.rs"]
mod gradients_panel_thumbnail_tests;

#[cfg(test)]
#[path = "gradients_panel_double_click_tests.rs"]
mod gradients_panel_double_click_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "preset_browser/custom_shape_picker_tests.rs"]
mod custom_shape_picker_tests;

#[cfg(test)]
#[path = "tool_presets_inline_rename_empty_tests.rs"]
mod tool_presets_inline_rename_empty_tests;

#[cfg(test)]
#[path = "tool_presets_double_click_tests.rs"]
mod tool_presets_double_click_tests;

#[cfg(test)]
#[path = "pattern_thumbnail_shape_tests.rs"]
mod pattern_thumbnail_shape_tests;

#[cfg(test)]
#[path = "pattern_drop_tests.rs"]
mod pattern_drop_tests;

#[cfg(test)]
#[path = "pattern_double_click_tests.rs"]
mod pattern_double_click_tests;
