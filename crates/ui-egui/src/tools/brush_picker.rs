//! Photoshop's Brush Preset picker host. The framework's `BrushPresetPicker` draws the popover and the closed field;
//! this file gives it the app's rows, brush values and gear rows and maps what it reports back to the engine.
//!
//! Two places show the same picker through one build path ([`PickerInput`]): the canvas, where a right-click opens
//! it at a point ([`show_at`], opened by [`open`]), and the options bar, where the closed field opens it
//! ([`show_field`]). Every brush edit is a journaled `tools.setBrush` command, one per gesture.

use std::sync::Arc;

use craft::behavior::{Codec, EditEvents, NumberCodec};
use craft::draw::ui::brush_presets::{
    BrushCardPart, BrushCardParts, BrushPick, BrushPickerSettings, BrushPickerState, BrushPickerValues, BrushPresetPicker, BrushPresetPickerOutput,
    GearSection, RecentBrush, RecentTool,
};
use craft::draw::ui::brush_settings::TipAngle;
use craft::keymap::Mods;
use craft::ui::buttons::{Button, IconButton, ToggleButton};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, MemoProps, MemoView, Outbox, Props as _, SaveKey, Show as _, TooltipSpec, Tracked, bind_tracked, tooltip};
use craft::ui::patterns::presets::{CellShape, PresetBrowser, PresetEvent, PresetRow, PresetRowMenu, PresetSource, PresetState, PresetView};
use craft::ui::runtime::env::Env;
use craft::ui::text::RangeAlert;
use craft::ui::value_drag::SliderScale;
use photocraft_engine::paint::{BrushPreset, MAX_BRUSH_SIZE, TipShape};
use photocraft_engine::{BrushSettings, RoleModel};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::brush_panel::brushes::{BrushKey, apply_event, brush_source, current_key, run_picks, size_at_track, size_track_position, tip_paint};
use crate::brush_panel::{brush_patch, commit_keyed};
use crate::state::{Tool, ToolOptions};

/// Everything one pass of the picker reads from the app, built once so the canvas popup and the bar field show the same
/// thing.
pub(crate) struct PickerInput<'a> {
    source: PresetSource<'a, BrushKey>,
    /// The presets showing the tip alone: the recent row's tiles.
    recent: PresetSource<'a, BrushKey>,
    current: Option<BrushKey>,
    values: BrushPickerValues,
    tip: &'a TipShape,
    face: BrushFace,
}

/// What the picker shows of the brush besides its tip: the head's values and the tip picture's shape.
#[derive(Clone, Copy, MemoProps)]
struct BrushFace {
    size: f32,
    hardness: f32,
    angle: f32,
    roundness: f32,
}

impl BrushFace {
    fn of(brush: &BrushSettings) -> Self {
        Self { size: brush.size, hardness: brush.hardness, angle: brush.angle, roundness: brush.roundness }
    }
}

impl<'a> PickerInput<'a> {
    /// The presets of `presets` with the card `parts`, `current` picked, and the brush's `tip` and `face`.
    fn new(presets: &'a Tracked<Arc<Vec<BrushPreset>>>, tip: &'a TipShape, face: BrushFace, current: Option<BrushKey>, parts: BrushCardParts) -> Self {
        let round = *tip == TipShape::Round;
        let mut values = BrushPickerValues::new(f64::from(face.size), round.then_some(f64::from(face.hardness)))
            .with_tip(TipAngle::new(f64::from(face.angle), f64::from(face.roundness)));
        // A sampled tip greys Hardness and offers its own size back (#25078): the larger side of its bitmap, as Brush
        // Tip Shape's Size row restores.
        if let Some((w, h)) = tip.bitmap_size() {
            values = values.with_sampled(f64::from(w.max(h)));
        }
        Self { source: brush_source(presets, parts), recent: brush_source(presets, tip_only()), current, values, tip, face }
    }

    /// The Selection Brush's input (#16848): its head is Size and Hardness alone, with no tip widget (no angle or
    /// roundness), whatever tip the brush holds. Its field opens the compact form, without the presets.
    fn size_and_hardness(mut self) -> Self {
        self.values = BrushPickerValues::new(f64::from(self.face.size), Some(f64::from(self.face.hardness)));
        self
    }

    /// Every row's key, in list order, in the scope of `ui`.
    fn keys(&self, ui: &egui::Ui) -> Vec<BrushKey> {
        self.source.rows(ui.ctx(), &Env::of(ui)).iter().map(|r| r.key.clone()).collect()
    }

    /// The framework picker over this input and the picker's view `state`.
    pub(crate) fn picker<'p>(&'p mut self, state: Bind<'p, BrushPickerState<BrushKey>>) -> BrushPresetPicker<'p, BrushKey> {
        BrushPresetPicker::new(tl!("Brush Preset"), Bind::bound(&mut self.current), &self.source, state, self.values)
            .max_diameter(f64::from(MAX_BRUSH_SIZE))
            // The Brushes panel's measured track (#17651), so the picker's Size slider reaches 100 px at its middle
            // too (#25069).
            .size_scale(SliderScale::custom(size_track_position, size_at_track))
            .close_on_enter(true)
            .import()
            .gear_rows(gear_rows)
            .resizable(SaveKey::new("photocraft.brush_picker"))
            .tip(tip_paint(self.tip, (self.face.hardness, self.face.angle, self.face.roundness)))
            .recent_source(&self.recent)
    }
}

/// The size the picker opened from the options bar's chip has before the user resizes it, in points.
const CHIP_POPUP_SIZE: egui::Vec2 = egui::vec2(280.0, 360.0);

/// The card parts of the recent row's tiles: the tip alone, whatever the presets below show.
fn tip_only() -> BrushCardParts {
    BrushCardParts::ALL.set(BrushCardPart::Name, false).set(BrushCardPart::Stroke, false)
}

/// Notes the brush in use in the picker's recent row, once per frame, so a preset chosen anywhere (the picker, the
/// Brushes panel, a key, the control channel) joins it with the size it is used at and the painting tool it is used
/// in (#25077); a deleted preset leaves it. A tool without a brush picker notes nothing, nor does a tool whose brush
/// is not loaded yet (a toolbar switch loads it later in the frame), so the outgoing tool's brush is not noted under
/// the new tool. The size is noted as used, fractions too; the row rounds it for display. The state is written only
/// when it changes, so the picker's views replay at rest.
pub(crate) fn note_recent(app: &mut PhotocraftApp) {
    let tools = &app.session.tools;
    let tool = app.ui.tool;
    let owns_brush = crate::paint_mouse::has_brush_picker(tool) && app.ui.brush_tool == tool;
    let current = current_key(tools)
        .filter(|_| owns_brush)
        .map(|key| RecentBrush::new(key).size(f64::from(tools.brush.size)).tool(RecentTool::new(tool.id(), tl!(tool.label()), crate::icons::tool_icon(tool))));
    let exists = |key: &BrushKey| key.preset_name().is_some_and(|(name, nth)| tools.presets.iter().filter(|p| p.name == name).nth(nth).is_some());
    let ctx = app.ctx().clone();
    let pointer = ctx.pointer_hover_pos();
    let on_recent_row =
        ctx.data(|data| data.get_temp::<egui::Rect>(recent_row_rect_id()).is_some_and(|rect| pointer.is_some_and(|point| rect.contains(point))));
    let mut held = ctx.data_mut(|data| data.get_temp::<Vec<RecentBrush<BrushKey>>>(recent_row_held_id()).unwrap_or_default());
    if on_recent_row {
        if let Some(entry) = current {
            if let Some(last) = held
                .last_mut()
                .filter(|last| last.key == entry.key && last.tool.as_ref().map(|tool| tool.id.as_str()) == entry.tool.as_ref().map(|tool| tool.id.as_str()))
            {
                *last = entry;
            } else {
                held.push(entry);
            }
            ctx.data_mut(|data| data.insert_temp(recent_row_held_id(), held));
        }
        return;
    }
    let mut state = (*app.ui.brush_picker_state).clone();
    let mut changed = false;
    for entry in held.drain(..) {
        changed |= state.note_recent(Some(entry), &exists);
    }
    changed |= state.note_recent(current, exists);
    ctx.data_mut(|data| data.remove::<Vec<RecentBrush<BrushKey>>>(recent_row_held_id()));
    if changed {
        *app.ui.brush_picker_state = state;
    }
}

fn recent_row_rect_id() -> egui::Id {
    egui::Id::new("photocraft.brush-picker.recent-row-rect")
}

fn recent_row_held_id() -> egui::Id {
    egui::Id::new("photocraft.brush-picker.recent-row-held")
}

/// Runs a pick of the recent row (#25077): switches to the entry's tool through its select command, so the tool's own
/// brush loads, then applies the entry's preset and the size it was used at. A preset that fails to load (a sampled tip
/// whose file is gone) leaves the brush as it was, its size too.
fn run_recent(app: &mut PhotocraftApp, ctx: &egui::Context, entry: RecentBrush<BrushKey>, keys: &[BrushKey]) {
    if let Some(tool) = entry.tool.as_ref().and_then(|tool| Tool::from_id(&tool.id))
        && tool != app.ui.tool
        && let Err(e) = crate::menus::invoke(app, ctx, &crate::tool_shortcuts::id(tool), json!({}))
    {
        app.ui.status = e;
        return;
    }
    if apply_event(app, PresetEvent::select(entry.key, Mods::default()), keys).is_err() {
        return;
    }
    if let Some(size) = entry.size.filter(|size| size.is_finite()) {
        let before = (*app.session.tools.brush).clone();
        let mut after = before.clone();
        after.size = (size as f32).clamp(1.0, MAX_BRUSH_SIZE);
        commit_keyed(app, &before, &after, None);
    }
}

/// Draw the brush picker's tool-aware recent row in the docked Brushes panel too. These entries
/// retain the tool and size used with each preset, unlike the generic asset-browser history.
pub(crate) fn show_recent_panel(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    let recent_entries = app.ui.brush_picker_state.recent.clone();
    if !app.ui.brush_picker_state.recent_row || recent_entries.is_empty() {
        return;
    }

    let presets = app.session.tools.presets.clone();
    let recent_source = brush_source(&presets, tip_only());
    let env = Env::of(ui);
    let all = recent_source.rows(ui.ctx(), &env);
    let sizes = NumberCodec::new(env.units().reader(None), 0);
    let identity = |entry: &RecentBrush<BrushKey>| (entry.key.clone(), entry.tool.as_ref().map(|tool| tool.id.clone()));
    let rows: Vec<PresetRow<(BrushKey, Option<String>)>> = recent_entries
        .iter()
        .filter_map(|entry| {
            let source_row = all.iter().find(|row| !row.is_group() && row.key == entry.key)?;
            let mut row = source_row.clone().with_key(identity(entry));
            row.depth = 0;
            if let Some(size) = entry.size.filter(|size| size.is_finite()) {
                row.caption = Some(sizes.format(&Some(size.round())));
            }
            if let Some(tool) = &entry.tool {
                let named = format!("{} · {}", row.label, tool.name);
                row.tooltip = Some(named.clone());
                row.badge = Some((tool.icon.clone(), tool.name.clone()));
                row.accessible_name = Some(format!("{} · {}", named, row.caption.clone().unwrap_or_default()));
            }
            Some(row)
        })
        .collect();
    if rows.is_empty() {
        return;
    }

    let listed = PresetSource::listed(&rows);
    let mut recent_state = PresetState::new();
    let recent_id = ui.scope_id().with("photocraft.brushes-panel.recent-browser");
    let recent_browser = PresetBrowser::new(tl!("Recent"), Bind::bound(&mut recent_state), &listed)
        .browser_id(recent_id)
        .view_lock(PresetView::Grid)
        .cell_shape(CellShape::Square)
        .row_menu(PresetRowMenu::Off)
        .max_rows(1)
        .room_height(96.0);
    let output = recent_browser.show(ui);
    let pick = output.events.into_iter().find_map(|event| match event {
        PresetEvent::Select { key, .. } => Some(key),
        PresetEvent::Activate { key, .. } => Some(key),
        _ => None,
    });
    if let Some((key, tool)) = pick
        && let Some(entry) = recent_entries.iter().find(|entry| entry.key == key && entry.tool.as_ref().map(|tool| tool.id.clone()) == tool).cloned()
    {
        let keys = all.iter().filter(|row| !row.is_group()).map(|row| row.key.clone()).collect::<Vec<_>>();
        let ctx = ui.ctx().clone();
        drop(recent_source);
        run_recent(app, &ctx, entry, &keys);
    }
}

/// The compact form's own rows under the picker's head, for the Background Eraser (#11910), the Color Replacement
/// tool (#11931) and Quick Selection (#12928): the brush and the tool's "Tolerance:" control (Quick Selection has none)
/// they edit, the brush as it was before the pass, the
/// coalesce key of an edit and a value typed out of range.
struct CompactRows {
    tool: Tool,
    before: BrushSettings,
    brush: BrushSettings,
    tolerance: Option<String>,
    key: Option<String>,
    out_of_range: Option<RangeAlert>,
}

impl CompactRows {
    fn new(tool: Tool, brush: &BrushSettings, tolerance: Option<&String>) -> Self {
        Self { tool, before: brush.clone(), brush: brush.clone(), tolerance: tolerance.cloned(), key: None, out_of_range: None }
    }

    /// Draws the tool's rows.
    fn show(&mut self, ui: &mut egui::Ui) {
        match (self.tool, &mut self.tolerance) {
            (Tool::ColorReplacement, Some(tolerance)) => {
                let out = crate::bg_eraser_popup::color_replacement_rows(ui, &mut self.brush, tolerance);
                (self.key, self.out_of_range) = (out.key, out.out_of_range);
            }
            (_, Some(tolerance)) => self.key = crate::bg_eraser_popup::rows(ui, &mut self.brush, tolerance),
            (Tool::Healing, None) => {
                let out = crate::bg_eraser_popup::healing_rows(ui, &mut self.brush);
                (self.key, self.out_of_range) = (out.key, out.out_of_range);
            }
            (_, None) => {
                let out = crate::bg_eraser_popup::quick_selection_rows(ui, &mut self.brush);
                (self.key, self.out_of_range) = (out.key, out.out_of_range);
            }
        }
        if self.out_of_range.is_some() {
            // The picker closes on Enter; the range alert opens after this pass, so keep the Submit from closing the
            // picker first (the head's own fields get the same from the picker).
            let _ = craft::ui::runtime::keys::take_submit(ui.ctx());
        }
    }

    /// Commits what the rows edited: the brush as one `tools.setBrush` per gesture, the tool's "Tolerance:" control,
    /// and the range alert of a value typed out of range.
    fn apply(self, app: &mut PhotocraftApp, ui: &egui::Ui) {
        commit_keyed(app, &self.before, &self.brush, self.key);
        if let (Some(stored), Some(tolerance)) = (tolerance_control(app, self.tool), self.tolerance)
            && *stored != tolerance
        {
            *stored = tolerance;
        }
        if let Some(alert) = &self.out_of_range {
            crate::tools::option_cells::range_alert(app, ui, alert);
        }
    }
}

/// The "Tolerance:" pen control of `tool`'s compact popup, a tool option; `None` for a tool without the compact form.
fn tolerance_control(app: &mut PhotocraftApp, tool: Tool) -> Option<&mut String> {
    match tool {
        Tool::BackgroundEraser => Some(&mut app.ui.tool_options.bg_tolerance_control),
        Tool::ColorReplacement => Some(&mut app.ui.tool_options.cr_tolerance_control),
        _ => None,
    }
}

/// The inputs of `tool`'s compact rows (the tool, its `brush` and its "Tolerance:" control in `options`, which Quick
/// Selection has none of); `None` for a tool without the compact form.
fn compact_input<'a>(tool: Tool, brush: &'a Tracked<BrushSettings>, options: &'a ToolOptions) -> Option<CompactInput<'a>> {
    let tolerance = match tool {
        Tool::BackgroundEraser => Some(&options.bg_tolerance_control),
        Tool::ColorReplacement => Some(&options.cr_tolerance_control),
        // The Healing Brush's popup is Quick Selection's: Spacing, Angle, Roundness and "Size:" (#12107).
        Tool::QuickSelection | Tool::Healing => None,
        _ => return None,
    };
    Some((tool, brush, tolerance))
}

/// What [`compact_input`] gives a compact form's rows: the tool, its brush and its "Tolerance:" control, if it has one.
type CompactInput<'a> = (Tool, &'a Tracked<BrushSettings>, Option<&'a String>);

/// Sends each event of a head edit as a `tools.setBrush`; the events of one gesture share the coalesce key, so the
/// gesture is one command.
fn commit_edits<T>(app: &mut PhotocraftApp, events: &EditEvents<T>, set: impl Fn(&mut BrushSettings, &T)) {
    for event in events.iter() {
        let Some(value) = event.landed() else { continue };
        let before = (*app.session.tools.brush).clone();
        let mut after = before.clone();
        set(&mut after, value);
        // A `Set` has no key and is its own command.
        commit_keyed(app, &before, &after, crate::history_keys::coalesce("brush", event));
    }
}

/// Runs what the picker reported: the head's edits, Escape's revert, the range alert for a Size or Hardness typed out
/// of range (the picker stays open under it, #11817), the saved view and the picks. `keys` are every row's key in list
/// order (a reorder pick is placed by them); `ui` words the alert's range.
pub(crate) fn apply(app: &mut PhotocraftApp, ui: &egui::Ui, keys: &[BrushKey], out: BrushPresetPickerOutput<BrushKey>) {
    if out.first_pick {
        remember_before_pick(app, ui.ctx());
    }
    if let Some(preset) = &out.reverted_preset {
        restore_before_pick(app, ui.ctx(), preset.as_ref());
    }
    commit_edits(app, &out.diameter, |b, v| b.size = *v as f32);
    commit_edits(app, &out.hardness, |b, v| b.hardness = *v as f32);
    commit_edits(app, &out.tip, |b, v| {
        b.angle = v.degrees as f32;
        b.roundness = v.roundness as f32;
    });
    if let Some(back) = out.reverted {
        let now = (*app.session.tools.brush).clone();
        let mut after = now.clone();
        after.size = back.diameter as f32;
        if let Some(h) = back.hardness {
            after.hardness = h as f32;
        }
        if let Some(tip) = back.tip {
            after.angle = tip.degrees as f32;
            after.roundness = tip.roundness as f32;
        }
        // One command and no history step: `tools.setBrush` without a coalesce key is a tool setting.
        commit_keyed(app, &now, &after, None);
    }
    if let Some(alert) = &out.out_of_range {
        crate::tools::option_cells::range_alert(app, ui, alert);
    }
    // Text that is no number in Size or Hardness: the value stayed and the picker closed (#25073).
    if let Some(alert) = &out.invalid_entry {
        crate::tools::option_cells::invalid_entry_alert(app, ui, alert);
    }
    if let Some(settings) = &out.settings {
        save(app, settings);
    }
    for pick in out.picks {
        match pick {
            BrushPick::OpenSettings => open_settings(app, ui.ctx()),
            BrushPick::Recent { entry, .. } => run_recent(app, ui.ctx(), entry, keys),
            other => run_picks(app, vec![other], keys),
        }
    }
}

/// The brush, the current preset and the foreground as the open picker found them before the first preset was picked in
/// it: what Escape puts back (#25070). The foreground keeps the inks and the model it was picked as, so putting it back
/// after a preset saved with Include Color loses neither.
#[derive(Clone, Default)]
struct BeforePick {
    brush: BrushSettings,
    preset: Option<String>,
    /// Which of the presets sharing `preset`'s name, so a later update overwrites the one the user had.
    occurrence: usize,
    foreground: [f32; 4],
    foreground_cmyk: Option<[f32; 4]>,
    foreground_model: Option<(RoleModel, [f32; 3])>,
}

fn before_pick_id() -> egui::Id {
    egui::Id::unique("photocraft.brush_picker.before_pick")
}

/// Notes the brush before the first pick of an opening, replacing the note of an earlier opening.
fn remember_before_pick(app: &PhotocraftApp, ctx: &egui::Context) {
    let tools = &app.session.tools;
    let before = BeforePick {
        brush: (*tools.brush).clone(),
        preset: tools.current_preset.clone(),
        occurrence: tools.current_preset_occurrence,
        foreground: tools.foreground,
        foreground_cmyk: tools.picked_role_cmyk(0),
        foreground_model: tools.picked_role_model(0),
    };
    ctx.data_mut(|data| data.insert_temp(before_pick_id(), before));
}

/// Escape after a pick: the brush and the current preset the picker opened with come back, `preset` being the preset
/// the picker reports (the one it opened with). A tool setting, so no history step.
fn restore_before_pick(app: &mut PhotocraftApp, ctx: &egui::Context, preset: Option<&BrushKey>) {
    let Some(before) = ctx.data_mut(|data| data.remove_temp::<BeforePick>(before_pick_id())) else { return };
    let named = match preset {
        Some(key) if key.preset_name().is_some() => key.preset_name().map(|(name, _)| name.to_string()),
        _ => before.preset.clone(),
    };
    let known = named.as_ref().filter(|name| app.session.tools.presets.iter().any(|p| p.name.eq_ignore_ascii_case(name)));
    let params = match known {
        Some(name) => {
            // The same one of the presets sharing the name, when it is still there.
            let same = before.preset.as_ref().is_some_and(|b| b.eq_ignore_ascii_case(name));
            let count = app.session.tools.presets.iter().filter(|p| p.name.eq_ignore_ascii_case(name)).count();
            let occurrence = if same && before.occurrence < count { before.occurrence } else { 0 };
            json!({ "preset": name, "presetOccurrence": occurrence })
        }
        None => json!({ "reset": true }),
    };
    if let Err(e) = app.run("tools.setBrush", params) {
        app.ui.status = e;
        return;
    }
    // The preset brings its own values; the brush the user had goes over them, a 0 % opacity from the HUD drag included
    // (#17618): the 1 % floor is for typed values, not for putting back one the brush held.
    let mut patch = brush_patch(&app.session.tools.brush, &before.brush);
    // A size without a dual size rescales the dual tip to the new size: the dual size the brush had goes with it.
    if patch.get("size").is_some() {
        patch["dualBrush"]["size"] = json!(before.brush.dual_brush.size);
    }
    // The patch leaves out a square tip that is off (it serialises only when on), so a preset's square tip would stay.
    if app.session.tools.brush.square != before.brush.square {
        patch["square"] = json!(before.brush.square);
    }
    if patch.as_object().is_some_and(|o| !o.is_empty())
        && let Err(e) = app.run("tools.setBrush", json!({ "brush": patch, "allowZeroOpacity": true }))
    {
        app.ui.status = e;
        return;
    }
    // A preset saved with Include Color brings its colour as the foreground: the one the picker opened with comes back.
    if app.session.tools.foreground != before.foreground {
        let mut colors = json!({ "foreground": before.foreground });
        if let Some(inks) = before.foreground_cmyk {
            colors["foregroundCmyk"] = json!(inks);
        }
        match before.foreground_model {
            Some((RoleModel::Hsb, values)) => colors["foregroundHsb"] = json!(values),
            Some((RoleModel::Lab, values)) => colors["foregroundLab"] = json!(values),
            None => {}
        }
        if let Err(e) = app.run("tools.setColors", colors) {
            app.ui.status = e;
        }
    }
}

/// The picker at the point `app.ui.brush_picker` holds (a right-click on the canvas), while it is open. A tool without
/// a picker closes it. The Background Eraser, the Color Replacement tool and Quick Selection show the compact form with
/// their own rows under the head. A memoized view: it runs when the presets, the brush's tip or face, the current
/// preset, the picker's state or the compact rows' inputs change, or when input reaches its popover.
pub(crate) fn show_at(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    let Some(at) = app.ui.brush_picker else { return };
    if !crate::paint_mouse::has_brush_picker(app.ui.tool) {
        close(app);
        return;
    }
    let ctx = ui.ctx().clone();
    if !ctx.data(|data| data.get_temp::<BeforePick>(before_pick_id()).is_some()) {
        remember_before_pick(app, &ctx);
    }
    let tools = &app.session.tools;
    let presets = tools.presets.clone();
    let current = tools.current_preset.clone();
    let current_key = current_key(tools);
    let mut input = PickerInput::new(&tools.presets, &tools.brush.tip, BrushFace::of(&tools.brush), current_key, app.ui.brush_picker_state.parts);
    let recent_source = brush_source(&presets, tip_only());
    let mut compact = compact_input(app.ui.tool, &tools.brush, &app.ui.tool_options).map(|(tool, brush, tolerance)| CompactRows::new(tool, brush, tolerance));
    let recent_entries = app.ui.brush_picker_state.recent.clone();
    let show_recent = app.ui.brush_picker_state.recent_row;
    let mut recent_pick = None;
    let mut recent_pick_closes = false;
    let mut browser_picks = Vec::new();
    // Craft may run the head once to measure it and again to paint it. Keep one response for
    // each action; applying Popup::menu twice toggles it open and immediately closed.
    let mut gear_response = None;
    let mut new_preset_requested = false;
    let mut open = true;
    let picker = input
        .picker(bind_tracked!(app.ui.brush_picker_state))
        .compact(true)
        .overlay_rank(craft::ui::runtime::overlay::Rank::Window)
        .open_at(egui::pos2(at[0], at[1]), Bind::bound(&mut open))
        .rows(|rows_ui| {
            if let Some(rows) = compact.as_mut() {
                rows.show(rows_ui);
            }
            if show_recent && !recent_entries.is_empty() {
                let env = Env::of(rows_ui);
                let all = recent_source.rows(rows_ui.ctx(), &env);
                let sizes = NumberCodec::new(env.units().reader(None), 0);
                let identity = |entry: &RecentBrush<BrushKey>| (entry.key.clone(), entry.tool.as_ref().map(|tool| tool.id.clone()));
                let rows: Vec<PresetRow<(BrushKey, Option<String>)>> = recent_entries
                    .iter()
                    .filter_map(|entry| {
                        let source_row = all.iter().find(|row| !row.is_group() && row.key == entry.key)?;
                        let mut row = source_row.clone().with_key(identity(entry));
                        row.depth = 0;
                        if let Some(size) = entry.size.filter(|size| size.is_finite()) {
                            row.caption = Some(sizes.format(&Some(size.round())));
                        }
                        if let Some(tool) = &entry.tool {
                            let named = format!("{} · {}", row.label, tool.name);
                            row.tooltip = Some(named.clone());
                            row.badge = Some((tool.icon.clone(), tool.name.clone()));
                            row.accessible_name = Some(format!("{} · {}", named, row.caption.clone().unwrap_or_default()));
                        }
                        Some(row)
                    })
                    .collect();
                if rows.is_empty() {
                    rows_ui.ctx().data_mut(|data| data.remove::<egui::Rect>(recent_row_rect_id()));
                } else {
                    let listed = PresetSource::listed(&rows);
                    let mut recent_state = PresetState::new();
                    let recent_id = egui::Id::new("photocraft.brush-picker.recent-browser");
                    let recent_browser = PresetBrowser::new(tl!("Recent"), Bind::bound(&mut recent_state), &listed)
                        .browser_id(recent_id)
                        .view_lock(PresetView::Grid)
                        .cell_shape(CellShape::Square)
                        .row_menu(PresetRowMenu::Off)
                        .max_rows(1)
                        .room_height(96.0);
                    let output = recent_browser.show(rows_ui);
                    rows_ui.ctx().data_mut(|data| data.insert_temp(recent_row_rect_id(), output.response.rect));
                    for event in output.events {
                        let (key, tool, closes) = match event {
                            PresetEvent::Select { key, .. } => (key.0, key.1, false),
                            PresetEvent::Activate { key, .. } => (key.0, key.1, true),
                            _ => continue,
                        };
                        if let Some(entry) = recent_entries.iter().find(|entry| entry.key == key && entry.tool.as_ref().map(|tool| tool.id.clone()) == tool) {
                            recent_pick = Some(entry.clone());
                            recent_pick_closes = closes;
                        }
                    }
                }
            } else {
                rows_ui.ctx().data_mut(|data| data.remove::<egui::Rect>(recent_row_rect_id()));
            }
            rows_ui.horizontal(|ui| {
                let gear =
                    IconButton::new(craft::behavior::IconId::new("settings")).label(tl!("Brush Preset Options")).tooltip(tl!("Brush Preset Options")).show(ui);
                if gear.clicked() {
                    gear_response = Some(gear.response);
                }
                let new_preset = IconButton::new(craft::behavior::IconId::new("square_plus"))
                    .label(tl!("Create new brush preset from the current settings"))
                    .tooltip(tl!("Create new brush preset from the current settings"))
                    .show(ui);
                if new_preset.clicked() {
                    new_preset_requested = true;
                }
            });
            browser_picks.extend(crate::pickers::adapters::brush_picker::browser_rows(
                rows_ui,
                &presets,
                current.as_deref(),
                &mut app.ui.asset_browser_ui,
                rows_ui.available_height(),
            ));
        });
    let output = picker.show(ui);
    let keys = if output.picks.is_empty() && recent_pick.is_none() { Vec::new() } else { input.keys(ui) };
    drop(input);
    apply(app, ui, &keys, output);
    if let Some(entry) = recent_pick {
        run_recent(app, ui.ctx(), entry, &keys);
        if recent_pick_closes {
            close(app);
        }
    }
    if let Some(rows) = compact {
        rows.apply(app, ui);
    }
    if let Some(response) = gear_response {
        browser_picks.push(crate::pickers::adapters::brush_picker::Pick::OpenMenu(response));
    }
    if new_preset_requested {
        browser_picks.push(crate::pickers::adapters::brush_picker::Pick::NewPreset);
    }
    crate::pickers::adapters::brush_picker::apply(app, browser_picks);
    if ui.ctx().input(|input| input.key_pressed(egui::Key::Escape)) {
        restore_before_pick(app, ui.ctx(), None);
        close(app);
    } else if !open || app.ui.brush_picker.is_none() {
        close(app);
    }
}

/// `picker` in its compact form with `rows` under the head, or as it is without them.
fn with_rows<'p>(picker: BrushPresetPicker<'p, BrushKey>, rows: Option<&'p mut CompactRows>) -> BrushPresetPicker<'p, BrushKey> {
    match rows {
        Some(rows) => picker.compact(true).rows(|ui| rows.show(ui)),
        None => picker,
    }
}

/// Every input of the options bar's picker field: the presets, what it shows of the brush (its tip and face), the
/// picker's view state and, for a tool with the compact form, the tool, its brush and the tolerance its rows edit, if it has one.
#[derive(MemoProps)]
struct FieldProps<'a> {
    presets: &'a Tracked<Arc<Vec<BrushPreset>>>,
    tip: &'a Tracked<TipShape>,
    face: BrushFace,
    current: Option<BrushKey>,
    enabled: bool,
    /// The Selection Brush's field: the compact form with Size and Hardness only (#16848).
    size_and_hardness: bool,
    state: &'a mut Tracked<BrushPickerState<BrushKey>>,
    compact: Option<CompactInput<'a>>,
    out: Outbox<'a, FieldEvent>,
}

/// What a run of the picker field reports: the picker's output, with every row's key when it holds picks, and the
/// compact rows as the run left them.
struct FieldEvent(BrushPresetPickerOutput<BrushKey>, Vec<BrushKey>, Option<CompactRows>);

/// The closed picker field of the options bar, which opens the popover. `enabled` is false for the Eraser in Block
/// mode, which paints with no brush. The Background Eraser's and the Color Replacement tool's fields open the compact
/// form, the same popup as their canvas right-click (#15857, #11931), and so do Quick Selection's (#12928) and the Healing
/// Brush's (#12107); the Selection Brush's opens it with Size and Hardness alone (#16848). A memoized view: it runs when the
/// presets, the brush's tip or face, the current preset, the picker's state or the compact rows' inputs change, while its
/// popover is open, or when input reaches it.
pub(crate) fn show_field(ui: &mut egui::Ui, app: &mut PhotocraftApp, enabled: bool) {
    let mut sent = Vec::new();
    let tools = &app.session.tools;
    let props = FieldProps {
        presets: &tools.presets,
        tip: &tools.brush.tip,
        face: BrushFace::of(&tools.brush),
        current: current_key(tools),
        enabled,
        size_and_hardness: app.ui.tool == Tool::SelectionBrush,
        state: &mut app.ui.brush_picker_state,
        compact: compact_input(app.ui.tool, &tools.brush, &app.ui.tool_options),
        out: Outbox::new(&mut sent),
    };
    let _ = MemoView::new("brush-preset-field", props, field_view).show(ui);
    for FieldEvent(out, keys, compact) in sent {
        apply(app, ui, &keys, out);
        if let Some(rows) = compact {
            rows.apply(app, ui);
        }
    }
}

/// The picker field's view.
fn field_view(props: &mut FieldProps<'_>, ui: &mut egui::Ui) {
    let mut compact = props.compact.map(|(tool, brush, tolerance)| CompactRows::new(tool, brush, tolerance));
    let mut input = PickerInput::new(props.presets, props.tip, props.face, props.current.clone(), props.state.parts);
    if props.size_and_hardness {
        input = input.size_and_hardness();
    }
    let picker = input.picker(bind_tracked!(props.state)).enabled(props.enabled);
    let picker = if props.size_and_hardness { picker.compact(true) } else { picker };
    // The full picker opens about 280 x 360, centred under the chip, until the user resizes it (#25074); the compact forms keep
    // their own size.
    let picker = if props.size_and_hardness || props.compact.is_some() { picker } else { picker.centered_size(CHIP_POPUP_SIZE) };
    let out = with_rows(picker, compact.as_mut()).show(ui);
    // The closed chip's tooltip, for every tool that shows the chip (#25080).
    if !out.open {
        let face = &out.response;
        let at = face.hover_pos().or_else(|| face.has_focus().then(|| face.rect.center()));
        // The picker already owns a tooltip stage for its response id.
        let tip_id = face.id.with("chip-tip");
        tooltip::at_pointer(ui, tip_id, Some(&TooltipSpec::new(tl!("Click to open the Brush Preset picker")).into()), at, face.is_pointer_button_down_on());
    }
    let keys = if out.picks.is_empty() { Vec::new() } else { input.keys(ui) };
    props.out.send(FieldEvent(out, keys, compact));
}

#[cfg(test)]
/// Where the canvas picker is open, in screen points; `None` while it is closed.
pub(crate) fn opened_at(app: &PhotocraftApp) -> Option<egui::Pos2> {
    app.ui.brush_picker.map(|at| egui::pos2(at[0], at[1]))
}

/// Opens the canvas picker at `at`. The framework popover closes itself on an outside press and keeps its own opening
/// baseline for Escape.
pub(crate) fn open(app: &mut PhotocraftApp, at: [f32; 2]) {
    app.ui.brush_picker = Some(at);
}

/// Closes the canvas picker. A hold of its recent row ends, so a brush picked there takes its place in the row.
pub(crate) fn close(app: &mut PhotocraftApp) {
    app.ui.brush_picker = None;
    let _ = app.ctx().data_mut(|data| {
        data.remove_temp::<BeforePick>(before_pick_id());
        data.remove::<egui::Rect>(recent_row_rect_id());
    });
    let mut state = (*app.ui.brush_picker_state).clone();
    if state.release_recent() {
        *app.ui.brush_picker_state = state;
    }
}

/// PhotoCraft's view before the user changes it: name and stroke shown, tip hidden, search bar on, scale 1.
fn default_settings() -> BrushPickerSettings {
    BrushPickerSettings::new(BrushCardParts::ALL.set(BrushCardPart::Tip, false), 1.0)
}

/// Restores the picker's remembered view at launch. A missing or malformed key keeps PhotoCraft's default; the
/// framework clamps the scale and turns the parts on when none is.
pub fn restore(app: &mut PhotocraftApp) {
    let mut saved = app.session.prefs().brush_picker.clone();
    if saved.is_null() {
        app.ui.brush_picker_state.restore(&default_settings());
        return;
    }
    crate::tool_memory::upgrade_picker_view(&mut saved);
    let mut merged = serde_json::to_value(default_settings()).unwrap_or(Value::Null);
    if let (Some(base), Some(over)) = (merged.as_object_mut(), saved.as_object()) {
        for (k, v) in over {
            base.insert(k.clone(), v.clone());
        }
    }
    let settings = serde_json::from_value::<BrushPickerSettings>(merged).unwrap_or_else(|_| default_settings());
    app.ui.brush_picker_state.restore(&settings);
}

/// Remembers the picker's view in the preferences when it differs from what is stored.
fn save(app: &mut PhotocraftApp, settings: &BrushPickerSettings) {
    let Ok(now) = serde_json::to_value(settings) else { return };
    if app.session.prefs().brush_picker != now {
        app.session.prefs.edit(|p| p.brush_picker = now);
    }
}

/// A row of the gear menu whose function the app does not have yet: disabled, with the reason as its tooltip. `checked`
/// makes it a check box.
fn pending_row(ui: &mut egui::Ui, label: &str, checked: Option<bool>) {
    let reason = tl!("Not available yet");
    match checked {
        Some(on) => {
            Checkbox::new(Bind::given(on)).label(tl!(label).to_owned()).enabled(false).tooltip(reason).show(ui);
        }
        None => {
            Button::new(tl!(label).to_owned()).enabled(false).tooltip(reason).show(ui);
        }
    }
}

/// The app's rows of the picker's gear menu, by section.
fn gear_rows(ui: &mut egui::Ui, section: GearSection) {
    match section {
        GearSection::Create => pending_row(ui, "New Brush Group…", None),
        GearSection::Parts => pending_row(ui, "Show Additional Preset Info", Some(true)),
        // Append Default Brushes… comes before Import Brushes…, Export Selected Brushes… after it (#25082).
        GearSection::LibraryStart => pending_row(ui, "Append Default Brushes…", None),
        GearSection::Library => crate::brush_panel::export::menu_row(ui),
        GearSection::End => {
            pending_row(ui, "Get More Brushes…", None);
            pending_row(ui, "Converted Legacy Tool Presets", None);
            pending_row(ui, "Legacy Brushes", None);
        }
        _ => {}
    }
}

/// Shows the Brush Settings panel on its settings tab (what F5 does when it is hidden).
pub fn open_settings(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if crate::panel_docking::is_shown(app, "brushSettings") {
        // The panel is already showing; there is no tab to switch.
        return;
    }
    if let Err(e) = crate::menus::invoke(app, ctx, "window.panel.brushSettings", json!({})) {
        app.ui.status = e;
    }
}

/// The options-bar button beside the brush field that shows and hides Brush Settings (F5).
pub(crate) fn settings_toggle(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    panel_toggle(ui, app, PanelToggle::BrushSettings);
}

/// Healing's button beside the brush field runs the existing Window > Clone Source command.
pub(crate) fn clone_source_toggle(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    panel_toggle(ui, app, PanelToggle::CloneSource);
}

/// Which existing panel the options-bar button controls.
#[derive(Clone, Copy)]
enum PanelToggle {
    BrushSettings,
    CloneSource,
}

fn panel_toggle(ui: &mut egui::Ui, app: &mut PhotocraftApp, panel: PanelToggle) {
    let (key, id, command) = match panel {
        PanelToggle::BrushSettings => ("brush-settings-toggle", "brushSettings", "window.panel.brushSettings"),
        PanelToggle::CloneSource => ("clone-source-toggle", "cloneSource", "window.panel.cloneSource"),
    };
    let mut toggled = Vec::new();
    let props = ToggleProps {
        clone_source: matches!(panel, PanelToggle::CloneSource),
        shown: crate::panel_docking::is_shown(app, id),
        toggled: Outbox::new(&mut toggled),
    };
    let _ = MemoView::new(key, props, toggle_view).show(ui);
    if !toggled.is_empty()
        && let Err(e) = crate::menus::invoke(app, ui.ctx(), command, json!({}))
    {
        app.ui.status = e;
    }
}

/// Every input of a panel toggle.
#[derive(MemoProps)]
struct ToggleProps<'a> {
    clone_source: bool,
    shown: bool,
    toggled: Outbox<'a, ()>,
}

/// The panel toggle's view; only its panel kind and open state invalidate an idle replay.
fn toggle_view(props: &mut ToggleProps<'_>, ui: &mut egui::Ui) {
    let (label, tip, icon) = if props.clone_source {
        (tl!("Toggle the Clone Source panel"), tl!("Toggle the Clone Source panel"), "sampler")
    } else {
        (tl!("Toggle the Brush Settings panel"), tl!("Toggle the Brush Settings panel  (F5)"), "adjustments")
    };
    let mut on = props.shown;
    ToggleButton::new(label, Bind::bound(&mut on)).icon(craft::behavior::IconId::new(icon)).icon_only().tooltip(tip).show(ui);
    if on != props.shown {
        props.toggled.send(());
    }
}

#[cfg(test)]
#[path = "../brush_picker_gear_menu_tests.rs"]
mod gear_menu_tests;

#[cfg(test)]
#[path = "../brush_picker_recent_tests.rs"]
mod recent_tests;

#[cfg(test)]
#[path = "../brush_picker_range_alert_tests.rs"]
mod range_alert_tests;

#[cfg(test)]
#[path = "../color_replacement_brush_popup_tests.rs"]
mod color_replacement_popup_tests;

#[cfg(test)]
#[path = "../quick_selection_brush_picker_tests.rs"]
mod quick_selection_brush_picker_tests;

#[cfg(test)]
#[path = "../healing_brush_popup_tests.rs"]
mod healing_brush_popup_tests;

#[cfg(test)]
#[path = "../brush_picker_test_rig.rs"]
mod rig;

#[cfg(test)]
#[path = "../brush_picker_size_curve_tests.rs"]
mod size_curve_tests;

#[cfg(test)]
#[path = "../brush_picker_recent_tool_tests.rs"]
mod recent_tool_tests;

#[cfg(test)]
#[path = "../brush_picker_sampled_tip_tests.rs"]
mod sampled_tip_tests;

#[cfg(test)]
#[path = "../brush_picker_tooltips_tests.rs"]
mod tooltips_tests;

#[cfg(test)]
#[path = "../brush_picker_roundness_zero_tests.rs"]
mod roundness_zero_tests;

#[cfg(test)]
#[path = "../brush_picker_gear_order_tests.rs"]
mod gear_order_tests;

#[cfg(test)]
#[path = "../brush_picker_columns_tests.rs"]
mod columns_tests;
