//! The Brushes panel (`brushes` registry body) on the framework's `BrushesPanel`, and the rows
//! and the event mapping the Brush Preset picker shares: rows in the engine's panel order, and one
//! mapping from preset events to `brush.presets.*` and `tools.setBrush`.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use craft::behavior::{EditEvent, EditEvents, GesturePhase, Selection, SelectionChange, SelectionModel as _};
use craft::draw::ui::brush_presets::{BrushCardParts, BrushPick, BrushRowPaint, BrushesPanel, brush_row};
use craft::keymap::Mods;
use craft::theme::Srgba;
use craft::ui::contract::{Bind, MemoProps, MemoView, Outbox, PlainData, ReorderMove, Tracked, bind_tracked};
use craft::ui::dialog::Alert;
use craft::ui::patterns::presets::{PresetBrowser, PresetEvent, PresetFns, PresetFooterEvent, PresetRow, PresetSource, PresetState, PresetView};
use craft::ui::primitives::textures::TextureCache;
use craft::ui::primitives::{ContentPainterCx, FacePaint, IconSpec};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Env;
use craft::ui::text::RangeAlert;
use craft::ui::value_drag::SliderScale;
use egui::{ColorImage, Pos2, Rect, Vec2, pos2};
use photocraft_engine::brush_key_cmds::panel_layout;
use photocraft_engine::brush_preset_cmds::{MAX_FOLDER_DEPTH, nth_index, occurrence_of};
use photocraft_engine::paint::{BrushPreset, MAX_BRUSH_SIZE, TipShape};
use photocraft_engine::{BrushSettings, FollowedPreset};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{UNGROUPED, commit_keyed};
use crate::PhotocraftApp;
use crate::brush_preview;
use crate::state::Tool;
use crate::theme::Tokens;

/// What a row of the brush lists is: a preset, or a group (`folder` empty) or a folder of a group.
/// One type serves all three because their names can be equal. `group` is the group's name as the
/// engine stores it on its presets (empty for the ungrouped).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, MemoProps, PlainData)]
pub(crate) enum BrushKey {
    /// A preset, by name.
    Preset(String),
    /// A later preset with the name of one before it (Define Brush Preset can append one): `nth` counts the earlier
    /// ones, as `tools.setBrush`'s `presetOccurrence` does. Its own key, so two rows never share an id.
    Duplicate {
        /// The shared name.
        name: String,
        /// How many presets of that name come before it in the engine's order (1 or more).
        nth: usize,
    },
    /// A group or a folder inside one.
    Folder {
        /// The group.
        group: String,
        /// The folder path inside it; empty for the group itself.
        folder: Vec<String>,
    },
}

impl BrushKey {
    /// Whether the list still has this row: the group or folder holds a preset, or a preset has exactly this name.
    fn shown_in(&self, presets: &[BrushPreset]) -> bool {
        match self {
            Self::Folder { group, folder } => last_in_group(presets, group, folder).is_some(),
            _ => self.preset_in(presets).is_some_and(|p| self.preset_name().is_some_and(|(name, _)| p.name == name)),
        }
    }

    /// The key of the `nth` preset called `name` (0: the first).
    pub(crate) fn preset(name: &str, nth: usize) -> Self {
        if nth == 0 { Self::Preset(name.to_string()) } else { Self::Duplicate { name: name.to_string(), nth } }
    }

    /// A preset key's name and occurrence; `None` for a group or folder.
    pub(crate) fn preset_name(&self) -> Option<(&str, usize)> {
        match self {
            Self::Preset(name) => Some((name, 0)),
            Self::Duplicate { name, nth } => Some((name, *nth)),
            Self::Folder { .. } => None,
        }
    }

    /// Where the preset is in the library; `None` for a group or folder.
    fn index_in(&self, presets: &[BrushPreset]) -> Option<usize> {
        let (name, nth) = self.preset_name()?;
        nth_index(presets, name, nth)
    }

    /// The preset of the key; `None` for a group or folder.
    pub(crate) fn preset_in<'a>(&self, presets: &'a [BrushPreset]) -> Option<&'a BrushPreset> {
        presets.get(self.index_in(presets)?)
    }
}

fn group_label(p: &BrushPreset) -> &str {
    if p.group.is_empty() { UNGROUPED } else { &p.group }
}

/// The display name of a built-in brush preset: its English name through the translation system.
/// `None` for any other name (a user's preset). Only what is shown is translated: a preset is
/// found, stored and exported by its English name (`BrushKey::Preset`, the `.abr` and preset files),
/// so files stay portable between languages.
pub(super) fn builtin_name(name: &str) -> Option<&str> {
    Some(match name {
        "Hard Round" => tl!("Hard Round"),
        "Soft Round" => tl!("Soft Round"),
        "Hard Round Fine" => tl!("Hard Round Fine"),
        "Soft Round Large" => tl!("Soft Round Large"),
        "Hard Round Pressure Size" => tl!("Hard Round Pressure Size"),
        "Soft Round Pressure Size" => tl!("Soft Round Pressure Size"),
        "Hard Round Pressure Opacity" => tl!("Hard Round Pressure Opacity"),
        "Soft Round Pressure Opacity" => tl!("Soft Round Pressure Opacity"),
        "Hard Round Pressure Opacity and Flow" => tl!("Hard Round Pressure Opacity and Flow"),
        "Soft Round Pressure Opacity and Flow" => tl!("Soft Round Pressure Opacity and Flow"),
        "Airbrush Soft" => tl!("Airbrush Soft"),
        "Airbrush Pressure Flow" => tl!("Airbrush Pressure Flow"),
        "Calligraphy Flat" => tl!("Calligraphy Flat"),
        "Hard Pencil" => tl!("Hard Pencil"),
        "Soft Pencil" => tl!("Soft Pencil"),
        "Wearing Pencil" => tl!("Wearing Pencil"),
        "Chalk" => tl!("Chalk"),
        "Charcoal" => tl!("Charcoal"),
        "Pastel" => tl!("Pastel"),
        "Wax Crayon" => tl!("Wax Crayon"),
        "Dry Bristle" => tl!("Dry Bristle"),
        "Rake" => tl!("Rake"),
        "Watercolor Wet Edges" => tl!("Watercolor Wet Edges"),
        "Watercolor Wash" => tl!("Watercolor Wash"),
        "Watercolor Salt" => tl!("Watercolor Salt"),
        "Watercolor Detail" => tl!("Watercolor Detail"),
        "Ink Pen" => tl!("Ink Pen"),
        "Oil Bristle" => tl!("Oil Bristle"),
        "Gouache Flat" => tl!("Gouache Flat"),
        "Ink Wash Sponge" => tl!("Ink Wash Sponge"),
        "Spatter" => tl!("Spatter"),
        "Stipple" => tl!("Stipple"),
        "Confetti" => tl!("Confetti"),
        "Foliage" => tl!("Foliage"),
        "Grass" => tl!("Grass"),
        "Sparkle" => tl!("Sparkle"),
        "Sponge Texture" => tl!("Sponge Texture"),
        "Canvas Texture" => tl!("Canvas Texture"),
        "Halftone Dots" => tl!("Halftone Dots"),
        "Dual Grain" => tl!("Dual Grain"),
        _ => return None,
    })
}

/// The display name of a built-in preset group, as [`builtin_name`]; `None` for a user's group.
pub(super) fn builtin_group(name: &str) -> Option<&str> {
    Some(match name {
        "General Brushes" => tl!("General Brushes"),
        "Dry Media Brushes" => tl!("Dry Media Brushes"),
        "Wet Media Brushes" => tl!("Wet Media Brushes"),
        "Special Effects Brushes" => tl!("Special Effects Brushes"),
        _ => return None,
    })
}

/// What the panel shows for a preset: a built-in's translated name, any other name as it is.
pub(crate) fn preset_label(p: &BrushPreset) -> &str {
    if p.builtin { builtin_name(&p.name).unwrap_or(&p.name) } else { &p.name }
}

/// Does the group `label` hold a built-in preset? Only such a group is a built-in group; a user's
/// group that happens to share a built-in group's name is shown as typed.
pub(super) fn group_holds_builtin(presets: &[BrushPreset], label: &str) -> bool {
    presets.iter().any(|p| p.builtin && group_label(p) == label)
}

/// What the panel shows for a group: a built-in group's translated name, any other as it is.
fn group_display<'a>(presets: &[BrushPreset], label: &'a str) -> &'a str {
    if group_holds_builtin(presets, label) { builtin_group(label).unwrap_or(label) } else { label }
}

/// The folder path of `p`, cut at the depth the engine keeps.
fn path_of(p: &BrushPreset) -> &[String] {
    &p.folder[..p.folder.len().min(MAX_FOLDER_DEPTH)]
}

/// The group's name as its first preset stores it: presets saved without a group and presets
/// grouped under [`UNGROUPED`] share one group.
fn group_raw<'a>(presets: &'a [BrushPreset], p: &BrushPreset) -> &'a str {
    let label = group_label(p);
    presets.iter().find(|q| group_label(q) == label).map_or("", |q| q.group.as_str())
}

/// The group or folder that holds the preset `p`.
fn parent_of(presets: &[BrushPreset], p: &BrushPreset) -> BrushKey {
    BrushKey::Folder { group: group_raw(presets, p).to_string(), folder: path_of(p).to_vec() }
}

/// The last preset, in library order, that the group row `group` and `folder` shows (the folder's subfolders included);
/// `None` once no preset is left in it. The row is found by the group's label, so it stays when the preset whose stored
/// group named it is gone and another that shares the label (presets without a group, and [`UNGROUPED`]) is left.
pub(crate) fn last_in_group<'a>(presets: &'a [BrushPreset], group: &str, folder: &[String]) -> Option<&'a BrushPreset> {
    let label = if group.is_empty() { UNGROUPED } else { group };
    presets.iter().rfind(|p| group_label(p) == label && path_of(p).starts_with(folder))
}

/// The parts the Brushes panel's rows show: a list shows tip, size, stroke and name; a grid the tips
/// with their sizes.
pub(crate) fn parts_of(view: PresetView) -> BrushCardParts {
    match view {
        PresetView::List => BrushCardParts::default(),
        _ => {
            let mut parts = BrushCardParts::default();
            parts.name = false;
            parts.stroke = false;
            parts.tip = true;
            parts
        }
    }
}

fn picture(cx: &ContentPainterCx, rect: Rect, key: impl Hash + 'static, image: impl FnOnce() -> ColorImage) {
    let texture = TextureCache::texture(cx.painter.ctx(), key, image);
    cx.picture(texture, rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), 0.0);
}

/// How one preset paints its tip and its stroke; the framework texture store caches both by signature. Both
/// signatures are taken here, once per build of the rows, so a paint only reads them.
fn paint_of(b: &BrushSettings) -> BrushRowPaint {
    let brush = b.clone();
    let stroke_sig = brush_preview::preview_sig(b);
    let stroke = FacePaint::new(stroke_sig, move |cx, rect| {
        let color = Tokens::get(cx.painter.ctx()).text;
        let size = [rect.width().round().clamp(1.0, 1024.0) as usize, rect.height().round().clamp(1.0, 1024.0) as usize];
        picture(cx, rect, ("brushes-stroke", stroke_sig, size, color), || brush_preview::stroke_image(&brush, size, color));
    });
    BrushRowPaint::new(tip_paint(&b.tip, (b.hardness, b.angle, b.roundness)), stroke)
}

/// How the engine draws `tip` with the falloff, angle and roundness `shape` (a sampled tip's shape) in the theme's text
/// colour: a preset's thumbnail and the Brush Preset chip's current tip.
pub(crate) fn tip_paint(tip: &TipShape, shape: (f32, f32, f32)) -> FacePaint {
    let tip = tip.clone();
    let tip_key = brush_preview::tip_sig(&tip, shape.0, shape.1, shape.2, (false, false));
    FacePaint::new(tip_key, move |cx, rect| {
        let color = Tokens::get(cx.painter.ctx()).text;
        picture(cx, rect, ("brushes-tip", tip_key, color), || brush_preview::tip_image(&tip, shape, 36, color));
    })
}

/// [`tip_paint`] as the Pencil stamps the tip. The picture has the pixels it covers on the screen, on their grid, so no
/// scaling softens its edge.
pub(crate) fn pencil_tip_paint(tip: &TipShape, (angle, roundness): (f32, f32)) -> FacePaint {
    let tip = tip.clone();
    let tip_key = brush_preview::tip_sig(&tip, 1.0, angle, roundness, (false, false));
    // Apart from the smooth picture of the same tip.
    let mut face_key = DefaultHasher::new();
    ("pencil", tip_key).hash(&mut face_key);
    FacePaint::new(face_key.finish(), move |cx, rect| {
        let color = Tokens::get(cx.painter.ctx()).text;
        let ppp = cx.pixels_per_point();
        let side = (rect.width().min(rect.height()) * ppp).round().clamp(2.0, 512.0);
        let min = ((rect.center() - Vec2::splat(side / ppp / 2.0)).to_vec2() * ppp).round() / ppp;
        let rect = Rect::from_min_size(min.to_pos2(), Vec2::splat(side / ppp));
        picture(cx, rect, ("brushes-pencil-tip", tip_key, side as u32, color), || {
            brush_preview::pencil_tip_image(&tip, (angle, roundness), side as u32, color)
        });
    })
}

/// The presets of the brush lists: every preset of `presets` in the engine's panel order, each row showing the card
/// `parts`. The rows are built once per presets revision and parts.
pub(crate) fn brush_source(presets: &Tracked<Arc<Vec<BrushPreset>>>, parts: BrushCardParts) -> PresetSource<'_, BrushKey> {
    PresetSource::new((presets, parts), PresetFns::new(brush_rows))
}

/// The rows of [`brush_source`].
fn brush_rows(input: &(&Tracked<Arc<Vec<BrushPreset>>>, BrushCardParts), env: &Env) -> Vec<PresetRow<BrushKey>> {
    preset_rows(input.0.as_slice(), env, input.1)
}

/// The rows of every preset in the engine's panel order (the order `,` and `.` step through): a
/// group row before the first preset of each group and each folder, with its count.
pub(crate) fn preset_rows(presets: &[BrushPreset], env: &Env, parts: BrushCardParts) -> Vec<PresetRow<BrushKey>> {
    let mut counts: std::collections::HashMap<(&str, &[String]), usize> = std::collections::HashMap::new();
    for p in presets {
        let path = path_of(p);
        for k in 0..=path.len() {
            *counts.entry((group_label(p), &path[..k])).or_default() += 1;
        }
    }
    // Which of the presets sharing a name each one is, in the engine's order (as `presetOccurrence` counts).
    let nth: Vec<usize> = presets.iter().enumerate().map(|(i, p)| presets[..i].iter().filter(|q| q.name.eq_ignore_ascii_case(&p.name)).count()).collect();
    let mut rows = Vec::with_capacity(presets.len());
    let mut group: Option<&str> = None;
    let mut raw = "";
    let mut open: Vec<&String> = Vec::new();
    for (i, p) in panel_layout(presets).into_iter().filter_map(|i| presets.get(i).map(|p| (i, p))) {
        let label = group_label(p);
        if group != Some(label) {
            group = Some(label);
            raw = group_raw(presets, p);
            open.clear();
            let count = counts.get(&(label, &[][..])).copied().unwrap_or(0);
            rows.push(PresetRow::group(BrushKey::Folder { group: raw.to_string(), folder: Vec::new() }, group_display(presets, label), 0).count(count));
        }
        let path = path_of(p);
        let common = open.iter().zip(path).take_while(|(a, b)| ***a == **b).count();
        open.truncate(common);
        for (k, name) in path.iter().enumerate().skip(common) {
            open.push(name);
            let count = counts.get(&(label, &path[..=k])).copied().unwrap_or(0);
            rows.push(PresetRow::group(BrushKey::Folder { group: raw.to_string(), folder: path[..=k].to_vec() }, name.as_str(), k + 1).count(count));
        }
        let mut row = brush_row(
            BrushKey::preset(&p.name, nth.get(i).copied().unwrap_or(0)),
            preset_label(p).to_string(),
            path.len() + 1,
            f64::from(p.brush.size),
            parts,
            env,
            &paint_of(&p.brush),
        );
        row.trailing.extend(color_chip(p));
        rows.push(row);
    }
    rows
}

/// The id of the Brushes panel's list, by which [`follow_selection`] names it.
fn list_id() -> egui::Id {
    egui::Id::unique("brushes-panel-list")
}

/// The presets that share their name with another, by name and occurrence. Moving or deleting one changes the
/// occurrences of the others, so their keys name other presets then.
pub(crate) fn shared_names(presets: &[BrushPreset]) -> Vec<(String, usize)> {
    let mut count: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let nth: Vec<usize> = presets
        .iter()
        .map(|p| {
            let seen = count.entry(p.name.to_ascii_lowercase()).or_default();
            *seen += 1;
            *seen - 1
        })
        .collect();
    let shared = |p: &BrushPreset| count.get(&p.name.to_ascii_lowercase()).is_some_and(|n| *n > 1);
    presets.iter().zip(nth).filter(|(p, _)| shared(p)).map(|(p, nth)| (p.name.clone(), nth)).collect()
}

/// Keeps the panel's selection on the presets the user selected when their keys change: after a library edit changed
/// their occurrences, so that Delete cannot act on a namesake, and after a rename (#27161).
pub(crate) fn follow_selection(ctx: &egui::Context, followed: &[FollowedPreset]) {
    let key = |(name, nth): &(String, usize)| BrushKey::preset(name, *nth);
    let moves = followed.iter().filter(|f| f.now.as_ref() != Some(&f.noted)).map(|f| (key(&f.noted), f.now.as_ref().map(key))).collect();
    PresetBrowser::rekey_selection(ctx, list_id(), moves);
}

/// The chip of the foreground colour a preset stores (Include Color), at the end of its list row, and the chip's
/// name, which the row's accessible description reads (#28238). `None` for a preset that leaves the colour alone.
fn color_chip(p: &BrushPreset) -> Option<(IconSpec<'static>, String)> {
    let [r, g, b, _] = p.brush.color;
    let color = Srgba::rgb(r, g, b);
    p.captures.color.then(|| (IconSpec::swatch(color), format!("{} {}", tl!("Color"), color.to_hex())))
}

/// The current preset's row: only while a preset of that name exists, so a deleted preset does not stay picked.
pub(crate) fn current_key(tools: &photocraft_engine::ToolState) -> Option<BrushKey> {
    let name = tools.current_preset.as_deref()?;
    let nth = tools.current_preset_occurrence;
    tools.presets.iter().filter(|p| p.name.eq_ignore_ascii_case(name)).nth(nth).map(|p| BrushKey::preset(&p.name, nth))
}

/// [`current_key`] once the current preset has loaded, for the place of a new preset: until then a preset in the list may
/// only share its name.
pub(crate) fn loaded_current_key(tools: &photocraft_engine::ToolState) -> Option<BrushKey> {
    tools.current_preset_index().and_then(|_| current_key(tools))
}

/// Every input of the Brushes panel's view: the presets and the brush size it shows, and its own list state.
#[derive(MemoProps)]
struct BrushesProps<'a> {
    presets: &'a Tracked<Arc<Vec<BrushPreset>>>,
    current: Option<BrushKey>,
    diameter: f64,
    /// The current tool has a brush size; without one the Size row is greyed and empty.
    sized: bool,
    /// A preset can be made from the current tool; without it the footer's New is greyed.
    can_create: bool,
    state: &'a mut Tracked<PresetState<BrushKey>>,
    out: Outbox<'a, BrushesEvent>,
}

/// What a run of the Brushes panel's view reports.
enum BrushesEvent {
    /// The Size field's edits.
    Size(EditEvents<f64>),
    /// The picks, with every row's key in list order (a reorder is placed by them).
    Picks(Vec<BrushPick<BrushKey>>, Vec<BrushKey>),
    /// A size typed past 1..5000 and clamped: the range alert.
    OutOfRange(RangeAlert),
    /// Size text that is not a number, refused on Enter: the invalid-number alert.
    NotANumber,
}

/// Runs the panel's picks in order, New last: the new preset goes where the panel's selection is. The footer's bin
/// names the selected presets the list shows, so the bare event means that none of those is selected (#27488). The
/// browser does not say whether it left out one in a closed group or outside the search.
fn run_panel_picks(app: &mut PhotocraftApp, picks: Vec<BrushPick<BrushKey>>, rows: &[BrushKey]) {
    let none_selected = picks.iter().any(|pick| matches!(pick, BrushPick::List(PresetEvent::Footer(PresetFooterEvent::Delete))));
    let new = picks.iter().any(|pick| matches!(pick, BrushPick::NewPreset));
    for pick in &picks {
        note_selection(app, pick);
    }
    run_picks(app, picks.into_iter().filter(|pick| !matches!(pick, BrushPick::NewPreset)).collect(), rows);
    if none_selected {
        let state = &app.ui.brushes_panel;
        app.ui.status = if state.filtering() || !closed_groups(state).is_empty() {
            tl!("No brush shown in the list is selected. Show the brush to delete and select it first.").to_string()
        } else {
            tl!("Select the brush to delete first.").to_string()
        };
    }
    if new {
        let place = panel_selection(app).items.pop();
        let _ = crate::brush_preset_dialog::open_at(app, None, place);
    }
}

/// The `brushes` registry body: the Size field over the presets, in a list or a grid. A memoized view: it runs when the
/// presets, the current preset, the size or its list state change, or when input reaches it.
pub(crate) fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    // A library edit since the frame began (the control channel's) is followed before the changed rows show.
    if app.session.tools.followed_presets.iter().any(|f| f.now.as_ref() != Some(&f.noted)) {
        crate::brush_picker::note_recent(app);
    }
    // Another current preset takes the panel's selection over, and so does the current one once the rows selected are
    // gone: for good, so a preset that later takes such a row's key does not take the selection back.
    let presets = &app.session.tools.presets;
    if app
        .ui
        .brushes_selection
        .as_ref()
        .is_some_and(|(of, held)| *of != current_key(&app.session.tools) || (!held.items.is_empty() && !held.items.iter().any(|key| key.shown_in(presets))))
    {
        app.ui.brushes_selection = None;
    }
    let revision = app.ui.brushes_panel.revision();
    let mut sent = Vec::new();
    // One pass without the current preset: the browser forgets the outline it kept, and the next pass takes the
    // current preset's. A sizing pass keeps nothing the browser holds, so it leaves the request for the pass that does.
    let reselect = !ui.is_sizing_pass() && std::mem::take(&mut app.ui.brushes_reselect);
    if reselect {
        ui.ctx().request_repaint();
    }
    let props = BrushesProps {
        presets: &app.session.tools.presets,
        current: current_key(&app.session.tools).filter(|_| !reselect),
        diameter: f64::from(app.session.tools.brush.size),
        sized: crate::paint_mouse::has_brush_picker(app.ui.tool),
        can_create: crate::paint_mouse::has_brush_preset(app),
        state: &mut app.ui.brushes_panel,
        out: Outbox::new(&mut sent),
    };
    let _ = MemoView::new("brushes", props, show_panel).show(ui);
    if app.ui.brushes_panel.revision() != revision {
        persist_view(app);
    }
    for event in sent {
        match event {
            BrushesEvent::Size(events) => {
                for event in &events {
                    set_size(app, event);
                }
            }
            BrushesEvent::Picks(picks, keys) => run_panel_picks(app, picks, &keys),
            BrushesEvent::OutOfRange(alert) => crate::tools::option_cells::range_alert(app, ui, &alert),
            BrushesEvent::NotANumber => {
                let _ = crate::dialogs::alerts::show(app, Alert::new(tl!("PhotoCraft"), tl!("The value entered is not a valid number.")));
            }
        }
    }
}

/// What the Brushes panel shows as selected: the current preset, until the user selects another row without picking a
/// preset (a group, or a preset by its right-click) or a search clears it.
fn panel_selection(app: &PhotocraftApp) -> Selection<BrushKey> {
    let presets = app.session.tools.presets.as_slice();
    let current = current_key(&app.session.tools);
    if let Some((of, held)) = &app.ui.brushes_selection
        && *of == current
    {
        let mut shown = held.clone();
        shown.items.retain(|key| key.shown_in(presets));
        // Rows that are gone give the outline back to the current preset; a cleared selection stays clear.
        if held.items.is_empty() || !shown.items.is_empty() {
            return shown;
        }
    }
    loaded_current_key(&app.session.tools).map(Selection::single).unwrap_or_default()
}

/// Gives the outline back to the current preset: the panel's own selection is dropped and the browser's kept outline
/// with it. For a preset that is made or deleted while the panel's key for the current preset stays as it is.
pub(crate) fn reset_selection(app: &mut PhotocraftApp) {
    app.ui.brushes_selection = None;
    app.ui.brushes_reselect = true;
}

/// Follows the panel's own selection, which it reports as changes (#28236). A Shift range between two presets also
/// holds the group and folder rows it crosses, which the user did not select: they are taken out of the selection, here
/// and in the browser, so that Delete and a drag see the presets alone. A range that ends on a header keeps that header
/// and the ones it crosses for now, and the next range from a preset to a preset takes them out. Only a click or a Ctrl/Cmd click on a header selects a
/// group.
fn note_selection(app: &mut PhotocraftApp, pick: &BrushPick<BrushKey>) {
    if let BrushPick::List(PresetEvent::Selection(change)) = pick {
        let mut selection = panel_selection(app);
        let headers = range_headers(&selection, &app.ui.brushes_ranged, change);
        let ended = range_end_headers(change);
        selection.apply(change.clone());
        if !headers.is_empty() {
            selection.items.retain(|key| !headers.contains(key));
            PresetBrowser::rekey_selection(app.ctx(), list_id(), headers.into_iter().map(|key| (key, None)).collect());
        }
        // A toggle leaves the other rows as they were; any other change names the whole selection anew.
        match change {
            SelectionChange::Toggle(key) => app.ui.brushes_ranged.retain(|ranged| ranged != key),
            _ => app.ui.brushes_ranged = ended,
        }
        app.ui.brushes_selection = Some((current_key(&app.session.tools), selection));
    }
}

/// The group and folder rows that a `Set` from a preset to a header holds: a Shift range that ends on a group or folder
/// row holds that row and every header it crosses. The user reached them by a range, so none of them is a pick of that
/// header.
fn range_end_headers(change: &SelectionChange<BrushKey>) -> Vec<BrushKey> {
    let SelectionChange::Set(keys) = change else { return Vec::new() };
    let (Some(first), Some(last)) = (keys.first(), keys.last()) else { return Vec::new() };
    if keys.len() > 1 && first.preset_name().is_some() && last.preset_name().is_none() {
        keys.iter().filter(|key| key.preset_name().is_none()).cloned().collect()
    } else {
        Vec::new()
    }
}

/// The group and folder rows that `change` adds in the middle of a range from a preset to a preset: the rows between
/// the ends of a `Set`, except those the selection `held` holds because the user picked them. A `Set` takes its first
/// key as the anchor and its last as the lead. A header in `ranged` was held only because an earlier range ended on it.
/// A click on a header, a Ctrl/Cmd click and a range that starts or ends at a header hold the rows the user picked, so
/// none of them is named.
fn range_headers(held: &Selection<BrushKey>, ranged: &[BrushKey], change: &SelectionChange<BrushKey>) -> Vec<BrushKey> {
    let SelectionChange::Set(keys) = change else { return Vec::new() };
    let is_preset = |key: Option<&BrushKey>| key.is_some_and(|key| key.preset_name().is_some());
    if !is_preset(keys.first()) || !is_preset(keys.last()) {
        return Vec::new();
    }
    keys.iter().filter(|key| key.preset_name().is_none() && (!held.contains(key) || ranged.contains(key))).cloned().collect()
}

/// The preference key of the Brushes panel's remembered view. It stays in the preferences: [`crate::dialogs`] does not
/// move it into the framework's memory, where [`restore_view`] would not find it.
pub(crate) const VIEW_PREF: &str = "brushesPanel";

/// Remembers the Brushes panel's view across launches (#23603): list or grid, the zoom and the groups opened or closed.
/// The search text is not kept.
pub(crate) fn persist_view(app: &mut PhotocraftApp) {
    let mut kept = (*app.ui.brushes_panel).clone();
    kept.filter.clear();
    let Ok(value) = serde_json::to_value(&kept) else { return };
    if app.session.prefs().dialogs.get(VIEW_PREF) != Some(&value) {
        app.session.prefs.remember(|p| {
            p.dialogs.insert(VIEW_PREF.into(), value);
        });
    }
}

/// Restores the Brushes panel's remembered view at launch; a missing or unreadable one keeps the default.
pub(crate) fn restore_view(app: &mut PhotocraftApp) {
    let Some(saved) = app.session.prefs().dialogs.get(VIEW_PREF).cloned() else { return };
    match crate::state::brushes_saved(saved) {
        Ok(state) => app.ui.brushes_panel = state,
        Err(err) => log::warn!("Preferences: ignoring the remembered Brushes panel view: {err}"),
    }
}

/// The Brushes panel's view. As in the reference application, Delete and Backspace leave the presets alone and go on to
/// the document (#17650): presets are deleted through the row menu and the bin. A double click on a preset's or a group's
/// name renames it in place (#17655).
fn show_panel(props: &mut BrushesProps<'_>, ui: &mut egui::Ui) {
    let source = brush_source(props.presets, parts_of(props.state.view));
    let mut panel = BrushesPanel::new(tl!("Brushes"), &source, bind_tracked!(props.state), Bind::bound(&mut props.diameter), f64::from(MAX_BRUSH_SIZE))
        .import(true)
        .browser_id(list_id())
        .delete_keys(false)
        .label_double_click_rename(true)
        .select_groups(true)
        .size_available(props.sized)
        .new_available(props.can_create)
        .size_scale(SliderScale::custom(size_track_position, size_at_track))
        .settings(true);

    if let Some(current) = props.current.clone() {
        panel = panel.selected(current);
    }
    let out = panel.show(ui);
    props.out.send(BrushesEvent::Size(out.diameter.events));
    if let Some(alert) = out.size_out_of_range {
        props.out.send(BrushesEvent::OutOfRange(alert));
    }
    if out.size_rejected {
        props.out.send(BrushesEvent::NotANumber);
    }
    if !out.picks.is_empty() {
        let keys = source.rows(ui.ctx(), &Env::of(ui)).iter().map(|row| row.key.clone()).collect();
        props.out.send(BrushesEvent::Picks(out.picks, keys));
    }
}

/// The Size slider's track as the reference application measures it: (track fraction, pixels), close to linear up to
/// about 200 px at three quarters and steep only in the last quarter (#17651). The Brush Preset picker's slider has
/// the same track; its points at 80, 90 and 95 % (#25069) place the steep end.
const SIZE_TRACK: [(f64, f64); 9] =
    [(0.0, 1.0), (0.25, 51.0), (0.5, 100.0), (0.75, 197.0), (0.8, 275.0), (0.875, 437.0), (0.9, 480.0), (0.95, 2165.0), (1.0, 5000.0)];

/// Whether the measured track fits `min..=max`; another range keeps a log track.
fn measured_track(min: f64, max: f64) -> bool {
    min == SIZE_TRACK[0].1 && max == SIZE_TRACK[SIZE_TRACK.len() - 1].1
}

/// The size at `t` along the measured track: linear between its points, and evenly growing ratios in the last span so
/// its steep end does not jump by hundreds of pixels per step.
pub(crate) fn size_at_track(t: f64, min: f64, max: f64) -> f64 {
    if !measured_track(min, max) {
        return min * (max / min).powf(t);
    }
    let t = t.clamp(0.0, 1.0);
    for (n, pair) in SIZE_TRACK.windows(2).enumerate() {
        let ((t0, v0), (t1, v1)) = (pair[0], pair[1]);
        if t <= t1 {
            let f = (t - t0) / (t1 - t0);
            return if n == SIZE_TRACK.len() - 2 { v0 * (v1 / v0).powf(f) } else { v0 + f * (v1 - v0) };
        }
    }
    max
}

/// Where `size` sits along the measured track: the inverse of [`size_at_track`].
pub(crate) fn size_track_position(size: f64, min: f64, max: f64) -> f64 {
    if !measured_track(min, max) {
        return (size / min).ln() / (max / min).ln();
    }
    let size = size.clamp(min, max);
    for (n, pair) in SIZE_TRACK.windows(2).enumerate() {
        let ((t0, v0), (t1, v1)) = (pair[0], pair[1]);
        if size <= v1 {
            let f = if n == SIZE_TRACK.len() - 2 { (size / v0).ln() / (v1 / v0).ln() } else { (size - v0) / (v1 - v0) };
            return t0 + f * (t1 - t0);
        }
    }
    1.0
}

/// One edit event of the Size field as a `tools.setBrush`: a gesture's events share a journal key,
/// a `Set` is a step of its own, `Begin` changes nothing.
fn set_size(app: &mut PhotocraftApp, event: &EditEvent<f64>) {
    let Some(&size) = event.landed() else { return };
    let before = (*app.session.tools.brush).clone();
    let mut after = before.clone();
    after.size = size as f32;
    commit_keyed(app, &before, &after, crate::history_keys::coalesce("brush", event));
}

/// The one mapping from the framework's picks to commands, for the Brushes panel and the Brush
/// Preset picker. `OpenSettings` is the picker's own. A Delete on several selected presets comes as one pick for each; the
/// user is asked once for all of them (#27161). The bin in the Brushes panel's footer names the selected presets the same
/// way. A Shift range across a group's header is kept free of the header ([`note_selection`]), but a selection that was
/// made before it, or by another route, may still hold groups and folders beside the presets. The user selected only
/// the presets then, and the question names only them: the groups and folders of such a batch stay. A batch of groups
/// alone is run as each one asks. The picker's bin is the bare event, whatever is picked there, and does nothing.
pub(crate) fn run_picks(app: &mut PhotocraftApp, picks: Vec<BrushPick<BrushKey>>, rows: &[BrushKey]) {
    let deleted: Vec<BrushKey> = picks.iter().filter_map(deleted_preset).cloned().collect();
    let several = deleted.len() > 1;
    let presets_named = !deleted.is_empty();
    if several {
        crate::dialogs::delete_brush_group_alert::ask_presets(app, deleted);
    }
    for pick in picks {
        match pick {
            pick if several && deleted_preset(&pick).is_some() => {}
            pick if presets_named && deleted_group(&pick).is_some() => {}
            BrushPick::Select(key) => apply_events(app, vec![PresetEvent::select(key, Mods::default())], rows),
            BrushPick::Activate(key) => apply_events(app, vec![PresetEvent::activate(key, Mods::default())], rows),
            BrushPick::List(event) => apply_events(app, vec![event], rows),
            BrushPick::NewPreset => {
                let _ = crate::brush_preset_dialog::open(app, None);
            }
            BrushPick::Import => {
                let _ = crate::preset_files_ui::import_brushes(app);
            }
            BrushPick::OpenSettings => {
                let ctx = app.ctx().clone();
                if let Err(e) = crate::menus::invoke(app, &ctx, "window.panel.brushSettings", serde_json::json!({"show": true})) {
                    app.ui.status = e;
                    app.ui.status_error = true;
                }
            }
            _ => {}
        }
    }
}

/// The preset a Delete pick names; `None` for any other pick and for a group's Delete.
fn deleted_preset(pick: &BrushPick<BrushKey>) -> Option<&BrushKey> {
    match pick {
        BrushPick::List(PresetEvent::Delete(key)) => key.preset_name().map(|_| key),
        _ => None,
    }
}

/// The group or folder a Delete pick names; `None` for any other pick and for a preset's Delete.
fn deleted_group(pick: &BrushPick<BrushKey>) -> Option<&BrushKey> {
    match pick {
        BrushPick::List(PresetEvent::Delete(key @ BrushKey::Folder { .. })) => Some(key),
        _ => None,
    }
}

/// The drag `mv` of a preset without the groups and folders a selection holds beside the presets: they stay
/// where they are, and so do the presets in them that were not dragged. The drop's position counts the rows left once
/// all of `mv.keys` are out, so it is counted again over the rows left without the presets alone: the dragged presets
/// land before the row that followed the drop. `None` when the grabbed row is not a preset or the drag holds no group.
fn presets_only(presets: &[BrushPreset], rows: &[BrushKey], mv: &ReorderMove<BrushKey>) -> Option<ReorderMove<BrushKey>> {
    if mv.key.preset_name().is_none() || mv.keys.iter().all(|key| key.preset_name().is_some()) {
        return None;
    }
    let left = |keys: &[BrushKey]| rows.iter().filter(|k| !keys.iter().any(|m| *k == m || inside(presets, k, m))).collect::<Vec<_>>();
    let next = left(&mv.keys).get(mv.to).copied();
    let mut only = mv.clone();
    only.keys.retain(|key| key.preset_name().is_some());
    let rest = left(&only.keys);
    only.to = next.and_then(|next| rest.iter().position(|k| *k == next)).unwrap_or(rest.len());
    Some(only)
}

/// The one mapping from preset events to commands. `rows` are the keys shown, in order, which a
/// reorder's position counts in. Errors go to the status line.
pub(crate) fn apply_events(app: &mut PhotocraftApp, events: Vec<PresetEvent<BrushKey>>, rows: &[BrushKey]) {
    for event in events {
        let _ = apply_event(app, event, rows);
    }
}

/// Runs one preset event's command, as [`apply_events`] does, and says whether it failed (the error is on the status
/// line too), for a caller whose next step needs the pick to have landed.
pub(crate) fn apply_event(app: &mut PhotocraftApp, event: PresetEvent<BrushKey>, rows: &[BrushKey]) -> Result<(), String> {
    if let PresetEvent::Delete(BrushKey::Folder { group, folder }) = &event
        && folder.is_empty()
        && let Some(preset) = app.session.tools.presets.iter().find(|p| p.group == *group)
    {
        let label = group_display(&app.session.tools.presets, group_label(preset)).to_owned();
        crate::dialogs::delete_brush_group_alert::ask(app, group, &label);
        return Ok(());
    }
    // A drag of a preset moves the presets in it: the headers of a range stay where they are.
    let mut reorder = None;
    if let PresetEvent::Reorder(edit) = &event
        && matches!(edit.phase(), Some(GesturePhase::Commit) | None)
        && let Some(grabbed) = edit.value()
    {
        let only = presets_only(app.session.tools.presets.as_slice(), rows, grabbed);
        let mv = only.as_ref().unwrap_or(grabbed);
        if mv.keys.len() > 1 && mv.keys.iter().all(|key| key.preset_name().is_some()) {
            return move_together(app, mv, rows).inspect_err(|e| app.ui.status = e.clone());
        }
        if only.is_some() {
            let state = &app.ui.brushes_panel;
            reorder = Some(reorder_command(app.session.tools.presets.as_slice(), mv, rows, state.view == PresetView::Grid, &closed_groups(state)));
        }
    }
    let Some((id, params)) = reorder.unwrap_or_else(|| command_of(app, event, rows)) else { return Ok(()) };
    if id == "tools.setBrush"
        && let Some(name) = params.get("preset").and_then(Value::as_str)
    {
        brush_tool_for_pick(app, name);
    }
    match app.run(id, params) {
        Ok(reply) => {
            // The panel's own selection holds a deleted row by name and occurrence, which a same-named preset takes over.
            // A top-level group is deleted by its prompt, which resets it too.
            if matches!(id, "brush.presets.delete" | "brush.presets.deleteGroup") {
                reset_selection(app);
            }
            if id == "brush.presets.move" {
                announce_move(app, &reply);
            }
            Ok(())
        }
        Err(e) => {
            app.ui.status = e.clone();
            Err(e)
        }
    }
}

/// Moves several selected presets dragged as one: the first lands where the drop says, as a single one does, and each
/// other one right after it, in the order the panel showed them. A refused move stops there; the error says how many
/// moved before it.
fn move_together(app: &mut PhotocraftApp, mv: &ReorderMove<BrushKey>, rows: &[BrushKey]) -> Result<(), String> {
    let presets = app.session.tools.presets.as_slice();
    // Where the presets are in the library, which each move shifts.
    let mut at: Vec<usize> = mv.keys.iter().filter_map(|key| key.index_in(presets)).collect();
    let Some(first) = mv.keys.first() else { return Ok(()) };
    let state = &app.ui.brushes_panel;
    let mut lead = mv.clone();
    lead.key = first.clone();
    let Some((id, mut params)) = reorder_command(presets, &lead, rows, state.view == PresetView::Grid, &closed_groups(state)) else { return Ok(()) };
    let mut last = Value::Null;
    let mut landed = 0;
    let mut refused = None;
    for n in 0..at.len() {
        let from = at[n];
        if n > 0 {
            let presets = app.session.tools.presets.as_slice();
            let (Some(moved), Some(before)) = (presets.get(from), presets.get(at[n - 1])) else { break };
            let ahead = presets.iter().take(at[n - 1]).enumerate().filter(|(i, p)| *i != from && p.group == before.group).count();
            params = preset_params(&moved.name, occurrence_of(presets, from));
            params["group"] = json!(before.group);
            params["folder"] = json!(before.folder);
            params["index"] = json!(ahead + 1);
        }
        match app.run(id, params.clone()) {
            Ok(reply) => last = reply,
            Err(error) => {
                refused = Some(error);
                break;
            }
        }
        landed += 1;
        let Some(to) = moved_index(app, &last) else { break };
        for (k, place) in at.iter_mut().enumerate() {
            if k == n {
                *place = to;
            } else {
                *place -= usize::from(*place > from);
                *place += usize::from(*place >= to);
            }
        }
    }
    if landed > 0 {
        announce_moved_together(app, &last, landed);
    }
    match refused {
        None => Ok(()),
        Some(error) if landed == 0 => Err(error),
        Some(error) => {
            let went = crate::i18n::trn(crate::i18n::current(), landed as u64, "{n} brush preset was moved.", "{n} brush presets were moved.");
            Err(format!("{error} {went}"))
        }
    }
}

/// Where the preset a `brush.presets.move` reply names is in the library.
fn moved_index(app: &PhotocraftApp, reply: &Value) -> Option<usize> {
    let nth = reply["occurrence"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
    nth_index(app.session.tools.presets.as_slice(), reply["name"].as_str()?, nth)
}

/// Says where a moved preset now is, in its group and place, through the live region: a drag or a stacking key moves
/// a row the focus may not follow, and a move into another group can take it out of view. `reply` is the move's, which
/// names the preset.
fn announce_move(app: &PhotocraftApp, reply: &Value) {
    let presets = app.session.tools.presets.as_slice();
    let Some((name, moved)) = reply["name"].as_str().zip(moved_index(app, reply)) else { return };
    let parent = parent_of(presets, &presets[moved]);
    let BrushKey::Folder { group, folder } = &parent else { return };
    let position = panel_layout(presets).into_iter().filter(|&i| presets.get(i).is_some_and(|p| parent_of(presets, p) == parent)).position(|i| i == moved);
    let Some(position) = position else { return };
    let place = place_name(group, folder);
    let position = (position + 1).to_string();
    announce(
        app.ctx(),
        crate::i18n::fmt(tl!("{name} moved to {group}, position {position}."), &[("name", name), ("group", place), ("position", &position)]),
        Politeness::Polite,
    );
}

/// Says how many presets a drag moved together and where they now are. `reply` is the last move's, which names the
/// group and folder.
fn announce_moved_together(app: &PhotocraftApp, reply: &Value, count: usize) {
    let Some(group) = reply["group"].as_str() else { return };
    let folder = Vec::<String>::deserialize(&reply["folder"]).unwrap_or_default();
    let said = crate::i18n::trn(crate::i18n::current(), count as u64, "{n} brush preset moved to {group}.", "{n} brush presets moved to {group}.");
    announce(app.ctx(), crate::i18n::fmt(&said, &[("group", place_name(group, &folder))]), Politeness::Polite);
}

/// The name of the folder `folder` of `group`, or of the group itself when that is empty.
fn place_name<'a>(group: &'a str, folder: &'a [String]) -> &'a str {
    folder.last().map_or(if group.is_empty() { UNGROUPED } else { group }, String::as_str)
}

/// Picking a preset with a tool that has no brush (#17653) first makes the painting tool used last
/// current (#28240), so the preset lands in a tool that can paint with it, as the reference
/// application does; the Brush where there is none to return to ([`tool_for_pick`]). A tool that
/// already has the options-bar brush chip keeps it and takes the preset as before. The switch adds no
/// History state: it changes no document, and the pick stays the one journaled command.
///
/// Two picks do not switch: one naming a preset that is not in the list, because `tools.setBrush`
/// refuses it and promises a failed pick leaves the brush state intact, and one with no slot on the
/// toolbar for either tool. It reads `app.ui.tool` and not `tool_memory::selected`: only the panel and
/// the picker call this, both from a click in the Brushes panel or its picker, where no spring-loaded
/// or pen-eraser tool is held.
fn brush_tool_for_pick(app: &mut PhotocraftApp, name: &str) {
    if crate::paint_mouse::has_brush_picker(app.ui.tool) || !app.session.tools.presets.iter().any(|p| p.name.eq_ignore_ascii_case(name)) {
        return;
    }
    let Some(tool) = tool_for_pick(app) else { return };
    crate::tool_memory::select(app, tool);
    crate::paint_mouse::sync_tool_brush(app);
}

/// The tool a preset picked without a brush tool goes to: the painting tool used last, which still owns
/// the live brush (`UiState::brush_tool`, the Brush until another is used), else the Brush. None when
/// neither has a slot: a tool hidden in Extra Tools is not there to switch to, as in #18237.
///
/// The healing brushes, Remove, Background Eraser, Color Replacement, Adjustment Brush and the
/// selection brushes own a brush too, but the reference was not measured after them: the Brush, as before.
fn tool_for_pick(app: &PhotocraftApp) -> Option<Tool> {
    let last = Some(app.ui.brush_tool).filter(|tool| {
        matches!(
            tool,
            Tool::Pencil
                | Tool::MixerBrush
                | Tool::Eraser
                | Tool::CloneStamp
                | Tool::PatternStamp
                | Tool::HistoryBrush
                | Tool::ArtHistoryBrush
                | Tool::Blur
                | Tool::Sharpen
                | Tool::Smudge
                | Tool::Dodge
                | Tool::Burn
                | Tool::Sponge
        )
    });
    let toolbar = app.session.prefs().toolbar.layout().toolbar;
    let shown = |tool: &Tool| toolbar.iter().flatten().any(|name| Tool::from_name(name) == Some(*tool));
    last.into_iter().chain([Tool::Brush]).find(shown)
}

/// `tools.setBrush`'s params picking the `nth` preset called `name`; the occurrence only for a later one of a name.
fn set_brush_preset(name: &str, nth: usize) -> Value {
    let mut p = json!({ "preset": name });
    if nth > 0 {
        p["presetOccurrence"] = json!(nth);
    }
    p
}

/// The brush preset commands' params naming the `nth` preset called `name`; the occurrence only for a later one.
pub(crate) fn preset_params(name: &str, nth: usize) -> Value {
    let mut p = json!({ "name": name });
    if nth > 0 {
        p["occurrence"] = json!(nth);
    }
    p
}

fn command_of(app: &PhotocraftApp, event: PresetEvent<BrushKey>, rows: &[BrushKey]) -> Option<(&'static str, Value)> {
    let presets = app.session.tools.presets.as_ref();
    match event {
        PresetEvent::Select { key, .. } if key.preset_name().is_some() => {
            let (name, nth) = key.preset_name()?;
            Some(("tools.setBrush", set_brush_preset(name, nth)))
        }
        // The double click's first click already picked it.
        PresetEvent::Activate { key, .. } if key.preset_name().is_some() => {
            let (name, nth) = key.preset_name()?;
            let tools = &app.session.tools;
            let current = tools.current_preset.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(name)) && tools.current_preset_occurrence == nth;
            (!current).then(|| ("tools.setBrush", set_brush_preset(name, nth)))
        }
        PresetEvent::Rename { key, text: typed, .. } => {
            let text = typed.trim().to_string();
            match key {
                BrushKey::Preset(_) | BrushKey::Duplicate { .. } => {
                    let (name, nth) = key.preset_name()?;
                    // `typed` too: a name with a space at an end, committed unchanged, is not a rename.
                    if text.is_empty() || text == name || typed == name {
                        return None;
                    }
                    let mut p = preset_params(name, nth);
                    p["newName"] = json!(text);
                    Some(("brush.presets.rename", p))
                }
                BrushKey::Folder { group, folder } => {
                    let old = folder.last().unwrap_or(&group);
                    if text.is_empty() || text == *old {
                        return None;
                    }
                    let mut p = json!({ "group": group, "newName": text });
                    if !folder.is_empty() {
                        p["folder"] = json!(folder);
                    }
                    Some(("brush.presets.renameGroup", p))
                }
            }
        }
        PresetEvent::Delete(BrushKey::Folder { group, folder }) => {
            let mut p = json!({ "group": group });
            if !folder.is_empty() {
                p["folder"] = json!(folder);
            }
            Some(("brush.presets.deleteGroup", p))
        }
        PresetEvent::Delete(key) => key.preset_name().map(|(name, nth)| ("brush.presets.delete", preset_params(name, nth))),
        PresetEvent::MoveTo { key, group: BrushKey::Folder { group, folder }, .. } => {
            let (name, nth) = key.preset_name()?;
            let mut p = preset_params(name, nth);
            p["group"] = json!(group);
            p["folder"] = json!(folder);
            Some(("brush.presets.move", p))
        }
        // A drag is applied once, on its commit (or as a single `Set`).
        PresetEvent::Reorder(edit) if matches!(edit.phase(), Some(GesturePhase::Commit) | None) => {
            let state = &app.ui.brushes_panel;
            reorder_command(presets, edit.value()?, rows, state.view == PresetView::Grid, &closed_groups(state))
        }
        _ => None,
    }
}

/// The closed groups of the Brushes panel, which hide their rows. Only this panel reorders (the picker has no drag). A
/// search opens every group.
fn closed_groups(state: &PresetState<BrushKey>) -> Vec<BrushKey> {
    if state.filtering() { Vec::new() } else { state.toggled.iter().cloned().collect() }
}

/// Whether `k` is `root` or lies inside it.
fn inside(presets: &[BrushPreset], k: &BrushKey, root: &BrushKey) -> bool {
    let at = match k {
        BrushKey::Folder { .. } => Some(k.clone()),
        BrushKey::Preset(_) | BrushKey::Duplicate { .. } => k.preset_in(presets).map(|p| parent_of(presets, p)),
    };
    at.is_some_and(|at| within(&at, root))
}

/// Whether the folder `at` is the folder `root` or lies inside it.
fn within(at: &BrushKey, root: &BrushKey) -> bool {
    let (BrushKey::Folder { group, folder }, BrushKey::Folder { group: g, folder: f }) = (at, root) else { return false };
    group == g && folder.starts_with(f)
}

/// Where the preset `moved`, dropped at `to` among the `remaining` rows (every row in panel order, the moved ones out),
/// lands: the folder, and the index `brush.presets.move` takes, which counts the presets of the whole group in the
/// engine's order (`None`: the folder's end). `parent` is the folder the list names; the `grid` names none (#17658),
/// and a list drop without one (a top-level gap between groups) moves nothing, as before. The rows inside a `closed`
/// group are hidden, and the browser places a drop after them.
///
/// The row shown before the drop decides: after a group or folder header (open or closed) the preset goes first in it;
/// after a preset it goes after that preset, or before the preset shown next when that one is in an outer folder, so a
/// drop on a tile lands beside that tile and not in the folder above it. With no parent and no preset next, it goes
/// to the end of the folder of the preset before it.
pub(super) fn drop_place(
    presets: &[BrushPreset],
    moved: &BrushKey,
    remaining: &[&BrushKey],
    to: usize,
    parent: Option<&BrushKey>,
    grid: bool,
    closed: &[BrushKey],
) -> Option<(BrushKey, Option<usize>)> {
    if parent.is_none() && !grid {
        return None;
    }
    let hidden = |k: &BrushKey| closed.iter().any(|c| c != k && inside(presets, k, c));
    let to = to.min(remaining.len());
    let shown_before = remaining[..to].iter().rposition(|k| !hidden(k))?;
    let next = remaining[to..].iter().find(|k| !hidden(k));
    let dest = match (parent, remaining[shown_before], next) {
        (Some(parent), _, _) => parent.clone(),
        (None, folder @ BrushKey::Folder { .. }, _) => folder.clone(),
        (None, _, Some(after)) if after.preset_name().is_some() => parent_of(presets, after.preset_in(presets)?),
        (None, before, _) => parent_of(presets, before.preset_in(presets)?),
    };
    let header = remaining[..to].iter().rposition(|k| **k == dest)?;
    // Right after the destination's own header the preset goes first, even past the hidden rows of a closed one.
    let from = if header == shown_before { header + 1 } else { to };
    let anchor = remaining[from..].iter().take_while(|k| inside(presets, k, &dest)).find_map(|k| k.index_in(presets));
    // One header can show two stored groups (presets saved without a group and in "My Brushes"), and the engine counts
    // the index in one of them: the anchor's, which the moved preset joins. An append joins the group of the folder's
    // last preset in the engine's order, subfolders included (the panel can show a subfolder above a preset stored after
    // its first one), so it lands after that one.
    let moved = moved.index_in(presets)?;
    let others = || presets.iter().enumerate().filter(|(i, _)| *i != moved);
    let BrushKey::Folder { group: header_group, folder } = &dest else { return None };
    let Some(anchor) = anchor else {
        let last = others().rfind(|(_, p)| within(&parent_of(presets, p), &dest)).map(|(_, p)| &p.group);
        return Some((BrushKey::Folder { group: last.unwrap_or(header_group).clone(), folder: folder.clone() }, None));
    };
    let group = &presets.get(anchor)?.group;
    let index = others().filter(|(_, p)| p.group == *group).position(|(i, _)| i == anchor)?;
    Some((BrushKey::Folder { group: group.clone(), folder: folder.clone() }, Some(index)))
}

/// The command of a reorder. `to` counts the rows left once the moved ones (a moved folder with
/// its presets) are taken out; the rows inside a `closed` group are hidden. The `grid` gives no parent.
fn reorder_command(presets: &[BrushPreset], mv: &ReorderMove<BrushKey>, rows: &[BrushKey], grid: bool, closed: &[BrushKey]) -> Option<(&'static str, Value)> {
    let remaining: Vec<&BrushKey> = rows.iter().filter(|k| !mv.keys.iter().any(|m| *k == m || inside(presets, k, m))).collect();
    let to = mv.to.min(remaining.len());
    match &mv.key {
        key @ (BrushKey::Preset(_) | BrushKey::Duplicate { .. }) => {
            let (BrushKey::Folder { group, folder }, index) = drop_place(presets, key, &remaining, to, mv.parent.as_ref(), grid, closed)? else {
                return None;
            };
            let (name, nth) = key.preset_name()?;
            let mut p = preset_params(name, nth);
            p["group"] = json!(group);
            p["folder"] = json!(folder);
            if let Some(index) = index {
                p["index"] = json!(index);
            }
            Some(("brush.presets.move", p))
        }
        BrushKey::Folder { group, folder } => {
            let tail = &remaining[to..];
            let mut p = json!({ "group": group });
            if !folder.is_empty() {
                p["folder"] = json!(folder);
            }
            let held_by = folder.split_last().map(|(_, up)| BrushKey::Folder { group: group.clone(), folder: up.to_vec() });
            match mv.parent.as_ref() {
                None => {
                    let before = tail.iter().find_map(|k| match k {
                        BrushKey::Folder { group, folder } if folder.is_empty() => Some(group.clone()),
                        _ => None,
                    });
                    if folder.is_empty() {
                        p["before"] = json!(before);
                    } else {
                        // A nested folder goes out to the top level.
                        p["into"] = json!({});
                        if let Some(before) = before {
                            p["before"] = json!(before);
                        }
                    }
                }
                Some(parent @ BrushKey::Folder { group: pg, folder: pf }) => {
                    let before = tail.iter().find_map(|k| match k {
                        BrushKey::Folder { group, folder } if group == pg && folder.len() == pf.len() + 1 && folder.starts_with(pf) => folder.last().cloned(),
                        _ => None,
                    });
                    if held_by.as_ref() == Some(parent) {
                        p["before"] = json!(before);
                    } else {
                        p["into"] = json!({ "group": pg, "folder": pf });
                        if let Some(before) = before {
                            p["before"] = json!(before);
                        }
                    }
                }
                Some(_) => return None,
            }
            Some(("brush.presets.moveGroup", p))
        }
    }
}

#[cfg(test)]
#[path = "brushes_bin_button_tests.rs"]
mod brushes_bin_button_tests;
#[cfg(test)]
#[path = "brushes_delete_group_confirm_tests.rs"]
mod brushes_delete_group_confirm_tests;
#[cfg(test)]
#[path = "brushes_multi_select_tests.rs"]
mod brushes_multi_select_tests;
#[cfg(test)]
#[path = "brushes_new_preset_place_tests.rs"]
mod brushes_new_preset_place_tests;
#[cfg(test)]
#[path = "brushes_settings_tab_tests.rs"]
mod brushes_settings_tab_tests;
#[cfg(test)]
#[path = "brushes_size_alert_tests.rs"]
mod brushes_size_alert_tests;
#[cfg(test)]
#[path = "brushes_size_curve_tests.rs"]
mod brushes_size_curve_tests;
#[cfg(test)]
#[path = "brushes_size_disabled_tests.rs"]
mod brushes_size_disabled_tests;
#[cfg(test)]
#[path = "color_chip_tests.rs"]
mod color_chip_tests;
