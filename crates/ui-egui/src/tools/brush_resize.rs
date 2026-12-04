//! Photoshop's on-canvas brush resize (#231, #297): with a painting tool, Alt+right-drag
//! (Windows, Linux) or Control+Option+drag (macOS; Control+Alt+drag works everywhere) changes the
//! brush instead of painting. Left and right set the diameter, up and down the hardness (the opacity
//! with "Vary Round Brush Hardness on HUD" off). The gesture, its rates and its readout rows are the
//! framework's `BrushResize`; this file applies its steps to the brush and shows its falloff preview.
//!
//! The change is `tools.setBrush` calls sharing one `coalesce` key, so the whole drag is one
//! journal entry (Rule 1) and, the brush being tool state, no history step. Krita's ⇧+drag (the
//! request in #231) is not used: ⇧ is Photoshop's straight-line modifier for painting tools.

use craft::behavior::{GesturePhase, PointerButton};
use craft::keymap::Mods;
use craft::ui::canvas::{ToolContext, ToolPointer};
use craft::ui::canvas_controls::CanvasControlWords;
use craft::ui::canvas_controls::brush::{BrushDimensions, BrushLevel, BrushResize, BrushResizeOptions, ResizeStep, TipFalloff};
use craft::ui::contract::Show as _;
use craft::ui::runtime::env::UnitKind;
use craft::ui::style::DataColor;
use photocraft_engine::paint::MAX_BRUSH_SIZE;

use crate::PhotocraftApp;
use crate::state::Tool;

/// Screen points of vertical drag that take the hardness from 0 % to 100 %: Photoshop's rate of
/// 0.25 % per screen point (#11891, #17569), where 50 points down from 0 % give 13 % and 150 points
/// give 38 %.
const HARDNESS_TRAVEL: f32 = 400.0;
/// Screen points of vertical drag that take the opacity from 0 % to 100 % when "Vary Round Brush
/// Hardness on HUD" is off.
const OPACITY_TRAVEL: f32 = 400.0;
/// Screen points of vertical drag that take the Color Replacement Tolerance from 0 % to 100 % when "Vary Round Brush
/// Hardness on HUD" is off: the reference's 0.25 % per screen point, where 50 points down from 30 % give 43 % (#17760).
const TOLERANCE_TRAVEL: f32 = 400.0;
/// The overlay alpha of the preview tint.
const TINT_ALPHA: u8 = 110;

/// The brush resize drag of the painting tools, kept in `PhotocraftApp::brush_resize`. The painting tool takes it
/// out of the app for each call, so its methods get the app as an argument.
#[derive(Default)]
pub(crate) struct PaintResize {
    resize: BrushResize,
    /// Numbers the drags: the `coalesce` key of one drag's `tools.setBrush` calls.
    key: u64,
    /// The Color Replacement Tolerance when the drag began, put back as it was on a cancel (#17760).
    start_tolerance: Option<f32>,
    /// The exact starting opacity, restored on cancel only if the drag changed it.
    start_opacity: f32,
    opacity_changed: bool,
}

/// Tools the gesture resizes: every painting tool, and Quick Selection (it has a brush too).
fn applies(tool: Tool) -> bool {
    tool.is_brushlike() || tool == Tool::QuickSelection
}

/// Whether the live tip is a sampled (image) tip.
fn sampled_tip(app: &PhotocraftApp) -> bool {
    app.session.tools.brush.tip.bitmap().is_some()
}

/// Mixer Brush with a sampled tip: vertical HUD drag changes nothing (#17737); the readout still names Opacity.
fn mixer_sampled(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::MixerBrush && sampled_tip(app)
}

/// Whether "Vary Round Brush Hardness on HUD" is on: the vertical movement takes the hardness, else the opacity.
/// A Mixer sampled tip never varies hardness (#17737).
fn varies_hardness(app: &PhotocraftApp) -> bool {
    !mixer_sampled(app) && app.session.prefs().tools.vary_round_brush_hardness_on_hud
}

/// Whether the level row is the Color Replacement Tolerance: the tool has no opacity, and the reference's "Opacity"
/// row shows and, with "Vary Round Brush Hardness on HUD" off, changes its Tolerance (#17760).
fn levels_tolerance(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::ColorReplacement
}

/// How a resize behaves for the current preferences.
fn options(app: &PhotocraftApp) -> BrushResizeOptions {
    let options = BrushResizeOptions::new(f64::from(MAX_BRUSH_SIZE));
    // Mixer+sampled: Opacity row for the readout; zero travel keeps the level fixed (#17737).
    let options = if mixer_sampled(app) {
        options.level(BrushLevel::Opacity).travel(0.0)
    } else if varies_hardness(app) {
        options.level(BrushLevel::Hardness).travel(HARDNESS_TRAVEL)
    } else if levels_tolerance(app) {
        options.level(BrushLevel::Opacity).travel(TOLERANCE_TRAVEL)
    } else {
        let travel = if app.session.prefs().tools.disable_brush_opacity_on_hud { 0.0 } else { OPACITY_TRAVEL };
        options.level(BrushLevel::Opacity).travel(travel)
    };
    // Preferences ▸ Cursors ▸ Brush Preview colour; red, as in Photoshop, when it is unreadable.
    let [r, g, b] =
        crate::color_picker_ui::parse_hex(&app.session.prefs().cursors.brush_preview_color).map_or([255, 0, 0], |c| c.map(|v| (v * 255.0).round() as u8));
    options.tint(DataColor::new(egui::Color32::from_rgba_unmultiplied(r, g, b, TINT_ALPHA)))
}

impl PaintResize {
    /// Whether the painting `tool` takes a press of `button` with `mods` held: the gesture's buttons and chords, on a
    /// tool the gesture resizes.
    pub(crate) fn takes(tool: Tool, button: PointerButton, mods: Mods) -> bool {
        applies(tool) && BrushResize::takes(button, mods)
    }

    /// Whether a press of `button` with `mods` on the painting `tool` is the resize gesture's chord (Ctrl+Alt with the
    /// primary button): the tool takes that press even where it would hand the press to the ⌘ stand-in.
    pub(crate) fn chord(tool: Tool, button: PointerButton, mods: Mods) -> bool {
        applies(tool) && BrushResize::chord(button, mods)
    }

    /// Whether a resize runs.
    pub(crate) fn active(&self) -> bool {
        self.resize.active()
    }

    /// A press: begins a resize when it is the gesture's chord on a tool it resizes, and says whether it did, so the
    /// tool paints nothing.
    pub(crate) fn press(&mut self, app: &mut PhotocraftApp, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> bool {
        if !applies(app.ui.tool) || !BrushResize::chord(pointer.button, pointer.mods) {
            return false;
        }
        let Some(space) = cx.space() else { return false };
        let brush = &app.session.tools.brush;
        let tolerance = app.ui.tool_options.cr_tolerance;
        let level = if mixer_sampled(app) {
            brush.opacity
        } else if varies_hardness(app) {
            brush.hardness
        } else if levels_tolerance(app) {
            tolerance / 100.0
        } else {
            brush.opacity
        };
        // The drag starts from the whole percent the readout shows (#17569): the brush keeps the
        // level as `f32`, where 38 % is a hair below 0.38, which would round a 25.5 % result down.
        let level = (f64::from(level) * 100.0).round() / 100.0;
        let start = BrushDimensions::new(f64::from(brush.size), level);
        if self.resize.begin(&space.view, pointer.pos, start, &options(app)).is_none() {
            return false;
        }
        self.key += 1;
        self.start_tolerance = levels_tolerance(app).then_some(tolerance);
        self.start_opacity = brush.opacity;
        self.opacity_changed = false;
        self.hud(app, cx);
        true
    }

    /// The pointer moved during a resize. Applies only the movement this call carries: a pass without pointer input
    /// does not call it, so a second pass in a frame sets nothing again.
    pub(crate) fn drag(&mut self, app: &mut PhotocraftApp, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Some(space) = cx.space() else { return };
        let step = self.resize.track(&space.view, pointer.pos);
        self.apply(app, step);
        self.hud(app, cx);
    }

    /// The button came up: the last values stay.
    pub(crate) fn release(&mut self, app: &mut PhotocraftApp, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Some(space) = cx.space() else { return };
        let step = self.resize.finish(&space.view, pointer.pos);
        self.apply(app, step);
    }

    /// Escape or a lost pointer: the values the resize started from go back.
    pub(crate) fn cancel(&mut self, app: &mut PhotocraftApp, _cx: &mut ToolContext<'_>) {
        let step = self.resize.cancel();
        self.apply(app, step);
    }

    /// Asks for the diameter and level readout beside the pointer while a resize runs. `hud`, not `readout`: Show
    /// Transformation Values never hides it. The request lasts one pass, so the tool repeats it every pass.
    /// The Background Eraser gets a third row, Opacity, which reads the tool's Tolerance (#18053); so does Color
    /// Replacement, showing its Tolerance (#17760).
    pub(crate) fn hud(&self, app: &PhotocraftApp, cx: &mut ToolContext<'_>) {
        if !self.resize.active() {
            return;
        }

        let words = cx.words::<CanvasControlWords>();
        let mut rows = self.resize.readout_rows(&cx.units(), &words);
        // The reference's third row is there beside a Hardness row; with "Vary Round Brush Hardness on HUD" off the
        // level row is already Opacity, and a second one would repeat it.
        // The tool has no opacity: the row shows its Tolerance, at every value, 0 and 100 % included (#18053).
        if app.ui.tool == Tool::BackgroundEraser && varies_hardness(app) {
            let opacity = cx.units().percent(f64::from(app.ui.tool_options.bg_tolerance));
            rows.push((words.opacity.clone(), opacity));
        }
        if levels_tolerance(app) && varies_hardness(app) {
            let tolerance = cx.units().text(UnitKind::Percent, f64::from(app.ui.tool_options.cr_tolerance), 0..=0);
            rows.push((words.opacity.clone(), tolerance));
        }
        cx.hud(rows);
    }

    /// The falloff preview at the press point, shown in the canvas body (`brush_feedback::show`). Nothing while no
    /// resize runs.
    pub(crate) fn show_preview(&self, ui: &mut egui::Ui, app: &PhotocraftApp, rect: egui::Rect) {
        // The brush already holds the resize's current values: each step is applied as it comes.
        let brush = &app.session.tools.brush;
        let (radius, hardness) = (brush.size / 2.0, brush.hardness);
        let (core, _) = photocraft_paint::tip_shape(radius, hardness);
        let reach = photocraft_paint::tip_reach(radius, hardness).max(core);
        // Mixer sampled tip: outline only, no fill (#17737).
        let falloff = if mixer_sampled(app) {
            let rim = f64::from(reach);
            TipFalloff::sampled(rim, rim, move |d| if (d - rim).abs() <= 1.5 { 1.0 } else { 0.0 })
        } else {
            TipFalloff::sampled(f64::from(core), f64::from(reach), |d| photocraft_paint::tip_falloff(d as f32, radius, hardness))
        };
        if let Some(preview) = self.resize.preview(&falloff) {
            preview.show_at(ui, rect);
        }
    }

    /// Sets the brush to the step's values: an `Update` or `Commit` that changed them, or a `Cancel`'s start values.
    fn apply(&mut self, app: &mut PhotocraftApp, step: Option<ResizeStep>) {
        let Some(step) = step else { return };
        let cancel = step.phase == GesturePhase::Cancel;
        if !step.changed && !cancel {
            return;
        }
        let vary = varies_hardness(app);
        let tolerance = !vary && self.start_tolerance.is_some();
        let size = step.dimensions.diameter.round() as f32;
        // Whole percent, like the readout and the options bar.
        let level = ((step.dimensions.level * 100.0).round() / 100.0) as f32;
        let before = (*app.session.tools.brush).clone();
        let mut after = before.clone();
        after.size = size;
        // Mixer sampled tip: diameter only; vertical drag changes neither hardness nor opacity (#17737).
        if mixer_sampled(app) {
            // size only
        } else if vary {
            after.hardness = level;
        } else if tolerance {
            // A cancel puts back the exact Tolerance, which the start level rounded to a whole percent.
            let start = self.start_tolerance.filter(|_| cancel);
            app.ui.tool_options.cr_tolerance = start.unwrap_or(level * 100.0);
        } else if !cancel && !app.session.prefs().tools.disable_brush_opacity_on_hud {
            after.opacity = level;
        }
        if cancel && self.opacity_changed {
            after.opacity = self.start_opacity;
        }
        crate::panels::brush_panel::commit_keyed(app, &before, &after, Some(format!("brush-resize:{}", self.key)));
        if !cancel {
            self.opacity_changed |= app.session.tools.brush.opacity.to_bits() != before.opacity.to_bits();
        }
    }
}

#[cfg(test)]
#[path = "brush_hud_disable_opacity_tests.rs"]
mod brush_hud_disable_opacity_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "brush_resize_background_eraser_opacity_row_tests.rs"]
mod background_eraser_opacity_row_tests;

#[cfg(test)]
#[path = "mixer_hud_sampled_tip_tests.rs"]
mod mixer_hud_sampled_tip_tests;

#[cfg(test)]
#[path = "brush_resize_color_replacement_tolerance_tests.rs"]
mod color_replacement_tolerance_tests;

#[cfg(test)]
#[path = "../brush_resize_hardness_rate_tests.rs"]
mod brush_resize_hardness_rate_tests;

#[cfg(test)]
#[path = "brush_resize_opacity_rate_tests.rs"]
mod brush_resize_opacity_rate_tests;
