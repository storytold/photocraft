//! What a mouse button does with a painting tool. The left button paints. The right button never
//! paints with the tool unless it is told to: with a painting tool it opens the Brush Preset picker
//! at the pointer (Photoshop), or, with Preferences › Tools › Right-click with painting tools set
//! to Erase, a right drag with the Brush erases with the current brush (Krita, Paint). Each right
//! stroke is one `paint.stroke` with `"erase": true`, so one undo step, with the pen pressure and
//! tilt of a normal stroke.
//!
//! [`secondary_takes`] says what a secondary press does for the paint tool; [`context_popup`] is the
//! one router that says which popup a press the tool refused opens, for every canvas tool.

use craft::behavior::{PointerButton, PressPhase};
use craft::keymap::Mods;
use craft::ui::canvas::{ContextSource, tool_pass};
use craft::ui::runtime::env::Env;
use photocraft_engine::BrushSettings;
use photocraft_engine::prefs::RightClickPaint;
use photocraft_engine::preset_store::PresetStoreExt;
use photocraft_engine::presets::PresetsExt;

use crate::PhotocraftApp;
use crate::canvas_tool_menu::MenuKind;
use crate::state::Tool;

/// The brush is a tool option, kept per tool like Photoshop's options bar: switching from the
/// Brush to the Eraser saves the session brush for the old tool and loads the new tool's, so each
/// keeps its own size, hardness, mode, opacity, dynamics and smoothing. A tool seen for the
/// first time takes what the brush already has, at Photoshop's 10 % smoothing, unless it has its
/// own starting tip in [`fresh_brush`]. Other tools leave the brush alone.
///
/// The foreground and background colours, the erase flag and the stroke seed belong to the
/// session rather than to the tool, so a swap never carries them between tools: picking a colour
/// or painting with the Eraser works with any tool's brush.
pub fn sync_tool_brush(app: &mut PhotocraftApp) {
    let tool = app.ui.tool;
    forget_replaced_reset_pattern(app);
    initialize_new_brush(app);
    if let Some((brush, outgoing)) = brush_for_tool(app, tool) {
        *app.session.tools.brush = brush;
        finish_brush_switch(app, tool, outgoing);
    }
}

/// Once the live Brush's texture names another pattern than the one Reset Tool gave it, or none, forget that one: picking
/// it again is then the user's own choice. Another tool's brush says nothing about it.
pub(crate) fn forget_replaced_reset_pattern(app: &mut PhotocraftApp) {
    if app.ui.brush_tool == Tool::Brush && app.session.tools.brush.texture.pattern_id != app.ui.brush_reset_pattern {
        app.ui.brush_reset_pattern = None;
    }
}

/// The brush `tool` paints with now: the live brush when it is `tool`'s or `tool` has no brush of its
/// own, else the one `tool` takes over (the one it had when it was last active, or the one it starts
/// with). Stroke Path paints with it (#16182).
pub(crate) fn tool_brush(app: &PhotocraftApp, tool: Tool) -> BrushSettings {
    brush_for_tool(app, tool).map_or_else(|| (*app.session.tools.brush).clone(), |(brush, _)| brush)
}

/// Prepare the brush for a different painting tool before changing who owns the session brush:
/// the brush `tool` takes over and the outgoing tool's brush to save (a new Brush seeded with its
/// pressure defaults).
pub(crate) fn brush_for_tool(app: &PhotocraftApp, tool: Tool) -> Option<(BrushSettings, BrushSettings)> {
    if !has_brush_picker(tool) || app.ui.brush_tool == tool {
        return None;
    }
    // The live outgoing brush supplies the session fields and defaults for a first use.
    let current = (*app.session.tools.brush).clone();
    let outgoing_tool = app.ui.brush_tool;
    let mut outgoing = current.clone();
    if new_brush_pending(app) {
        // Another tool may be picked before Brush is ever used. Seed only the Brush's saved
        // slot, leaving the current brush that other tools inherit exactly as it was.
        brush_pressure_defaults(&mut outgoing);
    }
    let incoming = match app.ui.tool_brushes.iter().find(|(t, _)| *t == tool) {
        Some((_, b)) => {
            // A brush remembered from the previous run holds its stored tips as references:
            // load their full bitmaps (a missing one keeps painting with its preview).
            let mut b = session_fields(&current, b);
            let _ = app.session.load_brush_tips(&mut b);
            b
        }
        // A tool seen for the first time takes what the brush has, at Photoshop's smoothing, but
        // in Normal mode: each tool's Mode starts at Normal, so a Multiply Brush doesn't make the
        // first Pattern Stamp stroke multiply (or give Healing a mode its menu doesn't have).
        // The Pattern Stamp also starts at full opacity and flow (#12616): those fields are its own.
        // History Brush keeps opacity and flow, but starts with its own tip and bar controls (#12847, #12848).
        None if tool == Tool::HistoryBrush => {
            BrushSettings { opacity: current.opacity, flow: current.flow, build_up_rate: current.build_up_rate, ..fresh_brush(tool, &current) }
        }
        // The Brush, the Background Eraser, the Healing Brush, the Burn, Dodge and Sponge tools, the Clone
        // Stamp, the Smudge tool, the Sharpen tool, the Adjustment Brush and the Art History Brush start with their own measured tips
        // instead, as the whole brush Reset Tool gives them (#11911, #12099, #12671, #12684,
        // #13029, #12601, #12964, #12950, #12631); the Art History Brush's is at full opacity (#10263).
        // The Art History Brush's Angle and pressure toggles are its own bar controls, so they
        // start at 0° and off too, whatever the outgoing brush has (#12629).
        None if matches!(
            tool,
            Tool::Brush
                | Tool::BackgroundEraser
                | Tool::Healing
                | Tool::Burn
                | Tool::Dodge
                | Tool::Sponge
                | Tool::CloneStamp
                | Tool::Smudge
                | Tool::Sharpen
                | Tool::AdjustmentBrush
                | Tool::ArtHistoryBrush
                | Tool::SelectionBrush
        ) =>
        {
            fresh_brush(tool, &current)
        }
        // The Pencil starts with its own 1 px hard round (#12200) regardless of the Brush, keeping
        // the outgoing opacity.
        None if tool == Tool::Pencil => BrushSettings { opacity: current.opacity, ..fresh_brush(tool, &current) },
        // The Eraser starts with its Reset Tool tip and no smoothing (#11936), keeping the outgoing
        // opacity and flow as before (a first use's are not measured).
        None if tool == Tool::Eraser => BrushSettings { opacity: current.opacity, flow: current.flow, ..fresh_brush(tool, &current) },
        // Quick Selection starts with its own measured tip (#12928) at 30 px (#12929).
        None if tool == Tool::QuickSelection => first_quick_selection_brush(&current),
        None => {
            let fresh = BrushSettings::default();
            let (opacity, flow) = match tool {
                Tool::PatternStamp => (fresh.opacity, fresh.flow),
                _ => (current.opacity, current.flow),
            };
            // The Remove tool starts at its measured 19 px; the rest is the current brush (#12548).
            let size = if tool == Tool::Remove { REMOVE_TOOL_SIZE } else { current.size };
            // Blur, Sharpen and Remove have their own Pressure for Size control; they do not
            // inherit the outgoing brush's choice on first use.
            let pressure_size = !matches!(tool, Tool::Blur | Tool::Sharpen | Tool::Remove) && current.pressure_size;
            // The Brush preset's pressure-controlled size is the Brush's own (#17626): a tool first picked
            // after a Brush whose preset dynamics are untouched gets the generic ones, as before the preset.
            // The Healing Brush's Pen Pressure size is likewise its own (#23765).
            let untouched_preset = match outgoing_tool {
                Tool::Brush => current.shape_dynamics == brush_preset_dynamics(),
                Tool::Healing => current.shape_dynamics == pen_pressure_dynamics(),
                _ => false,
            };
            let shape_dynamics = if untouched_preset {
                BrushSettings::default().shape_dynamics
            } else if outgoing_tool == Tool::Eraser && current.shape_dynamics == brush_preset_dynamics() {
                // The Eraser preset's Tilt Scale and Minimum Roundness are its own (#28527); its Pen Pressure
                // size still carries over.
                pen_pressure_dynamics()
            } else {
                current.shape_dynamics.clone()
            };
            // So are the values four of its sections start from (#27447).
            let mut current = current;
            if outgoing_tool == Tool::Brush {
                let mut start = fresh_brush(Tool::Brush, &current);
                // Reset Tool gives the texture the first pattern of the library. Another one was picked since,
                // or none was given: a library pattern picked on a Brush that was never reset is a change.
                let texture = &current.texture;
                if texture.pattern_id.is_some() && texture.pattern_id == app.ui.brush_reset_pattern {
                    (start.texture.pattern, start.texture.pattern_id) = (texture.pattern.clone(), texture.pattern_id.clone());
                }
                if current.scattering == start.scattering {
                    current.scattering = fresh.scattering.clone();
                }
                if current.texture == start.texture {
                    current.texture = fresh.texture.clone();
                }
                if current.dual_brush == start.dual_brush {
                    current.dual_brush = fresh.dual_brush.clone();
                }
                if current.color_dynamics == start.color_dynamics {
                    current.color_dynamics = fresh.color_dynamics.clone();
                }
            }
            let mut b = BrushSettings {
                smoothing: first_smoothing(),
                mode: photocraft_color::BlendMode::Normal,
                // Behind is a Mode too: a Behind Brush doesn't make the first History Brush or
                // Pattern Stamp paint behind (CodeRabbit on #22020).
                behind: false,
                // Build-up starts off per tool, even when the tip comes from an airbrush.
                build_up: fresh.build_up,
                opacity,
                flow,
                size,
                pressure_size,
                shape_dynamics,
                ..current
            };
            // The Remove tool's Pressure for size toggle is its only size control: a pen-pressure or stylus size
            // control carried over from the outgoing brush would still size the dabs while the toggle reads off.
            if tool == Tool::Remove {
                crate::bg_eraser_popup::set_size_control(&mut b, crate::bg_eraser_popup::OFF);
            }
            // Color Replacement's size follows pen pressure from first use (#17785).
            if tool == Tool::ColorReplacement {
                // Enabling pressure must not wake dynamics that the outgoing tool had turned off.
                if !b.shape_dynamics.enabled {
                    b.shape_dynamics = Default::default();
                }
                crate::bg_eraser_popup::set_size_control(&mut b, crate::bg_eraser_popup::PEN_PRESSURE);
            }
            // The Spot Healing Brush starts with the measured tip (#12560); the rest of its brush
            // wasn't measured, so it is the current brush as for the other tools.
            if tool == Tool::SpotHealing {
                let (size, hardness, spacing) = HEALING_BRUSH_TIP;
                // A carried Dual Brush keeps its ratio to the tip, as any resize does.
                b.resize_with_dual_brush(size);
                (b.hardness, b.spacing, b.spacing_enabled) = (hardness, spacing, true);
                (b.angle, b.roundness) = (0.0, 1.0);
                b.tip = photocraft_engine::paint::TipShape::Round.into();
            }
            b
        }
    };
    Some((incoming, outgoing))
}

/// Save the outgoing tool's brush and give ownership of the session brush to the selected tool.
pub(crate) fn finish_brush_switch(app: &mut PhotocraftApp, tool: Tool, outgoing: BrushSettings) {
    // As `forget_replaced_reset_pattern`, on the brush being saved: a tool preset switches without a sync.
    if app.ui.brush_tool == Tool::Brush && outgoing.texture.pattern_id != app.ui.brush_reset_pattern {
        app.ui.brush_reset_pattern = None;
    }
    save_brush(app, app.ui.brush_tool, outgoing);
    // The picked preset belongs to the outgoing tool's brush: keep it with that tool, and take the
    // incoming tool's own (none for a brush not picked from a preset), so Update Brush can't
    // overwrite one tool's preset with another tool's brush. The engine keeps the set-aside
    // presets, so renaming or deleting a preset updates them too.
    let (outgoing, incoming) = (format!("{:?}", app.ui.brush_tool), format!("{tool:?}"));
    let tools = &mut app.session.tools;
    tools.tool_presets.retain(|(t, ..)| *t != outgoing);
    if let Some(name) = tools.current_preset.take() {
        tools.tool_presets.push((outgoing, name, tools.current_preset_occurrence));
    }
    let own = tools.tool_presets.iter().position(|(t, ..)| *t == incoming).map(|i| tools.tool_presets.remove(i));
    // The incoming tool's own preset of a shared name, not the outgoing tool's duplicate or its entry still loading.
    tools.current_preset_occurrence = own.as_ref().map_or(0, |(_, _, nth)| *nth);
    tools.current_preset = own.map(|(_, name, _)| name);
    tools.pending_preset_entry = None;
    app.session.tools.brush_changed();
    app.ui.brush_tool = tool;
}

/// A genuinely new Brush already owns the live brush, so the normal tool-swap path would
/// return before applying its preset. Initialize it only when selected, with no saved brush
/// or explicit session edits. Other startup owners and user brushes keep their exact settings.
pub(crate) fn initialize_new_brush(app: &mut PhotocraftApp) {
    if app.ui.tool == Tool::Brush && new_brush_pending(app) {
        // Preserve the existing launch tip; only the Brush's measured preset dynamics change.
        brush_pressure_defaults(&mut app.session.tools.brush);
        app.session.tools.brush_changed();
    }
}

fn new_brush_pending(app: &PhotocraftApp) -> bool {
    if app.ui.brush_tool != Tool::Brush
        || !app.session.prefs().last_brush.is_null()
        || app.session.tools.current_preset.is_some()
        || app.session.tools.brush_rev != 0
    {
        return false;
    }
    let current = &*app.session.tools.brush;
    let initial = BrushSettings {
        smoothing: first_smoothing(),
        color: current.color,
        color_cmyk: current.color_cmyk,
        background: current.background,
        erase: current.erase,
        seed: current.seed,
        ..Default::default()
    };
    *current == initial
}

/// The Brush and Eraser presets' measured Shape Dynamics (#17626, #28527), separate from either bar override.
fn brush_pressure_defaults(brush: &mut BrushSettings) {
    crate::bg_eraser_popup::set_size_control(brush, crate::bg_eraser_popup::PEN_PRESSURE);
    brush.shape_dynamics.tilt_scale = 2.0;
    brush.shape_dynamics.roundness.minimum = 0.25;
}

/// The Shape Dynamics `brush_pressure_defaults` gives, to tell an untouched Brush preset.
fn brush_preset_dynamics() -> photocraft_engine::paint::ShapeDynamics {
    let mut brush = BrushSettings::default();
    brush_pressure_defaults(&mut brush);
    brush.shape_dynamics
}

/// The default Shape Dynamics with the size following pen pressure: what the Healing Brush starts
/// with (#23765), to tell an untouched one.
fn pen_pressure_dynamics() -> photocraft_engine::paint::ShapeDynamics {
    let mut brush = BrushSettings::default();
    crate::bg_eraser_popup::set_size_control(&mut brush, crate::bg_eraser_popup::PEN_PRESSURE);
    brush.shape_dynamics
}

/// The outgoing brush, its preset's name and which of the presets of that name it is.
pub(crate) type BrushBeforeDefine = (BrushSettings, Option<String>, usize);

/// Keep the outgoing brush and its preset when Define Brush Preset will switch to Brush.
pub(crate) fn brush_before_define(app: &PhotocraftApp) -> Option<BrushBeforeDefine> {
    if !matches!(app.ui.tool, Tool::Move | Tool::ColorReplacement | Tool::BackgroundEraser | Tool::SpotHealing | Tool::Healing | Tool::QuickSelection) {
        return None;
    }
    // A Brush in Extra Tools is hidden from the toolbar, even if a shortcut can still select it.
    let toolbar = app.session.prefs().toolbar.layout().toolbar;
    if !toolbar.iter().flatten().any(|name| name == "Brush") {
        return None;
    }
    let selected = app.ui.presets_ui.selected.get(crate::panels::preset_browser::TOOL_PRESETS.id);
    if selected
        .and_then(|key| crate::preset_panels::tool_presets::row_index(app, key))
        .and_then(|at| app.session.presets().tool_presets.get(at))
        .is_some_and(|preset| Tool::from_name(&preset.tool) == Some(app.ui.tool))
    {
        return None;
    }
    let tools = &app.session.tools;
    Some(((*tools.brush).clone(), tools.current_preset.clone(), tools.current_preset_occurrence))
}

/// Move a successfully defined preset to Brush, saving the old tool's brush before the switch.
pub(crate) fn select_defined_brush(app: &mut PhotocraftApp, previous: BrushBeforeDefine) {
    let (previous_brush, previous_preset, previous_occurrence) = previous;
    let brush = std::mem::replace(&mut *app.session.tools.brush, previous_brush);
    let preset = std::mem::replace(&mut app.session.tools.current_preset, previous_preset);
    // Which same-named entry was defined: the tool switch resets it.
    let occurrence = std::mem::replace(&mut app.session.tools.current_preset_occurrence, previous_occurrence);
    crate::tool_memory::select(app, Tool::Brush);
    sync_tool_brush(app);
    *app.session.tools.brush = brush;
    app.session.tools.current_preset = preset;
    app.session.tools.current_preset_occurrence = occurrence;
    app.session.tools.brush_changed();
}

/// The commands that flip a Mixer Brush switch (#11959).
pub(crate) fn is_mixer_toggle(id: &str) -> bool {
    matches!(id, "brush.mixer.autoLoad" | "brush.mixer.autoClean" | "brush.mixer.sampleAllLayers")
}

/// Run a Mixer Brush switch command: only while the Mixer Brush is selected, as the reference application does.
/// With another tool its key changes neither tool's settings there (#13056); here the refusal says why.
pub(crate) fn run_mixer_toggle(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) -> photocraft_engine::Result<serde_json::Value> {
    if app.ui.tool != Tool::MixerBrush {
        return Err(photocraft_engine::EngineError::Other(tl!("Select the Mixer Brush to change its settings.").into()));
    }
    // An action or automation can pick the tool and run the switch before the next frame loads the tool's brush.
    sync_tool_brush(app);
    crate::jobs_ui::run_typed(app, id, params)
}

/// The brush `tool` had when it was last active.
fn save_brush(app: &mut PhotocraftApp, tool: Tool, brush: BrushSettings) {
    match app.ui.tool_brushes.iter_mut().find(|(t, _)| *t == tool) {
        Some(e) => e.1 = brush,
        None => app.ui.tool_brushes.push((tool, brush)),
    }
}

/// The session's own brush fields, which a tool swap never carries: the colours, the erase flag
/// and the stroke seed (a stroke's replay seed is the command's, not the tool's).
pub(crate) fn session_fields(current: &BrushSettings, brush: &BrushSettings) -> BrushSettings {
    BrushSettings { color: current.color, background: current.background, erase: current.erase, seed: current.seed, ..brush.clone() }
}

/// The Brush tool's tip after Reset Tool, as the reference measures it (#11810): size, hardness
/// and spacing of a 13 px soft round at 25 % spacing.
const BRUSH_TOOL_TIP: (f32, f32, f32) = (13.0, 0.0, 0.25);
/// The Mixer Brush's tip after Reset Tool (#11945): a 35 px soft round at 25 % spacing.
const MIXER_BRUSH_TIP: (f32, f32, f32) = (35.0, 0.0, 0.25);
/// The Eraser's tip after Reset Tool (#11936): a 13 px hard round at 25 % spacing, with no
/// smoothing.
const ERASER_TOOL_TIP: (f32, f32, f32) = (13.0, 1.0, 0.25);
/// The Background Eraser's tip after Reset Tool (#11911): a 13 px hard round at 25 % spacing.
const BACKGROUND_ERASER_TIP: (f32, f32, f32) = (13.0, 1.0, 0.25);
/// The Healing Brush's tip after Reset Tool (#12099): a 19 px hard round at 25 % spacing. The Spot
/// Healing Brush has the same measured tip (#12560).
const HEALING_BRUSH_TIP: (f32, f32, f32) = (19.0, 1.0, 0.25);
/// The Pencil tool's starting and Reset Tool tip, as the reference measures it (#12200): size,
/// hardness and spacing of a 1 px hard round at 25 % spacing.
const PENCIL_TOOL_TIP: (f32, f32, f32) = (1.0, 1.0, 0.25);
/// The Burn, Dodge and Sponge tools' tip after Reset Tool (#12671, #12684, #13029): a 65 px soft
/// round at 25 % spacing.
const TONING_TOOL_TIP: (f32, f32, f32) = (65.0, 0.0, 0.25);
/// Clone Stamp and History Brush reset to a 21 px soft round at 25 % spacing (#12601, #12847).
const CLONE_STAMP_AND_HISTORY_BRUSH_TIP: (f32, f32, f32) = (21.0, 0.0, 0.25);
/// The Art History Brush's tip after Reset Tool (#12631): a 21 px soft round at 25 % spacing.
const ART_HISTORY_BRUSH_TIP: (f32, f32, f32) = (21.0, 0.0, 0.25);
/// The Sharpen tool's tip after Reset Tool (#12950): a 13 px soft round at 25 % spacing.
const SHARPEN_TOOL_TIP: (f32, f32, f32) = (13.0, 0.0, 0.25);
/// The Remove tool's size after Reset Tool (#12548): 19 px. Its hardness and spacing are not
/// measured, so they stay the default brush's.
const REMOVE_TOOL_SIZE: f32 = 19.0;
/// The Smudge tool's tip after Reset Tool (#12964): a 13 px soft round at 25 % spacing.
const SMUDGE_TOOL_TIP: (f32, f32, f32) = (13.0, 0.0, 0.25);
/// The Color Replacement tool's measured tip after Reset Tool (#11932).
const COLOR_REPLACEMENT_TIP: (f32, f32, f32) = (13.0, 1.0, 0.25);
/// The Adjustment Brush's starting tip (#12519): a 100 px soft round (hardness 0 %). Its spacing
/// was not measured, so it stays the default brush's.
const ADJUSTMENT_BRUSH_TIP: (f32, f32) = (100.0, 0.0);
/// Quick Selection's own tip on first use, as its compact picker shows it (#12928): hardness 100 %
/// and spacing 25 %, at angle 0°.
const QUICK_SELECTION_TIP: (f32, f32) = (1.0, 0.25);
/// The Quick Selection tool's size on first use and after Reset Tool (#12929): 30 px. A reset
/// keeps its hardness, spacing and angle (#12929).
const QUICK_SELECTION_SIZE: f32 = 30.0;
/// The Pattern Stamp's tip after Reset Tool (#12868): a 21 px soft round at 25 % spacing.
const PATTERN_STAMP_TIP: (f32, f32, f32) = (21.0, 0.0, 0.25);

/// Quick Selection's brush the first time it is picked (#12928, #12929): its own tip at 30 px, with
/// the session's own fields of `current`.
pub(crate) fn first_quick_selection_brush(current: &BrushSettings) -> BrushSettings {
    let (hardness, spacing) = QUICK_SELECTION_TIP;
    BrushSettings { hardness, spacing, angle: 0.0, ..fresh_brush(Tool::QuickSelection, current) }
}

/// `tool`'s brush as it starts out (Reset Tool, #2825): the default brush at Photoshop's
/// smoothing, with the session's own fields of `current`. The Brush tool's tip is
/// [`BRUSH_TOOL_TIP`], the Mixer Brush's [`MIXER_BRUSH_TIP`] and measured mixer settings, the
/// Eraser's [`ERASER_TOOL_TIP`] with no smoothing, the Background Eraser's [`BACKGROUND_ERASER_TIP`], the Healing and Spot Healing
/// Brushes' [`HEALING_BRUSH_TIP`], the Burn, Dodge and Sponge tools' [`TONING_TOOL_TIP`], Clone Stamp and History Brush's
/// [`CLONE_STAMP_AND_HISTORY_BRUSH_TIP`] and the Art History Brush's [`ART_HISTORY_BRUSH_TIP`], both with no
/// smoothing, the Remove tool's size [`REMOVE_TOOL_SIZE`], the Smudge tool's [`SMUDGE_TOOL_TIP`],
/// the Sharpen tool's [`SHARPEN_TOOL_TIP`],
/// the Color Replacement tool's [`COLOR_REPLACEMENT_TIP`] and the Pencil's [`PENCIL_TOOL_TIP`].
/// The Pattern Stamp's [`PATTERN_STAMP_TIP`] comes back on Reset Tool only (#12868). Quick
/// Selection gets [`QUICK_SELECTION_SIZE`] but keeps its hardness, spacing and angle (#12929);
/// the History Brush keeps the default tip, with its size following pen pressure (#17824); the
/// other tools keep the default tip.
pub(crate) fn fresh_brush(tool: Tool, current: &BrushSettings) -> BrushSettings {
    let mut brush = BrushSettings { smoothing: first_smoothing(), ..BrushSettings::default() };
    match tool {
        Tool::Brush => {
            (brush.size, brush.hardness, brush.spacing) = BRUSH_TOOL_TIP;
            brush_pressure_defaults(&mut brush);
            // What its sections that are off start from once they are turned on (#27447).
            use photocraft_engine::paint::MaskMode;
            brush.scattering.scatter.jitter = 0.3;
            brush.texture.each_tip = true;
            brush.texture.mode = MaskMode::Height;
            brush.dual_brush.mode = MaskMode::ColorBurn;
            brush.dual_brush.flip = true;
            brush.dual_brush.size = 25.0;
            brush.color_dynamics.per_tip = false;
        }
        Tool::MixerBrush => {
            (brush.size, brush.hardness, brush.spacing) = MIXER_BRUSH_TIP;
            brush.mixer.wet = 0.8;
            brush.mixer.load = 0.75;
            brush.mixer.mix = 0.9;
            brush.mixer.flow = 1.0;
            brush.mixer.load_after_stroke = true;
            brush.mixer.clean_after_stroke = true;
            brush.mixer.sample_all_layers = false;
            brush.transfer.enabled = true;
            brush.transfer.flow.control = photocraft_engine::paint::brush::Control::PenPressure;
        }
        Tool::Eraser => {
            (brush.size, brush.hardness, brush.spacing) = ERASER_TOOL_TIP;
            brush.smoothing.amount = 0.0;
            // The preset scales size with pressure independently of the options-bar override (#17664).
            // Its Tilt Scale and Minimum Roundness are the Brush preset's too (#28527).
            brush_pressure_defaults(&mut brush);
        }
        Tool::BackgroundEraser => (brush.size, brush.hardness, brush.spacing) = BACKGROUND_ERASER_TIP,
        Tool::Healing => {
            (brush.size, brush.hardness, brush.spacing) = HEALING_BRUSH_TIP;
            // Its compact popup's "Size:" starts at Pen Pressure (#23765).
            crate::bg_eraser_popup::set_size_control(&mut brush, crate::bg_eraser_popup::PEN_PRESSURE);
        }
        Tool::SpotHealing => (brush.size, brush.hardness, brush.spacing) = HEALING_BRUSH_TIP,
        Tool::Pencil => {
            (brush.size, brush.hardness, brush.spacing) = PENCIL_TOOL_TIP;
            // Its preset follows pen pressure even with both options-bar overrides off (#17764).
            crate::bg_eraser_popup::set_size_control(&mut brush, crate::bg_eraser_popup::PEN_PRESSURE);
        }
        Tool::Burn | Tool::Dodge | Tool::Sponge => (brush.size, brush.hardness, brush.spacing) = TONING_TOOL_TIP,
        Tool::Smudge => (brush.size, brush.hardness, brush.spacing) = SMUDGE_TOOL_TIP,
        Tool::Sharpen => (brush.size, brush.hardness, brush.spacing) = SHARPEN_TOOL_TIP,
        // Its own starting tip, separate from the Brush tool's (#20339).
        Tool::SelectionBrush => {
            use photocraft_engine::selection_brush_cmds as sb;
            (brush.size, brush.hardness) = (sb::DEFAULT_SIZE, sb::DEFAULT_HARDNESS / 100.0);
        }
        Tool::ColorReplacement => {
            (brush.size, brush.hardness, brush.spacing) = COLOR_REPLACEMENT_TIP;
            // Its popup's "Size:" starts at Pen Pressure, so strokes thin with lighter pressure (#11931, #17785).
            crate::bg_eraser_popup::set_size_control(&mut brush, crate::bg_eraser_popup::PEN_PRESSURE);
        }
        Tool::CloneStamp | Tool::HistoryBrush => {
            (brush.size, brush.hardness, brush.spacing) = CLONE_STAMP_AND_HISTORY_BRUSH_TIP;
            brush.smoothing.amount = 0.0;
        }
        Tool::ArtHistoryBrush => {
            (brush.size, brush.hardness, brush.spacing) = ART_HISTORY_BRUSH_TIP;
            brush.smoothing.amount = 0.0;
            // Its preset scales size with pen pressure while both bar toggles are off (#18333).
            crate::bg_eraser_popup::set_size_control(&mut brush, crate::bg_eraser_popup::PEN_PRESSURE);
        }
        Tool::PatternStamp => {
            (brush.size, brush.hardness, brush.spacing) = PATTERN_STAMP_TIP;
            brush.smoothing.amount = 0.0;
        }
        Tool::Remove => brush.size = REMOVE_TOOL_SIZE,
        Tool::AdjustmentBrush => (brush.size, brush.hardness) = ADJUSTMENT_BRUSH_TIP,
        Tool::QuickSelection => {
            brush.size = QUICK_SELECTION_SIZE;
            brush.hardness = current.hardness;
            brush.spacing = current.spacing;
            brush.angle = current.angle;
        }
        _ => {}
    }
    // The History Brush's tip follows pen pressure from its Shape Dynamics, not from the options bar's
    // Pressure for Size (#17824).
    if tool == Tool::HistoryBrush {
        crate::bg_eraser_popup::set_size_control(&mut brush, crate::bg_eraser_popup::PEN_PRESSURE);
    }
    session_fields(current, &brush)
}

/// Photoshop's 10 % stroke smoothing, what a tool's brush starts at.
fn first_smoothing() -> photocraft_engine::paint::brush::Smoothing {
    photocraft_engine::paint::brush::Smoothing { amount: 0.1, ..Default::default() }
}

#[cfg(test)]
#[path = "../history_brush_reset_tip_tests.rs"]
mod history_brush_reset_tip_tests;

/// Does a stroke with `tool` starting now paint in Photoshop's Clear mode, erasing with its own
/// brush (#3439)? Clear chosen in its Mode dropdown, or `~` held (`hold_keys::erase_key`).
pub fn clears(app: &PhotocraftApp, tool: Tool) -> bool {
    let chosen = match tool {
        Tool::Brush => app.ui.tool_options.brush_clear,
        Tool::Pencil => app.ui.tool_options.pencil_clear,
        _ => false,
    };
    crate::hold_keys::erases_while_held(tool) && (chosen || app.held_erase)
}

/// Tools with the options-bar brush chip, which opens the Brush Preset picker.
pub fn has_brush_picker(tool: Tool) -> bool {
    tool.is_brushlike() || matches!(tool, Tool::QuickSelection | Tool::SelectionBrush)
}

/// Whether a brush preset can be made from the current tool (#28237): the painting, stamp, history, focus and toning tools
/// and the Eraser outside its Block mode, which erases a fixed square. The other tools with a brush have no preset of
/// their own: Quick Selection, the healing brushes, the Background Eraser and Color Replacement open the compact brush
/// popup, the Selection Brush a Size and Hardness one, and the Remove tool none.
pub(crate) fn has_brush_preset(app: &PhotocraftApp) -> bool {
    match app.ui.tool {
        Tool::Eraser => app.ui.tool_options.eraser_mode != "block",
        Tool::QuickSelection | Tool::SelectionBrush | Tool::Healing | Tool::SpotHealing => false,
        Tool::BackgroundEraser | Tool::ColorReplacement | Tool::Remove => false,
        tool => has_brush_picker(tool),
    }
}

/// Tools whose canvas right-click opens the Brush Preset picker: the painting tools. The Quick
/// Selection tool has the picker too, but its right-click opens the selection menu (#7268); the
/// Selection Brush's right-click opens nothing (#20339), nor does the Remove tool's: its bar has
/// no preset picker, and a preset could bring back a pen-pressure size its Pressure for size
/// toggle would read as off (#12547).
pub fn right_click_picker(tool: Tool) -> bool {
    has_brush_picker(tool) && !crate::canvas_tool_menu::applies(tool) && !matches!(tool, Tool::SelectionBrush | Tool::Remove)
}

#[derive(Clone, Copy)]
pub(crate) enum ColorHudPress {
    Open,
    Spend,
}

/// The measured Shift+Alt secondary press on tools outside the existing paint HUD path.
pub(crate) fn color_hud_press(tool: Tool, button: PointerButton, mods: Mods) -> Option<ColorHudPress> {
    if button != PointerButton::Secondary || !mods.shift || !mods.alt || mods.cmd || mods.ctrl {
        return None;
    }
    match tool {
        Tool::Gradient | Tool::PaintBucket | Tool::Type | Tool::Eyedropper | Tool::Pen | Tool::Rectangle | Tool::Hand => Some(ColorHudPress::Open),
        Tool::Move | Tool::RectMarquee | Tool::Lasso | Tool::MagicWand | Tool::Zoom => Some(ColorHudPress::Spend),
        _ => None,
    }
}

/// Does a right-button drag with `tool` erase (rather than open the picker)?
pub fn right_erases(app: &PhotocraftApp, tool: Tool) -> bool {
    matches!(tool, Tool::Brush | Tool::Eraser) && app.session.prefs().tools.right_click_with_painting_tools == RightClickPaint::Erase
}

/// What a secondary press does for the paint tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SecondaryUse {
    /// A right stroke that erases with the current brush (the Erase preference).
    Erase,
    /// The Alt+right brush resize drag.
    Resize,
    /// Shift+Alt+right: Photoshop's HUD Color Picker, which stays up until the button is released.
    Hud,
    /// The press is not the paint tool's: it reaches the canvas menu as a context press.
    None,
}

/// What a secondary press of `tool` with `mods` held (the press's, latched modifiers included)
/// does for the paint tool. The order is the rule's: a brush mode menu press and a layer list press
/// (Cmd, or the Move tool) are menus, so neither erases nor resizes; a resize beats the erase; the
/// HUD is the Shift+Alt press of a tool whose right click is the picker, unless the right button
/// erases.
pub(crate) fn secondary_takes(app: &PhotocraftApp, tool: Tool, mods: Mods) -> SecondaryUse {
    // The press has no document point here: a plain bucket press over the pasteboard is no paint
    // press either way (`context_popup` tells the two menus apart).
    if crate::brush_mode_menu::opens_on(app, tool, mods, None) {
        return SecondaryUse::None;
    }
    let layer_menu = crate::layer_pick_ui::is_gesture(tool, mods);
    // Block mode still takes Alt+right as Resize so the paint tool claims the press; the resize
    // itself is a no-op there (`brush_resize`, #17696).
    if crate::brush_resize::PaintResize::takes(app, craft::behavior::PointerButton::Secondary, mods) {
        return SecondaryUse::Resize;
    }
    // Cmd beats Erase: the layer list is `layer_pick_ui::is_gesture`'s.
    let erase = right_erases(app, tool) && !layer_menu;
    if erase {
        return SecondaryUse::Erase;
    }
    if right_click_picker(tool) && !layer_menu && mods.shift && mods.alt {
        return SecondaryUse::Hud;
    }
    SecondaryUse::None
}

/// The popup a context press opens.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ContextPopup {
    /// A canvas menu of this kind.
    Menu(MenuKind),
    /// The Brush Preset picker.
    BrushPicker,
    /// The gradient preset picker of the Gradient tool (#12013).
    GradientPicker,
}

fn type_background_click_id(app: &PhotocraftApp) -> Option<(egui::Id, egui::Id)> {
    let canvas = super::document_display::CanvasHost::primary(app, app.session.active_index()?).canvas_id();
    Some((canvas, canvas.with(("type background click", app.ctx().viewport_id()))))
}

/// Carry the Type controls' background release to the context router in this canvas pass (#19576).
pub(crate) fn note_type_background_release(app: &PhotocraftApp, ui: &egui::Ui) {
    let Some(input) = tool_pass(&Env::of(ui).view()) else { return };
    let Some((canvas, key)) = type_background_click_id(app) else { return };
    if input.id != canvas {
        return;
    }
    let PressPhase::Release { start, pos, click: true, .. } = input.press.phase else { return };
    if start.button != PointerButton::Secondary {
        return;
    }
    let Some(space) = input.space else { return };
    let at = space.view.to_doc(pos);
    let pass = ui.ctx().cumulative_pass_nr();
    ui.ctx().data_mut(|data| data.insert_temp(key, (pass, [at.x, at.y])));
}

fn take_type_background_release(app: &PhotocraftApp, doc: [f64; 2]) -> bool {
    let Some((_, key)) = type_background_click_id(app) else { return false };
    let pass = app.ctx().cumulative_pass_nr();
    app.ctx().data_mut(|data| {
        if data.get_temp::<(u64, [f64; 2])>(key) != Some((pass, doc)) {
            return false;
        }
        data.remove_temp::<(u64, [f64; 2])>(key).is_some()
    })
}

/// The popup a context press (a press its tool refused, or a press with no tool use) of `tool` with
/// `mods` held at document point `doc` opens, in the order the canvas menus have: the brush mode
/// menu; the layer list of Cmd, the Move tool or the Artboard tool inside a board (the pasteboard colour menu off the image without
/// Cmd); nothing over a Magnetic Lasso border being drawn; a pending crop's menu, also outside the
/// image; the pasteboard menu; the view menu of the Zoom and Hand tools; the Brush Preset picker of
/// the painting tools; and the tool's own menu, the type edit menu or the type layer menu. Guide
/// menus come from the guides' own output and transform menus from the transform box.
pub(crate) fn context_popup(app: &mut PhotocraftApp, tool: Tool, mods: Mods, doc: [f64; 2], source: ContextSource) -> Option<ContextPopup> {
    use crate::canvas_tool_menu as menu;
    // Puppet Warp's pin menu, opened earlier in the pass, takes the right-click (#16734).
    if crate::puppet_ui::menu_open(app) {
        return None;
    }
    // Over the warp grid the transform menu in its Warp form opens instead (#12493).
    if crate::transform_tool::warp_grid_menu(app) {
        return None;
    }
    if crate::brush_mode_menu::opens_on(app, tool, mods, Some(doc)) {
        // A Shift+right-click over a live Gradient fill leaves its canvas controls in place (#17507).
        if tool == Tool::Gradient
            && !app.ui.tool_options.gradient_classic
            && app.session.active().is_some_and(|st| {
                st.doc.mode == photocraft_doc::ColorMode::Rgb
                    && st.doc.depth == photocraft_doc::SampleType::U8
                    && (0.0..f64::from(st.doc.size.width)).contains(&doc[0])
                    && (0.0..f64::from(st.doc.size.height)).contains(&doc[1])
            })
            && super::paint_target(app).as_str() == Some("pixels")
            && crate::gradient_ui::fill_layer_active(app)
        {
            return None;
        }
        return Some(ContextPopup::Menu(MenuKind::BrushMode { plain: !crate::brush_mode_menu::is_gesture(tool, mods) }));
    }
    // Gradient Ctrl+Alt+right-click opens nothing, on or off the image (#17509).
    if mods.alt && crate::layer_pick_ui::is_gradient_ctrl_gesture(tool, mods) {
        return None;
    }
    // Alt+right-click with the Move tool selects the topmost layer under the pointer at once,
    // without the menu, also inside a group with Auto-Select on Group (#8484). On the pasteboard
    // its colour menu opens instead, also where a fill layer (which covers every point) would be
    // hit: nothing shows there to pick.
    if tool == Tool::Move && source == ContextSource::Pointer && mods.alt && !mods.cmd && !mods.ctrl && !mods.shift {
        if menu::pasteboard_at(app, tool, doc) {
            return Some(ContextPopup::Menu(MenuKind::Pasteboard));
        }
        if crate::layer_pick_ui::select_topmost(app, doc[0], doc[1]) {
            return None;
        }
    }
    if crate::layer_pick_ui::is_artboard_gesture(app, tool, mods, doc) {
        let layers = crate::layer_pick_ui::layers_at(app, doc[0], doc[1]);
        if !layers.is_empty() {
            return Some(ContextPopup::Menu(MenuKind::Layers { layers, depth: Vec::new(), isolate: true }));
        }
    }
    if crate::layer_pick_ui::is_gesture(tool, mods) {
        let layers = crate::layer_pick_ui::layers_at(app, doc[0], doc[1]);
        if !layers.is_empty() {
            // Gradient Ctrl(+Shift)+right-click (#17509) and a plain Move right-click (#27740) end
            // with Isolate Layers like the Frame tool. A macOS Control-click is a plain right-click.
            let isolate = crate::layer_pick_ui::is_gradient_ctrl_gesture(tool, mods) || (tool == Tool::Move && Mods { ctrl: false, ..mods } == Mods::NONE);
            return Some(ContextPopup::Menu(MenuKind::Layers { layers, depth: Vec::new(), isolate }));
        }
        return (!mods.cmd && menu::pasteboard_at(app, tool, doc)).then_some(ContextPopup::Menu(MenuKind::Pasteboard));
    }
    if menu::magnetic_drawing(app) {
        return None;
    }
    if tool == Tool::Crop && crate::crop_ui::pending(app) {
        let presets = crate::crop_presets::user_presets(app).into_iter().map(|preset| preset.name).collect();
        return Some(ContextPopup::Menu(MenuKind::Crop { presets }));
    }
    if menu::pasteboard_at(app, tool, doc) {
        return Some(ContextPopup::Menu(MenuKind::Pasteboard));
    }
    // A pending Perspective Crop quad: Crop / Cancel (#11805).
    if tool == Tool::PerspectiveCrop && crate::perspective_crop_ui::quad(app).is_some() {
        return Some(ContextPopup::Menu(MenuKind::PerspectiveCrop));
    }
    // #19567: Alt alone over the image does not open the marquee or lasso selection menu.
    if source == ContextSource::Pointer
        && mods == Mods::ALT
        && matches!(
            tool,
            Tool::RectMarquee
                | Tool::EllipseMarquee
                | Tool::SingleRowMarquee
                | Tool::SingleColumnMarquee
                | Tool::Lasso
                | Tool::PolygonLasso
                | Tool::MagneticLasso
        )
        && super::tool_feedback::has_selection(app)
    {
        return None;
    }
    if menu::is_view_tool(tool) {
        return Some(ContextPopup::Menu(MenuKind::View));
    }
    // A waiting Remove stroke takes no right-click: nothing opens over its tint (#12551).
    if right_click_picker(tool) && !crate::retouch_ui::remove_pending_live(app) {
        return Some(ContextPopup::BrushPicker);
    }
    // The Gradient tool opens its preset picker, in both modes, whatever the layer but a live gradient fill, also on
    // the pasteboard (#12013, #17508).
    if tool == Tool::Gradient && crate::gradient_ui::right_click_picks_preset(app) {
        return Some(ContextPopup::GradientPicker);
    }
    if menu::editing_text(app, tool) {
        if source == ContextSource::Pointer && mods == Mods::NONE && take_type_background_release(app, doc) {
            crate::type_tool::commit(app);
            menu::close_stale(app);
            return None;
        }
        return Some(ContextPopup::Menu(MenuKind::TypeEdit { spelling: None }));
    }
    if menu::type_layer_at(app, tool, doc).is_some() || menu::type_menu_shape_at(app, tool, doc).is_some() {
        return Some(ContextPopup::Menu(MenuKind::TypeLayer { shape: menu::TypeShape::Other }));
    }
    menu::applies(tool).then_some(ContextPopup::Menu(MenuKind::Tool))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "type_right_click_on_shape_tests.rs"]
mod type_right_click_on_shape_tests;

#[cfg(test)]
#[path = "selection_alt_right_click_tests.rs"]
mod selection_alt_right_click_tests;

#[cfg(test)]
#[path = "type_edit_right_click_outside_tests.rs"]
mod type_edit_right_click_outside_tests;

#[cfg(test)]
#[path = "define_brush_preset_tool_switch_tests.rs"]
mod define_brush_preset_tool_switch_tests;

#[cfg(test)]
#[path = "../pencil_reset_defaults_tests.rs"]
mod pencil_reset_defaults_tests;

#[cfg(test)]
#[path = "remove_right_click_tests.rs"]
mod remove_right_click_tests;

#[cfg(test)]
#[cfg(test)]
#[path = "../tools/brush_default_pressure_tests.rs"]
mod brush_default_pressure_tests;

#[cfg(test)]
#[path = "../tools/eraser_default_pressure_size_tests.rs"]
mod eraser_default_pressure_size_tests;

#[cfg(test)]
#[path = "history_brush_default_pressure_size_tests.rs"]
mod history_brush_default_pressure_size_tests;

#[cfg(test)]
#[path = "../mixer_toggle_other_tool_tests.rs"]
mod mixer_toggle_other_tool_tests;

#[cfg(test)]
#[path = "build_up_first_use_tests.rs"]
mod build_up_first_use_tests;
