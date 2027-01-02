//! Photoshop's Brush Preset picker host. The framework's `BrushPresetPicker` draws the popover and the closed field;
//! this file gives it the app's rows, brush values and gear rows and maps what it reports back to the engine.
//!
//! Two places show the same picker through one build path ([`PickerInput`]): the canvas, where a right-click opens
//! it at a point ([`show_at`], opened by [`open`]), and the options bar, where the closed field opens it
//! ([`show_field`]). Every brush edit is a journaled `tools.setBrush` command, one per gesture.

use std::collections::HashSet;
use std::sync::Arc;

use craft::behavior::EditEvents;
use craft::draw::ui::brush_presets::{
    BrushCardPart, BrushCardParts, BrushPick, BrushPickerSettings, BrushPickerState, BrushPickerValues, BrushPresetPicker, BrushPresetPickerOutput,
    GearSection, RecentBrush, RecentTool,
};
use craft::draw::ui::brush_settings::TipAngle;
use craft::keymap::Mods;
use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, MemoProps, MemoView, Outbox, Props as _, SaveKey, Show as _, TooltipSpec, Tracked, bind_tracked, tooltip};
use craft::ui::patterns::presets::{PresetEvent, PresetSource};
use craft::ui::runtime::env::Env;
use craft::ui::text::RangeAlert;
use craft::ui::value_drag::SliderScale;
use photocraft_engine::paint::{BrushPreset, MAX_BRUSH_SIZE, TipShape};
use photocraft_engine::{BrushSettings, FollowedPreset, RoleModel};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::brush_panel::brushes::{
    BrushKey, apply_event, brush_source, current_key, follow_selection, run_picks, shared_names, size_at_track, size_track_position, tip_paint,
};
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

    /// The input of `tool`'s compact form: the head has no tip widget where the form's rows draw it (#29149).
    fn for_compact(mut self, tool: Option<Tool>) -> Self {
        if tool.is_some_and(tip_widget_in_rows) {
            self.values.tip = None;
        }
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
    // Entries are noted under the preset's own spelling, so another spelling at that place is another preset.
    let exists = |key: &BrushKey| key.preset_in(&tools.presets).is_some_and(|p| key.preset_name().is_some_and(|(name, _)| p.name == name));
    let mut state = (*app.ui.brush_picker_state).clone();
    let moved = |f: &FollowedPreset| f.now.as_ref() != Some(&f.noted);
    if tools.followed_presets.iter().any(moved) {
        follow_selection(app.ctx(), &tools.followed_presets);
    }
    // The recent row changes only when one of its own presets moved, one waiting to join it included.
    let mut released = state.clone();
    released.release_recent();
    let row_moved = state.recent.iter().chain(&released.recent).any(|entry| {
        let noted = entry.key.preset_name();
        tools.followed_presets.iter().any(|f| moved(f) && noted == Some((f.noted.0.as_str(), f.noted.1)))
    });
    if row_moved {
        // The brushes waiting while the pointer is on the row join it now, so they follow as well. The entries this
        // pushes out stay until the ones whose preset is gone have left; `note_recent` limits the row again.
        let shown = state.recent.clone();
        state.release_recent();
        let pushed_out: Vec<_> = shown.into_iter().filter(|old| state.recent.iter().all(|e| (&e.key, &e.tool) != (&old.key, &old.tool))).collect();
        state.recent.extend(pushed_out);
        follow_recent(&mut state.recent, &tools.followed_presets);
    }
    if state.note_recent(current, exists) || row_moved {
        *app.ui.brush_picker_state = state;
    }
    let revision = app.session.tools.presets.revision();
    if app.ui.brush_namesakes.as_ref().is_none_or(|(at, _)| *at != revision) {
        app.ui.brush_namesakes = Some((revision, shared_names(&app.session.tools.presets)));
    }
    let shown = &app.ui.brush_picker_state;
    let mut with_waiting = (**shown).clone();
    with_waiting.release_recent();
    let waiting = with_waiting.recent.iter().filter(|entry| shown.recent.iter().all(|e| e.key != entry.key));
    let noted = shown.recent.iter().chain(waiting).filter_map(|entry| entry.key.preset_name());
    // Every preset that shares its name follows too, selected in the Brushes panel or not: one can join the panel's
    // selection after this pass, and a library edit before the next one must still move its key (#27161).
    let noted: Vec<_> =
        noted.map(|(name, nth)| (name.to_owned(), nth)).chain(app.ui.brush_namesakes.iter().flat_map(|(_, shared)| shared.iter().cloned())).collect();
    let followed: Vec<_> = noted.into_iter().map(|noted| FollowedPreset { now: Some(noted.clone()), noted }).collect();
    if app.session.tools.followed_presets != followed {
        app.session.tools.followed_presets = followed;
    }
}

/// Puts each entry on the preset it was noted for, which a library edit may have left at another occurrence of its
/// name, and drops the entries whose preset is gone.
fn follow_recent(recent: &mut Vec<RecentBrush<BrushKey>>, followed: &[FollowedPreset]) {
    recent.retain_mut(|entry| {
        let noted = entry.key.preset_name();
        let Some(preset) = followed.iter().find(|f| noted == Some((f.noted.0.as_str(), f.noted.1))) else { return true };
        let Some((name, nth)) = &preset.now else { return false };
        entry.key = BrushKey::preset(name, *nth);
        true
    });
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
    /// What the rows' own tip widget set in this pass.
    tip_set: crate::bg_eraser_popup::TipSet,
}

/// Whether `tool`'s compact rows draw the tip widget, between Spacing and Angle, instead of the picker's head: the
/// Color Replacement tool's do (#29149). The other compact popups were not measured.
fn tip_widget_in_rows(tool: Tool) -> bool {
    tool == Tool::ColorReplacement
}

impl CompactRows {
    fn new(tool: Tool, brush: &BrushSettings, tolerance: Option<&String>) -> Self {
        Self { tool, before: brush.clone(), brush: brush.clone(), tolerance: tolerance.cloned(), key: None, out_of_range: None, tip_set: Default::default() }
    }

    /// Draws the tool's rows.
    fn show(&mut self, ui: &mut egui::Ui) {
        match (self.tool, &mut self.tolerance) {
            (tool, Some(tolerance)) if tip_widget_in_rows(tool) => {
                let out = crate::bg_eraser_popup::color_replacement_rows(ui, &mut self.brush, tolerance);
                (self.key, self.out_of_range, self.tip_set) = (out.key, out.out_of_range, out.tip_set);
            }
            (_, Some(tolerance)) => {
                let out = crate::bg_eraser_popup::rows(ui, &mut self.brush, tolerance);
                (self.key, self.out_of_range) = (out.key, out.out_of_range);
            }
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

/// The angle and roundness a compact form with its own tip widget opened with, and what the widget last set.
#[derive(Clone, Copy, Default)]
struct TipOpened {
    opened: (f32, f32),
    set: (f32, f32),
}

/// Where the popup at the canvas point and the options bar's popup keep their [`TipOpened`].
const CANVAS_TIP: &str = "photocraft.brush_picker.canvas_tip";
const FIELD_TIP: &str = "photocraft.brush_picker.field_tip";

/// Escape for a tip widget the rows draw, as the picker does for the one in its head, which it does not see here: what
/// the widget set goes back to the value the popup opened with, and a value changed elsewhere since stays. Keeps the
/// opening values under `slot` while the popup is `open` and adds them to `out.reverted` when Escape closed it.
fn revert_tip_on_escape(
    ui: &egui::Ui,
    slot: &'static str,
    rows: Option<&CompactRows>,
    open: bool,
    values: BrushPickerValues,
    out: &mut BrushPresetPickerOutput<BrushKey>,
) {
    let id = egui::Id::unique(slot);
    let held = ui.ctx().data_mut(|data| data.remove_temp::<TipOpened>(id));
    let Some(rows) = rows.filter(|rows| tip_widget_in_rows(rows.tool) && (open || held.is_some())) else { return };
    let tip = |brush: &BrushSettings| (brush.angle, brush.roundness);
    let now = tip(&rows.brush);
    let mut held = held.unwrap_or(TipOpened { opened: tip(&rows.before), set: tip(&rows.before) });
    // Only the components the widget changed: a value typed before the edit is not the widget's.
    if rows.tip_set.angle {
        held.set.0 = now.0;
    }
    if rows.tip_set.roundness {
        held.set.1 = now.1;
    }
    if open {
        ui.ctx().data_mut(|data| data.insert_temp(id, held));
        return;
    }
    let back = |now: f32, set: f32, opened: f32| if now == set { opened } else { now };
    let to = (back(now.0, held.set.0, held.opened.0), back(now.1, held.set.1, held.opened.1));
    if to != now && craft::ui::runtime::keys::escape_mods(ui.ctx()).is_some() {
        out.reverted = Some(out.reverted.unwrap_or(values).with_tip(TipAngle::new(f64::from(to.0), f64::from(to.1))));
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
        // The Healing Brush's and the Spot Healing Brush's popups are Quick Selection's: Spacing, Angle, Roundness
        // and "Size:" (#12107, #12580).
        Tool::QuickSelection | Tool::Healing | Tool::SpotHealing => None,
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
    /// The Pattern Stamp's own pattern, which a preset saved with Include Pattern replaces (#28230).
    stamp_pattern: Option<String>,
    /// The Eraser's mode, which a preset made with that tool replaces (#28241).
    eraser_mode: String,
    /// The Tool Presets highlight and its row, which a pick of another preset clears (#25428).
    tool_preset: Option<crate::preset_panels::tool_presets::ToolSelection>,
}

fn before_pick_id() -> egui::Id {
    egui::Id::unique("photocraft.brush_picker.before_pick")
}

/// Notes the brush before the first pick of an opening, replacing the note of an earlier opening.
fn remember_before_pick(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let tool_preset = crate::preset_panels::tool_presets::snapshot_selection(app);
    let tools = &app.session.tools;
    let before = BeforePick {
        brush: (*tools.brush).clone(),
        preset: tools.current_preset.clone(),
        occurrence: tools.current_preset_occurrence,
        foreground: tools.foreground,
        foreground_cmyk: tools.picked_role_cmyk(0),
        foreground_model: tools.picked_role_model(0),
        stamp_pattern: app.ui.tool_options.pattern_stamp_pattern.clone(),
        eraser_mode: app.ui.tool_options.eraser_mode.clone(),
        tool_preset,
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
    // A pick that failed left the highlight on: off while the brush goes back, so no clearing is announced.
    let shown = app.ui.presets_ui.selected.remove("toolPresets");
    if let Err(e) = app.run("tools.setBrush", params) {
        app.ui.status = e;
        restore_tool_choices(app, &before);
        if let Some(name) = shown {
            app.ui.presets_ui.selected.insert("toolPresets".into(), name);
        }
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
        restore_tool_choices(app, &before);
        return;
    }
    restore_tool_choices(app, &before);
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
    // The brush the tool preset applied is back, and so is its highlight.
    if let Some(selection) = before.tool_preset {
        crate::preset_panels::tool_presets::restore_selection(app, selection);
    }
}

/// The tools' own choices that a pick replaces, put back whether or not the brush could be: a preset can be current
/// with a dual tip or texture that does not load. Runs after the restoring pick, which hands over its preset's own.
fn restore_tool_choices(app: &mut PhotocraftApp, before: &BeforePick) {
    app.ui.tool_options.pattern_stamp_pattern.clone_from(&before.stamp_pattern);
    crate::canvas::strokes::set_eraser_mode(app, &before.eraser_mode);
}

/// The picker at the point `app.ui.brush_picker` holds (a right-click on the canvas), while it is open. A tool without
/// a picker closes it. The Background Eraser, the Color Replacement tool, Quick Selection and the Healing and Spot Healing
/// Brushes show the compact form with their own rows under the head. A memoized view: it runs when the presets, the brush's tip or face, the current
/// preset, the picker's state or the compact rows' inputs change, or when input reaches its popover.
pub(crate) fn show_at(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
    let Some(at) = app.ui.brush_picker else { return };
    if !crate::paint_mouse::has_brush_picker(app.ui.tool) {
        close(app);
        return;
    }
    let revision = app.ui.brush_picker_state.revision();
    let mut sent = Vec::new();
    let tools = &app.session.tools;
    let props = CanvasProps {
        presets: &tools.presets,
        tip: &tools.brush.tip,
        face: BrushFace::of(&tools.brush),
        current: current_key(tools),
        state: &mut app.ui.brush_picker_state,
        at,
        compact: compact_input(app.ui.tool, &tools.brush, &app.ui.tool_options),
        out: Outbox::new(&mut sent),
    };
    let _ = MemoView::new("brush-preset-canvas", props, canvas_view).show(ui);
    if app.ui.brush_picker_state.revision() != revision {
        remember_folders(app, ui);
    }
    for CanvasEvent { out, keys, compact, closed } in sent {
        apply(app, ui, &keys, out);
        if let Some(rows) = compact {
            rows.apply(app, ui);
        }
        if closed {
            close(app);
        }
    }
}

/// Every input of the canvas picker: the presets, what it shows of the brush, the picker's view state, the point it
/// opens at and, for a tool with the compact form, the tool and the brush and tolerance its rows edit.
#[derive(MemoProps)]
struct CanvasProps<'a> {
    presets: &'a Tracked<Arc<Vec<BrushPreset>>>,
    tip: &'a Tracked<TipShape>,
    face: BrushFace,
    current: Option<BrushKey>,
    state: &'a mut Tracked<BrushPickerState<BrushKey>>,
    at: [f32; 2],
    compact: Option<CompactInput<'a>>,
    out: Outbox<'a, CanvasEvent>,
}

/// What a run of the canvas picker reports: the picker's output with every row's key when it holds picks, the
/// compact rows as the run left them, and whether the picker closed.
struct CanvasEvent {
    out: BrushPresetPickerOutput<BrushKey>,
    keys: Vec<BrushKey>,
    compact: Option<CompactRows>,
    closed: bool,
}

/// The canvas picker's view.
fn canvas_view(props: &mut CanvasProps<'_>, ui: &mut egui::Ui) {
    let mut open = true;
    let mut compact = props.compact.map(|(tool, brush, tolerance)| CompactRows::new(tool, brush, tolerance));
    let mut input =
        PickerInput::new(props.presets, props.tip, props.face, props.current.clone(), props.state.parts).for_compact(props.compact.map(|(tool, ..)| tool));
    let picker = input.picker(bind_tracked!(props.state)).open_at(egui::pos2(props.at[0], props.at[1]), Bind::bound(&mut open));
    let mut out = with_rows(picker, compact.as_mut()).show(ui);
    revert_tip_on_escape(ui, CANVAS_TIP, compact.as_ref(), open, input.values, &mut out);
    let keys = if out.picks.is_empty() { Vec::new() } else { input.keys(ui) };
    // The popover writes its binding when it closes. Its output reports it closed in a run that shows no layer (the
    // view's measuring run) too, so that is no close.
    let closed = !open;
    props.out.send(CanvasEvent { out, keys, compact, closed });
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
/// form, the same popup as their canvas right-click (#15857, #11931), and so do Quick Selection's (#12928), the Healing
/// Brush's (#12107) and the Spot Healing Brush's (#12580); the Selection Brush's opens it with Size and Hardness alone (#16848). A memoized view: it runs when the
/// presets, the brush's tip or face, the current preset, the picker's state or the compact rows' inputs change, while its
/// popover is open, or when input reaches it.
pub(crate) fn show_field(ui: &mut egui::Ui, app: &mut PhotocraftApp, enabled: bool) {
    let revision = app.ui.brush_picker_state.revision();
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
    if app.ui.brush_picker_state.revision() != revision {
        remember_folders(app, ui);
    }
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
    let mut input =
        PickerInput::new(props.presets, props.tip, props.face, props.current.clone(), props.state.parts).for_compact(props.compact.map(|(tool, ..)| tool));
    if props.size_and_hardness {
        input = input.size_and_hardness();
    }
    let picker = input.picker(bind_tracked!(props.state)).enabled(props.enabled);
    let picker = if props.size_and_hardness { picker.compact(true) } else { picker };
    // The full picker opens about 280 x 360, centred under the chip, until the user resizes it (#25074); the compact forms keep
    // their own size.
    let picker = if props.size_and_hardness || props.compact.is_some() { picker } else { picker.centered_size(CHIP_POPUP_SIZE) };
    let mut out = with_rows(picker, compact.as_mut()).show(ui);
    // The closed chip's tooltip, for every tool that shows the chip (#25080). Only in the real run: a tooltip is an
    // effect, and a sizing or measuring run of the bar that runs this view afresh (a tool change gives it new props)
    // would open the tooltip's stage a second time in the pass (#32853).
    let measuring = ui.is_sizing_pass() || craft::ui::runtime::measure::active(ui.ctx());
    if !measuring {
        revert_tip_on_escape(ui, FIELD_TIP, compact.as_ref(), out.open, input.values, &mut out);
    }
    if !out.open && !measuring {
        let mut face = out.response.clone();
        // The picker already owns a tooltip stage for its response id. Use a separate stage, but
        // keep the actual chip rect so the standard control tooltip stays next to the chip.
        face.id = face.id.with("chip-tip");
        let hovered = face.hover_pos().is_some_and(|at| face.interact_rect.contains(at));
        let tip = if hovered { tl!("Click to open the Brush Preset picker") } else { "" };
        tooltip::attach(&face, &TooltipSpec::new(tip).into());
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
    // A tool switch can close the popup without a last pass of its view.
    app.ctx().data_mut(|data| data.remove_temp::<TipOpened>(egui::Id::unique(CANVAS_TIP)));
}

/// Scrolls the open picker to the current preset: one the user just made in the New Brush dialog (#28239).
pub(crate) fn reveal_current(app: &mut PhotocraftApp) {
    if let Some(key) = current_key(&app.session.tools) {
        app.ui.brush_picker_state.reveal(key);
    }
}

/// Closes the canvas picker. A hold of its recent row ends, so a brush picked there takes its place in the row.
pub(crate) fn close(app: &mut PhotocraftApp) {
    app.ui.brush_picker = None;
    let mut state = (*app.ui.brush_picker_state).clone();
    if state.release_recent() {
        *app.ui.brush_picker_state = state;
    }
}

/// PhotoCraft's view before the user changes it: name and stroke shown, tip hidden, search bar on, scale 1.
fn default_settings() -> BrushPickerSettings {
    BrushPickerSettings::new(BrushCardParts::ALL.set(BrushCardPart::Tip, false), 1.0)
}

/// The key of the closed folders in the picker's saved view, beside the framework's settings, which leave them out.
const CLOSED_FOLDERS: &str = "closed_folders";

/// The folders the saved view holds as closed. A view without them (saved before #27093) or with unreadable ones gives
/// the start state's, the built-in groups.
fn saved_folders(app: &PhotocraftApp) -> HashSet<BrushKey> {
    let saved = app.session.prefs().brush_picker.get(CLOSED_FOLDERS).cloned();
    saved.and_then(|folders| serde_json::from_value(folders).ok()).unwrap_or_else(|| crate::state::brush_picker_start().browser.toggled.clone())
}

/// Remembers the picker's closed folders after a pass that changed its state.
fn remember_folders(app: &mut PhotocraftApp, ui: &egui::Ui) {
    let saved = saved_folders(app);
    if app.services.preset_store.is_some() {
        // The user's presets are still loading, and the browser forgets the folders it does not list yet.
        let source = brush_source(&app.session.tools.presets, app.ui.brush_picker_state.parts);
        let rows = source.rows(ui.ctx(), &Env::of(ui));
        let unlisted: Vec<BrushKey> = saved.iter().filter(|folder| !rows.iter().any(|row| row.key == **folder)).cloned().collect();
        app.ui.brush_picker_state.browser.toggled.extend(unlisted);
    }
    if app.ui.brush_picker_state.browser.toggled != saved {
        let settings = app.ui.brush_picker_state.settings();
        save(app, &settings);
    }
}

/// Restores the picker's remembered view and closed folders at launch. A missing or malformed key keeps PhotoCraft's
/// default; the framework clamps the scale and turns the parts on when none is.
pub fn restore(app: &mut PhotocraftApp) {
    app.ui.brush_picker_state.browser.toggled = saved_folders(app);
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

/// Remembers the picker's view and closed folders in the preferences when they differ from what is stored.
fn save(app: &mut PhotocraftApp, settings: &BrushPickerSettings) {
    let Ok(mut now) = serde_json::to_value(settings) else { return };
    // In a fixed order: the set has none, and the same folders must compare equal below.
    let mut folders: Vec<Value> = app.ui.brush_picker_state.browser.toggled.iter().filter_map(|key| serde_json::to_value(key).ok()).collect();
    folders.sort_by_cached_key(Value::to_string);
    if let Some(view) = now.as_object_mut() {
        view.insert(CLOSED_FOLDERS.into(), Value::Array(folders));
    }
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

/// Clone Stamp and Healing run the existing Window > Clone Source command.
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
    let clone_source = matches!(panel, PanelToggle::CloneSource);
    // Match Window for background tabs, minimized groups, and icon-only flyouts.
    let shown = if clone_source { crate::panel_docking::window_menu_checked(app, id) } else { crate::panel_docking::is_shown(app, id) };
    let mut toggled = Vec::new();
    let props = ToggleProps { clone_source, shown, toggled: Outbox::new(&mut toggled) };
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
#[path = "../brush_picker_folders_remembered_tests.rs"]
mod folders_remembered_tests;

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

#[cfg(test)]
#[path = "../brush_picker_resize_tests.rs"]
mod resize_tests;

#[cfg(test)]
#[path = "../panels/brush_panel/picker_reveal_new_tests.rs"]
mod reveal_new_tests;

#[cfg(test)]
#[path = "../spot_healing_brush_popup_tests.rs"]
mod spot_healing_brush_popup_tests;

#[cfg(test)]
#[path = "brush_picker/chip_tool_change_tests.rs"]
mod chip_tool_change_tests;
