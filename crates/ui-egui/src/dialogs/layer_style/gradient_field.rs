//! The Gradient Overlay's gradient in the engine's command grammar and as the framework's
//! `GradientStops`. The command's `stops` is `[[position, "#rrggbb"], …]`, `opacityStops` is
//! `[[position, opacity %], …]` and `midpoints` is `[share of the segment, …]`, one per segment
//! between the colour stops: what `layer.layerStyle.gradientOverlay` receives.
//!
//! The page's gradient field (#14911) is the framework's thumbnail with the arrow to the Gradients
//! panel's presets in their folders: a click on the thumbnail asks for the Gradient Editor dialog
//! here ([`GradientEditorDialog`], a child of the Layer Style dialog), and the popup's gear menu and
//! New button ask for the preset library's commands ([`preset_action`]). The Gradient tool opens the same dialog over
//! its own gradient ([`GradientEditorDialog::for_tool`], #28934).

use craft::color_ui::gradient::{ColorStop, GradientStops, OpacityStop};
use craft::color_ui::ui::gradient::{GradientEditor, StopRef, StopRows, StopRules};
use craft::imaging::layer_style::{EffectId, EffectKind, StyleValue};
use craft::imaging::ui::layer_style::{GradientAction, GradientKey, GradientPresetGroup, GradientRequest, HostedLayerStyle};
use craft::theme::Srgba;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Props as _, Sampler as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{ButtonPlace, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::form::Field;
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::SaveKey;
use craft::ui::text::{NumberField, TextField};
use photocraft_color::Color;
use photocraft_engine::presets::PresetsExt as _;
use serde_json::{Value, json};

use super::{Child, child_of, take_child};
use crate::{PhotocraftApp, color_picker_ui};

/// The command parameter holding the colour stops.
pub(super) const KEY: &str = "stops";
/// The command parameter holding the transparency stops.
pub(super) const OPACITY_KEY: &str = "opacityStops";
/// The command parameter holding the colour midpoints (#14911).
pub(super) const MIDPOINTS_KEY: &str = "midpoints";
/// The command parameter holding the gradient's Smoothness, in percent.
const SMOOTHNESS_KEY: &str = "smoothness";
/// The command parameter holding the gradient's interpolation method.
const METHOD_KEY: &str = "method";
/// The range of a colour midpoint, as a share of its segment: the engine's and the stop bar's.
const MIDPOINTS: std::ops::RangeInclusive<f32> = 0.05..=0.95;

/// The colour stop at `t` from one entry `[t, "#rrggbb" | [r, g, b] | Color]` (`r`, `g`, `b` in `0..1`, as the
/// command reads them); `None` for a malformed entry.
fn color_stop(entry: &Value) -> Option<ColorStop> {
    let t = entry.get(0)?.as_f64()?;
    let value = entry.get(1)?;
    let color = match value {
        Value::String(hex) => {
            let [r, g, b] = color_picker_ui::parse_hex(hex)?;
            Color::rgb(r, g, b)
        }
        Value::Array(rgb) => {
            let channel = |i: usize| rgb.get(i).and_then(Value::as_f64).map(|v| v as f32);
            Color::rgb(channel(0)?, channel(1)?, channel(2)?)
        }
        _ => serde_json::from_value::<Color>(value.clone()).ok()?,
    };
    if !(t.is_finite() && color.c.iter().all(|v| v.is_finite()) && color.alpha.is_finite()) {
        return None;
    }
    let [r, g, b] = color.to_rgb();
    Some(ColorStop::new(t.clamp(0.0, 1.0) as f32, Srgba::new(r, g, b, color.alpha)))
}

/// The transparency stop from one entry `[t, opacity %]`; `None` for a malformed entry.
fn opacity_stop(entry: &Value) -> Option<OpacityStop> {
    let (t, o) = (entry.get(0)?.as_f64()?, entry.get(1)?.as_f64()?);
    (t.is_finite() && o.is_finite()).then(|| OpacityStop::new(t.clamp(0.0, 1.0) as f32, (o / 100.0).clamp(0.0, 1.0) as f32))
}

/// The gradient of an effect's command parameters `params` (`stops`, `opacityStops` and
/// `midpoints`), stops in location order; malformed entries are skipped. `None` with fewer than two
/// colour stops. A single transparency stop is not a list and reads as none (opaque). Midpoint `i`
/// belongs to the segment after colour stop `i` in location order; a missing or malformed one is
/// halfway, and one out of range is clamped to it.
pub(super) fn stops_from_json(params: &Value) -> Option<GradientStops> {
    let mut color: Vec<ColorStop> = params.get(KEY)?.as_array()?.iter().filter_map(color_stop).collect();
    if color.len() < 2 {
        return None;
    }
    color.sort_by(|a, b| a.location.total_cmp(&b.location));
    let midpoints = params.get(MIDPOINTS_KEY).and_then(Value::as_array);
    for (i, stop) in color.iter_mut().enumerate() {
        let midpoint = midpoints.and_then(|m| m.get(i)).and_then(Value::as_f64).filter(|m| m.is_finite());
        *stop = stop.with_midpoint(midpoint.map_or(0.5, |m| (m as f32).clamp(*MIDPOINTS.start(), *MIDPOINTS.end())));
    }
    let mut opacity: Vec<OpacityStop> = params.get(OPACITY_KEY).and_then(Value::as_array).into_iter().flatten().filter_map(opacity_stop).collect();
    if opacity.len() < 2 {
        opacity.clear();
    }
    opacity.sort_by(|a, b| a.location.total_cmp(&b.location));
    Some(GradientStops::with_opacity(color, opacity))
}

/// The command's `(stops, opacityStops)` for `stops`. A colour that 8 bits hold exactly is its
/// `#rrggbb`; any other travels as the colour itself.
pub(super) fn stops_to_json(stops: &GradientStops) -> (Value, Value) {
    let color = stops
        .color
        .iter()
        .map(|s| {
            let c = s.color;
            let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let exact = |v: f32| (v - f32::from(q(v)) / 255.0).abs() < 1e-6;
            if c.a == 1.0 && exact(c.r) && exact(c.g) && exact(c.b) {
                json!([s.location, color_picker_ui::hex([c.r, c.g, c.b])])
            } else {
                let mut color = Color::rgb(c.r, c.g, c.b);
                color.alpha = c.a;
                json!([s.location, color])
            }
        })
        .collect();
    let opacity = stops.opacity.iter().map(|s| json!([s.location, f64::from(s.opacity) * 100.0])).collect();
    (Value::Array(color), Value::Array(opacity))
}

/// The command's `midpoints` for `stops`: one per segment between the colour stops, in location order.
pub(super) fn midpoints_to_json(stops: &GradientStops) -> Value {
    let segments = stops.color.len().saturating_sub(1);
    Value::Array(stops.color.iter().take(segments).map(|s| json!(s.midpoint)).collect())
}

/// `stops` with the colour midpoints of a document gradient (one per segment; a missing one is halfway).
pub(super) fn with_midpoints(mut stops: GradientStops, midpoints: &[f32]) -> GradientStops {
    for (i, stop) in stops.color.iter_mut().enumerate() {
        let midpoint = midpoints.get(i).copied().filter(|m| m.is_finite()).map_or(0.5, |m| m.clamp(*MIDPOINTS.start(), *MIDPOINTS.end()));
        *stop = stop.with_midpoint(midpoint);
    }
    stops
}

/// Whether `a` and `b` hold the same stops up to the rounding a colour picks up through the command grammar.
pub(super) fn same(a: &GradientStops, b: &GradientStops) -> bool {
    let near = |x: f32, y: f32| (x - y).abs() < 1e-5;
    a.color.len() == b.color.len()
        && a.color.iter().zip(&b.color).all(|(x, y)| {
            near(x.location, y.location) && near(x.color.r, y.color.r) && near(x.color.g, y.color.g) && near(x.color.b, y.color.b) && near(x.color.a, y.color.a)
        })
        && same_opacity(a, b)
}

/// Whether `a` and `b` hold the same colour midpoints, whatever their stops' colours and places.
pub(super) fn same_midpoints(a: &GradientStops, b: &GradientStops) -> bool {
    let segments = a.color.len().saturating_sub(1);
    a.color.len() == b.color.len() && a.color.iter().zip(&b.color).take(segments).all(|(x, y)| (x.midpoint - y.midpoint).abs() < 1e-5)
}

/// Whether `a` and `b` hold the same transparency stops, whatever their colour stops.
pub(super) fn same_opacity(a: &GradientStops, b: &GradientStops) -> bool {
    let near = |x: f32, y: f32| (x - y).abs() < 1e-5;
    a.opacity.len() == b.opacity.len() && a.opacity.iter().zip(&b.opacity).all(|(x, y)| near(x.location, y.location) && near(x.opacity, y.opacity))
}

/// The framework's gradient for a document gradient's colour and transparency stops.
pub(super) fn stops_of_doc(stops: &[(f32, Color)], opacity: &[(f32, f32)]) -> GradientStops {
    let color = stops
        .iter()
        .map(|(t, c)| {
            let [r, g, b] = c.to_rgb();
            ColorStop::new(*t, Srgba::new(r, g, b, c.alpha))
        })
        .collect();
    GradientStops::with_opacity(color, opacity.iter().map(|(t, o)| OpacityStop::new(*t, *o)).collect())
}

// ------------------------------------------------------------------ the Gradient Editor dialog

/// The Gradient Editor dialog's key.
const EDITOR_KEY: &str = "photocraft.layerStyle.gradientEditor";
/// The key of the Gradient Editor the Gradient tool opens (#28934).
pub(crate) const TOOL_EDITOR_KEY: &str = "photocraft.gradientTool.gradientEditor";
/// Where the Gradient tool's editor keeps the size the user leaves it at.
const TOOL_EDITOR_SIZE: SaveKey = SaveKey::new("photocraft.gradientTool.gradientEditor");
/// The size the Gradient tool's editor opens at until the user resizes it: the reference application's 477 x 540.
const TOOL_EDITOR_OPENING: [f32; 2] = [477.0, 540.0];
/// The least the Gradient tool's editor can be resized to, so it fits a short window. The reference's own minimum was
/// not measured; this keeps the stop bar, one row of stop fields and the buttons in view.
const TOOL_EDITOR_LEAST: [f32; 2] = [360.0, 320.0];
/// The most colour stops `gradient.presets.stop {action: "set"}` takes.
const TOOL_MAX_STOPS: usize = 1024;
/// The automation field holding the Gradient tool's editor's Name (#28940).
const NAME_KEY: &str = "name";
/// The name an edited gradient takes in the Gradient tool's editor (#28940).
pub(crate) const CUSTOM: &str = "Custom";
/// The most characters the Name field holds.
const NAME_LIMIT: usize = 255;

/// What the Gradient Editor dialog edits: the stops (colour and transparency, with the colour midpoints) and
/// Smoothness in percent.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct EditedGradient {
    /// The colour and transparency stops, with the colour midpoints.
    pub(crate) stops: GradientStops,
    /// Smoothness, `0..=100`.
    pub(crate) smoothness: f64,
}

/// Who opened the Gradient Editor dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opener {
    /// The Layer Style dialog, over a Gradient Overlay's or a stroke's gradient.
    LayerStyle,
    /// The Gradient tool, over its current gradient: Smoothness stays at 100 % and greyed, the colour midpoints are
    /// hidden (the tool's command keeps imported ones while the stop locations stay), the buttons stand at the right,
    /// the Presets box and the Name row with New stand above the stop bar (#28939, #28940), and the dialog keeps the
    /// size the user leaves it at.
    Tool,
}

/// The Gradient Editor dialog over a Gradient Overlay's gradient (#14911): the stop bar with the selected stop's or
/// midpoint's fields, and Smoothness. The Gradient tool's editor shows both stop rows at all times instead, as the
/// reference's Stops group (#28953). It has no Method control, as in the reference application. OK answers the
/// gradient, Cancel nothing; [`current`](GradientEditorDialog::current) holds the gradient as edited, which the
/// Layer Style dialog previews while the editor is open. The Gradient tool opens it too ([`for_tool`](Self::for_tool)).
pub(crate) struct GradientEditorDialog {
    draft: EditedGradient,
    opener: Opener,
    /// The Gradient tool's editor's Name (#28940): the opened gradient's, a loaded preset's, or "Custom" after an edit.
    name: String,
    /// The names and stops the Gradient tool's editor opened with, loaded or saved with New (the latest last): an Undo
    /// that brings one of these stops back brings its name back too.
    named: Vec<(String, GradientStops)>,
    /// The stops as the last pass left them, so a change from outside the stop bar (Undo, Redo, a sample, automation)
    /// names the gradient as well.
    last_stops: GradientStops,
    /// The Gradient tool's editor's Presets box (#28939), which its host fills ([`presets_mut`](Self::presets_mut)).
    presets: Option<crate::gradient_ui::editor::editor_presets::PresetsBox>,
    /// How high the rows under the Presets box were in the last pass, so the box takes the rest of the window.
    below: f32,
    /// The Gradient tool's editor is open: its window keeps its size under a save key, where the framework would also
    /// keep a closed state that the next opening reads, so the dialog holds its open state itself.
    open: bool,
    /// The selected marker of the stop bar: the first colour stop on opening, as the editor's own selection starts; in
    /// the Gradient tool's editor none, as its Stops group starts (#28953). The Layer Style editor keeps its selection
    /// in the stop bar, and this stays unused there.
    selected: Option<StopRef>,
    /// The canvas a click on samples into the selected colour stop while the Gradient tool's editor is the top dialog
    /// (#28959): its presses pass the modal layer and its view stays usable.
    canvas: Option<egui::Id>,
    /// The foreground and background colours the Gradient tool's editor shows its live stops in, kept current by the
    /// host ([`set_colors`](Self::set_colors)); `None` from the Layer Style dialog.
    colors: Option<([f32; 4], [f32; 4])>,
}

impl GradientEditorDialog {
    /// The editor on `opening`.
    pub(crate) fn new(opening: EditedGradient) -> Self {
        GradientEditorDialog {
            named: vec![(String::new(), opening.stops.clone())],
            last_stops: opening.stops.clone(),
            draft: opening,
            opener: Opener::LayerStyle,
            name: String::new(),
            presets: None,
            below: 0.0,
            open: true,
            selected: Some(StopRef::Color(0)),
            canvas: None,
            colors: None,
        }
    }

    /// The Gradient tool's editor on its gradient `stops`, with Smoothness at 100 % (#28934). Its stop bar draws the
    /// ramp the tool paints, with the foreground and background stops in `fg` and `bg`.
    pub(crate) fn for_tool(stops: GradientStops, fg: [f32; 4], bg: [f32; 4]) -> Self {
        GradientEditorDialog {
            named: vec![(String::new(), stops.clone())],
            last_stops: stops.clone(),
            draft: EditedGradient { stops, smoothness: 100.0 },
            opener: Opener::Tool,
            name: String::new(),
            presets: None,
            below: 0.0,
            open: true,
            selected: None,
            canvas: None,
            colors: Some((fg, bg)),
        }
    }

    /// The Gradient tool's editor shows `name` in its Name field and `presets` in its Presets box (#28939, #28940).
    pub(crate) fn with_presets(mut self, name: String, presets: crate::gradient_ui::editor::editor_presets::PresetsBox) -> Self {
        if self.opener == Opener::Tool {
            self.named = vec![(name.clone(), self.draft.stops.clone())];
            self.name = name;
            self.presets = Some(presets);
        }
        self
    }

    /// New saved the gradient as edited under `name` (the typed Name, numbered when taken): the Name shows it.
    pub(crate) fn saved_as(&mut self, name: String) {
        if self.opener == Opener::Tool {
            remember(&mut self.named, name.clone(), self.draft.stops.clone());
            self.name = name;
        }
    }

    /// The Gradient tool's editor's Presets box; `None` in the Layer Style editor.
    pub(crate) fn presets_mut(&mut self) -> Option<&mut crate::gradient_ui::editor::editor_presets::PresetsBox> {
        self.presets.as_mut()
    }

    /// The rows selected in the Gradient tool's editor's Presets box.
    #[cfg(test)]
    pub(crate) fn selected_presets(&self) -> Vec<crate::panels::preset_browser::PresetKey> {
        self.presets.as_ref().map(|presets| presets.selected().to_vec()).unwrap_or_default()
    }

    /// Takes the Gradient tool's editor's Presets box out, for its host to refresh with the app ([`put_presets`](Self::put_presets)).
    pub(crate) fn take_presets(&mut self) -> Option<crate::gradient_ui::editor::editor_presets::PresetsBox> {
        self.presets.take()
    }

    /// Puts the Presets box back into the Gradient tool's editor.
    pub(crate) fn put_presets(&mut self, presets: crate::gradient_ui::editor::editor_presets::PresetsBox) {
        if self.opener == Opener::Tool {
            self.presets = Some(presets);
        }
    }

    /// The Gradient tool's editor samples a click on `canvas` (the canvas component's id) into its selected colour
    /// stop (#28959). The Layer Style editor takes no canvas.
    pub(crate) fn sampling(mut self, canvas: Option<egui::Id>) -> Self {
        if self.opener == Opener::Tool {
            self.canvas = canvas;
        }
        self
    }

    /// Follows the canvas of the document the Gradient tool's editor opened on (its id changes with the document's index
    /// or window); `None` while another document is active (#28959).
    pub(crate) fn set_sampling_canvas(&mut self, canvas: Option<egui::Id>) {
        if self.opener == Opener::Tool {
            self.canvas = canvas;
        }
    }

    /// The canvas the Gradient tool's editor samples a click on into its selected colour stop (#28959), if any.
    pub(crate) fn sampling_canvas(&self) -> Option<egui::Id> {
        self.canvas
    }

    /// The colour stop selected in the Gradient tool's editor, by its index in [`current`](Self::current)'s colour
    /// stops (#28959). `None` from the Layer Style editor, and with an opacity stop, a midpoint or nothing selected.
    pub(crate) fn selected_color_stop(&self) -> Option<usize> {
        match self.selected {
            Some(StopRef::Color(i)) if self.opener == Opener::Tool && i < self.draft.stops.color.len() => Some(i),
            _ => None,
        }
    }

    /// Gives the selected colour stop of the Gradient tool's editor the colour `rgb` (an Eyedropper sample, #28959).
    /// A live stop no longer follows the foreground or background colour, unless the sample is the colour it shows (as
    /// the popover does). Like every edit in the dialog it reaches the tool only with OK. `false` when no colour stop is selected.
    pub(crate) fn set_selected_color(&mut self, rgb: [f32; 3]) -> bool {
        let Some(i) = self.selected_color_stop() else { return false };
        let Some(stop) = self.draft.stops.color.get_mut(i) else { return false };
        let [r, g, b] = rgb.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 });
        stop.color = Srgba::rgb(r, g, b);
        match self.colors {
            Some((fg, bg)) => self.draft.stops = crate::gradient_ui::stops::unlink_recoloured(&self.draft.stops, fg, bg),
            None => stop.tag = 0,
        }
        // The next pass names the gradient Custom when the sample changed what the stops show.
        true
    }

    /// The gradient as edited.
    pub(crate) fn current(&self) -> &EditedGradient {
        &self.draft
    }

    /// The dialog's values in the command grammar, as automation lists them. The Gradient tool's editor lists a stop
    /// that follows the foreground or background colour as `"foreground"` or `"background"`, as
    /// `gradient.presets.stop` does, and no `midpoints`, which it does not show.
    fn fields(&self) -> Value {
        let (mut stops, opacity) = stops_to_json(&self.draft.stops);
        if self.opener == Opener::Tool
            && let Value::Array(entries) = &mut stops
        {
            for (entry, stop) in entries.iter_mut().zip(&self.draft.stops.color) {
                if let Some(word) = crate::gradient_ui::stops::live_word(stop.tag) {
                    entry[1] = json!(word);
                }
            }
        }
        let mut fields = json!({KEY: stops, OPACITY_KEY: opacity, SMOOTHNESS_KEY: self.draft.smoothness});
        if self.opener == Opener::LayerStyle {
            fields[MIDPOINTS_KEY] = midpoints_to_json(&self.draft.stops);
        }
        fields
    }

    /// `Err` when `value` is not a valid `field` (`stops` or `opacityStops`) for this editor: the Layer Style
    /// command's grammar and limit, or for the Gradient tool's editor up to [`TOOL_MAX_STOPS`] stops, as many as
    /// `gradient.presets.stop` takes.
    fn check_stops(&self, field: &str, value: &Value) -> Result<(), String> {
        let check = |value: Value| photocraft_engine::layer_style::check_gradient_params(&json!({field: value}), "ui.dialog.set").map_err(|e| e.to_string());
        let max = photocraft_engine::layer_style::MAX_STOPS;
        let entries = match value.as_array() {
            Some(entries) if self.opener == Opener::Tool && entries.len() > max => entries,
            _ => return check(value.clone()),
        };
        if entries.len() > TOOL_MAX_STOPS {
            return Err(format!("field `{field}`: at most {TOOL_MAX_STOPS} stops"));
        }
        // The Layer Style check takes at most `max` entries at once and checks each on its own, so the entries go
        // through in runs it takes (at least two each).
        let mut start = 0;
        while start < entries.len() {
            let end = if entries.len() - start <= max { entries.len() } else { start + max - 1 };
            check(Value::Array(entries[start..end].to_vec())).map_err(|e| format!("entries from {start}: {e}"))?;
            start = end;
        }
        Ok(())
    }

    /// The Gradient tool's editor: `value` (`stops`) with each `"foreground"` or `"background"` colour replaced by
    /// the colour it shows, and the locations and tags of those live stops.
    fn resolve_words(&self, value: &Value) -> (Value, Vec<(f64, u64)>) {
        let mut live = Vec::new();
        let (Some((fg, bg)), Some(entries)) = (self.colors, value.as_array()) else { return (value.clone(), live) };
        let resolved = entries
            .iter()
            .map(|entry| {
                let word = entry.get(1).and_then(Value::as_str).and_then(crate::gradient_ui::stops::live_tag);
                match (word, entry.get(0).and_then(Value::as_f64)) {
                    (Some((tag, foreground)), Some(t)) => {
                        live.push((t.clamp(0.0, 1.0), tag));
                        let c = if foreground { fg } else { bg };
                        json!([t, [c[0], c[1], c[2]]])
                    }
                    _ => entry.clone(),
                }
            })
            .collect();
        (Value::Array(resolved), live)
    }

    /// `stops` with the live stops `live` (from [`resolve_words`](Self::resolve_words)) tagged again, each in the
    /// exact colour it follows: the stop at the word's location in the colour the word resolved to, so a fixed stop
    /// of another colour at the same location stays fixed.
    fn tag_live(&self, mut stops: GradientStops, live: &[(f64, u64)]) -> GradientStops {
        let Some((fg, bg)) = self.colors else { return stops };
        let mut taken = vec![false; stops.color.len()];
        for (t, tag) in live {
            let shown = if *tag == crate::gradient_ui::stops::FOREGROUND { fg } else { bg };
            let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let near = |s: &ColorStop| {
                (f64::from(s.location) - t).abs() < 1e-5 && [s.color.r, s.color.g, s.color.b].map(q) == [shown[0], shown[1], shown[2]].map(q)
            };
            if let Some(i) = stops.color.iter().enumerate().position(|(i, s)| !taken[i] && s.tag == 0 && near(s)) {
                taken[i] = true;
                stops.color[i].tag = *tag;
                stops.color[i].color = Srgba::rgb(shown[0], shown[1], shown[2]);
            }
        }
        stops
    }

    /// The Gradient tool's editor: the current foreground and background colours. Its live stops take them, so the
    /// stop bar shows what OK stores; a stop whose colour was picked is no longer live.
    pub(crate) fn set_colors(&mut self, fg: [f32; 4], bg: [f32; 4]) {
        let Some(shown) = self.colors else { return };
        self.draft.stops = crate::gradient_ui::stops::unlink_recoloured(&self.draft.stops, shown.0, shown.1);
        self.colors = Some((fg, bg));
        self.draft.stops = crate::gradient_ui::stops::recolour_live(&self.draft.stops, fg, bg);
    }

    /// Keeps the Name the Gradient tool's editor is accepted with, which its host reads with the result
    /// ([`take_accepted_name`]).
    fn keep_accepted_name(&self, ctx: &egui::Context) {
        if self.opener == Opener::Tool {
            let name = self.name.clone();
            ctx.data_mut(|data| data.insert_temp(accepted_name_id(), name));
        }
    }
}

/// Where the Gradient tool's editor keeps the Name it was accepted with.
fn accepted_name_id() -> egui::Id {
    egui::Id::unique((TOOL_EDITOR_KEY, "acceptedName"))
}

/// The Name the Gradient tool's editor was last accepted with (#28940), taken once.
pub(crate) fn take_accepted_name(ctx: &egui::Context) -> Option<String> {
    ctx.data_mut(|data| data.remove_temp::<String>(accepted_name_id()))
}

/// Records `name` for `stops`, replacing an earlier entry for the same stops so the list stays short.
fn remember(named: &mut Vec<(String, GradientStops)>, name: String, stops: GradientStops) {
    named.retain(|(_, known)| *known != stops);
    named.push((name, stops));
}

/// The Gradient tool's editor's Presets box, Name row and New button above the stop bar (#28939, #28940). The box
/// takes the height the window leaves over the rows under it. A click on a preset loads its stops and name; New queues
/// the gradient as edited under the Name for the host.
fn tool_rows(
    ui: &mut egui::Ui,
    draft: &mut EditedGradient,
    name: &mut String,
    named: &mut Vec<(String, GradientStops)>,
    presets: &mut Option<crate::gradient_ui::editor::editor_presets::PresetsBox>,
    selected: &mut Option<StopRef>,
    below: f32,
) {
    if let Some(presets) = presets.as_mut() {
        // The body scrolls, so what the window shows is the room: the visible height left under the cursor.
        let room = (ui.clip_rect().bottom() - ui.cursor().top() - below).max(0.0);
        if let Some(loaded) = presets.show(ui, room, &draft.stops) {
            // The Name changes away from the focus, which stays on the preset: a live region says so.
            let note = crate::i18n::fmt(tl!("Gradient {name} loaded"), &[("name", &loaded.name)]);
            craft::ui::runtime::access::announce(ui.ctx(), note, craft::ui::runtime::access::Politeness::Polite);
            remember(named, loaded.name.clone(), loaded.stops.clone());
            draft.stops = loaded.stops;
            *name = loaded.name;
            // A loaded gradient starts with no stop selected, as the editor opens (#28953).
            *selected = None;
        }
    }
    let label = tl!("Name").to_string();
    let mut new = false;
    Field::new(label.clone())
        .trailing(|ui, _| {
            new = Button::new(tl!("New").to_string()).tooltip(Label::from(tl!("Adds the current gradient to the presets").to_string())).show(ui).clicked();
        })
        .show(ui, |ui, _| {
            let _ = TextField::new(label.clone(), Bind::bound(&mut *name)).limit(NAME_LIMIT).show(ui);
        });
    if new && let Some(presets) = presets.as_mut() {
        presets.push_new(name.clone(), draft.stops.clone());
    }
}

impl StackDialog for GradientEditorDialog {
    type Result = EditedGradient;

    fn id(&self) -> DialogId {
        dialog_id(match self.opener {
            Opener::LayerStyle => EDITOR_KEY,
            Opener::Tool => TOOL_EDITOR_KEY,
        })
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<EditedGradient>> {
        let tool = self.opener == Opener::Tool;
        let title = Label::from(tl!("Gradient Editor").to_string());
        let mut form = FormDialog::new(title, Bind::bound(&mut self.draft)).history(true);
        if tool {
            form = form.opened(Bind::bound(&mut self.open));
            let [width, height] = TOOL_EDITOR_OPENING;
            form = form.button_place(ButtonPlace::Side).shaped(move |dialog| {
                let [least_width, least_height] = TOOL_EDITOR_LEAST;
                dialog
                    .resizable(true)
                    .remember(TOOL_EDITOR_SIZE)
                    .overlay(|overlay| overlay.size(egui::vec2(width, height)).min_size(egui::vec2(least_width, least_height)))
            });
        }
        let max = if tool { TOOL_MAX_STOPS } else { photocraft_engine::layer_style::MAX_STOPS };
        // The tool's stop bar draws the stops with the options bar swatch's ramp, its live stops in the current colours.
        let colors = self.colors;
        let sampler = colors.map(|(fg, bg)| crate::gradient_ui::stops::sampler(fg, bg));
        let (selected, canvas) = (&mut self.selected, self.canvas);
        let (name, presets, below) = (&mut self.name, &mut self.presets, &mut self.below);
        let (named, last_stops) = (&mut self.named, &mut self.last_stops);
        let shown = form.show(ui, |ui, form, draft| {
            // With a colour stop selected, a click on the image samples into it (#28959): the dialog tool
            // (`canvas_input::DialogPick::GradientStop`) lets the press through the modal layer while it is armed.
            if let Some(canvas) = canvas {
                form.keep_view_open(canvas);
            }
            // A live stop an undo in the dialog brought back shows the current colour before anything is picked.
            if let Some((fg, bg)) = colors {
                draft.stops = crate::gradient_ui::stops::recolour_live(&draft.stops, fg, bg);
            }
            if tool {
                // The stops changed since the last pass outside the stop bar (the dialog's Undo or Redo, a sample,
                // automation): the Name follows them, the opened or loaded one with its own stops, else "Custom".
                // A live stop shows the current colour, so stops compare as they show: a colour that follows the
                // foreground or background is not an edit.
                let shown = |stops: &GradientStops| match colors {
                    Some((fg, bg)) => crate::gradient_ui::stops::recolour_live(stops, fg, bg),
                    None => stops.clone(),
                };
                if shown(&draft.stops) != shown(last_stops) {
                    let now = shown(&draft.stops);
                    *name = named.iter().rev().find(|(_, stops)| shown(stops) == now).map_or_else(|| CUSTOM.to_owned(), |(known, _)| known.clone());
                }
                tool_rows(ui, draft, name, named, presets, selected, *below);
            }
            let top = ui.min_rect().bottom();
            let opened = tool.then(|| draft.stops.clone());
            let mut editor = GradientEditor::new(tl!("Gradient stops").to_string(), Bind::bound(&mut draft.stops));
            if let Some(sampler) = &sampler {
                editor = editor.sampler(sampler);
            }
            let editor = editor
                // No more stops a row than the command takes, so the Layer Style OK cannot refuse the edit.
                .rules(StopRules::new(StopRows::Split).stops(2, max))
                // The document keeps the colour midpoints only; the transparency ones stay halfway. The tool's
                // editor shows neither: its command keeps imported ones while the stop locations stay.
                .midpoints(!tool)
                .opacity_midpoints(false)
                .color_popover(true)
                // The tool's editor reads as the reference's Stops group: no stop selected on opening or after the
                // Delete button, and both stop rows always shown (#28953). The Layer Style editor keeps its fields.
                .stops_group(tool);
            // The tool's editor holds the selection itself, so a click on the image knows the selected colour stop.
            let editor = if tool { editor.shared_selection(Bind::bound(&mut *selected)) } else { editor };
            let _ = editor.show(ui);
            // A different colour picked in the popover for a live stop drops the stop's link: it is that colour from
            // now on.
            if let Some((fg, bg)) = colors {
                draft.stops = crate::gradient_ui::stops::unlink_recoloured(&draft.stops, fg, bg);
            }
            // Any edit of the stops names the gradient "Custom" (#28940).
            if opened.is_some_and(|opened| opened != draft.stops) {
                CUSTOM.clone_into(name);
            }
            let label = tl!("Smoothness").to_string();
            Field::new(label.clone()).show(ui, |ui, _| {
                let mut smoothness = Some(draft.smoothness);
                let _ = NumberField::new(label.clone(), Bind::bound(&mut smoothness)).range(0.0..=100.0).commit_decimals(0).unit("%").enabled(!tool).show(ui);
                if let Some(value) = smoothness.filter(|v| v.is_finite() && !tool) {
                    draft.smoothness = value.clamp(0.0, 100.0);
                }
            });
            *below = (ui.min_rect().bottom() - top).max(0.0);
            if tool {
                last_stops.clone_from(&draft.stops);
            }
            true
        });
        match (shown.accepted, shown.closed) {
            (Some(edited), _) => {
                self.keep_accepted_name(ui.ctx());
                Some(DialogResult::Ok(edited))
            }
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, ctx: &egui::Context) -> Option<EditedGradient> {
        self.keep_accepted_name(ctx);
        Some(self.draft.clone())
    }

    fn json_fields(&self) -> Option<Value> {
        let mut fields = self.fields();
        if self.opener == Opener::Tool {
            fields[NAME_KEY] = json!(self.name);
        }
        Some(fields)
    }

    /// `stops`, `opacityStops` and `midpoints` take the command grammar and are refused as the command refuses them
    /// (`midpoints` one per segment between the colour stops); `smoothness` takes a number in `0..=100`. New `stops`
    /// of another count start every segment halfway, as the command does. The Gradient tool's editor refuses
    /// `smoothness` and `midpoints`, which it shows greyed or not at all; it takes its Name as `name`, a string of at
    /// most 255 characters (#28940), and a change of the stops there names the gradient "Custom".
    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        if self.opener == Opener::Tool && matches!(field, SMOOTHNESS_KEY | MIDPOINTS_KEY) {
            return Err(format!("the Gradient tool's Gradient Editor does not edit `{field}`"));
        }
        match field {
            NAME_KEY if self.opener == Opener::Tool => {
                let name = value.as_str().ok_or_else(|| format!("field `{field}` takes a string, got {value}"))?;
                if name.chars().count() > NAME_LIMIT {
                    return Err(format!("field `{field}` takes at most {NAME_LIMIT} characters"));
                }
                name.clone_into(&mut self.name);
            }
            SMOOTHNESS_KEY => {
                let smoothness = value
                    .as_f64()
                    .filter(|n| n.is_finite() && (0.0..=100.0).contains(n))
                    .ok_or_else(|| format!("field `{field}` takes a number in 0..100, got {value}"))?;
                self.draft.smoothness = smoothness;
            }
            KEY | OPACITY_KEY | MIDPOINTS_KEY => {
                let mut fields = self.fields();
                if field == MIDPOINTS_KEY {
                    photocraft_engine::layer_style::check_gradient_params(&json!({field: value.clone()}), "ui.dialog.set").map_err(|e| e.to_string())?;
                } else if field == KEY {
                    self.check_stops(field, &self.resolve_words(&value).0)?;
                } else {
                    self.check_stops(field, &value)?;
                }
                let segments = self.draft.stops.color.len().saturating_sub(1);
                if field == MIDPOINTS_KEY && value.as_array().map(Vec::len) != Some(segments) {
                    return Err(format!("field `{field}` must hold {segments} numbers, one per segment between the colour stops"));
                }
                if field == KEY && value.as_array().map(Vec::len) != Some(self.draft.stops.color.len()) {
                    fields[MIDPOINTS_KEY] = json!([]);
                }
                let given = value.as_array().map(Vec::len);
                fields[field] = value;
                let (resolved, live) = self.resolve_words(&fields[KEY]);
                fields[KEY] = resolved;
                let stops = stops_from_json(&fields).ok_or_else(|| format!("field `{field}`: the gradient needs at least two colour stops"))?;
                // Every stop the command takes is kept: none may go missing on the way into the editor.
                if field == KEY && given != Some(stops.color.len()) {
                    return Err(format!("field `{field}`: a colour the editor cannot read"));
                }
                let stops = self.tag_live(stops, &live);
                if self.opener == Opener::Tool && stops != self.draft.stops {
                    CUSTOM.clone_into(&mut self.name);
                }
                self.draft.stops = stops;
            }
            _ => return Err(format!("the Gradient Editor has no field `{field}`")),
        }
        ctx.request_repaint();
        Ok(())
    }
}

/// The draft value of `key` (`"{instance id}/{parameter key}"`): the instance and the parameter.
fn instance_of(key: &str) -> Option<(EffectId, &str)> {
    let (id, field) = key.split_once('/')?;
    Some((EffectId::from_key(id)?, field))
}

/// The instance's own value of `field` in the Layer Style dialog `parent`'s draft; `None` when it has none.
fn own_value(app: &PhotocraftApp, parent: DialogId, id: EffectId, field: &str) -> Option<StyleValue> {
    app.framework.dialogs.get_by_id::<HostedLayerStyle>(parent)?.draft().style.effect(id)?.params.get(field).cloned()
}

/// Opens the Gradient Editor on `request` as a child of the Layer Style dialog `parent`. The editor starts from the
/// gradient the page shows and the instance's Smoothness (the engine's default when it has none).
pub(super) fn open_editor(app: &mut PhotocraftApp, parent: DialogId, request: GradientRequest) {
    let Some((instance, field)) = instance_of(&request.key) else { return };
    let own_stops = own_value(app, parent, instance, field);
    let own_smoothness = own_value(app, parent, instance, SMOOTHNESS_KEY);
    let own_method = own_value(app, parent, instance, METHOD_KEY);
    let smoothness = match &own_smoothness {
        Some(StyleValue::Number(n)) => *n,
        _ => f64::from(photocraft_engine::layer_style::DEFAULT_SMOOTHNESS),
    };
    let GradientRequest { key, stops, .. } = request;
    let initial = EditedGradient { stops, smoothness };
    let id = app.framework.dialogs.open_child(GradientEditorDialog::new(initial.clone()), parent);
    app.layer_style_child = Some((parent, Child::Gradient { id, key, initial, own_stops, own_smoothness, own_method }));
}

/// Once per pass: while the editor is open its gradient is the draft's (the preview follows); when it is gone, OK
/// keeps its gradient and Cancel puts back what the instance held when the editor opened.
pub(super) fn answered(app: &mut PhotocraftApp, parent: DialogId) {
    let Some(Child::Gradient { id, key, initial, own_stops, own_smoothness, own_method }) = child_of(app, parent).cloned() else { return };
    let Some((instance, field)) = instance_of(&key) else { return };
    let opened = Opened { stops: own_stops, smoothness: own_smoothness, method: own_method, initial };
    if let Some(open) = app.framework.dialogs.get_by_id::<GradientEditorDialog>(id) {
        let live = open.current().clone();
        write_back(app, parent, instance, field, &live, &opened);
        return;
    }
    take_child(app, parent);
    let edited = match app.framework.dialogs.take_by_id::<GradientEditorDialog>(id) {
        Some(DialogResult::Ok(edited)) => edited,
        _ => opened.initial.clone(),
    };
    write_back(app, parent, instance, field, &edited, &opened);
}

/// What the instance held when the editor opened: its own stops, Smoothness and method (`None` when it had none), and
/// what the editor showed.
struct Opened {
    stops: Option<StyleValue>,
    smoothness: Option<StyleValue>,
    method: Option<StyleValue>,
    initial: EditedGradient,
}

/// Writes `edited` into the draft of the Layer Style dialog `parent`: each value the editor changed is set, and each it
/// shows as opened goes back to what the instance held, so an unchanged or cancelled editor leaves the draft as it was.
/// A value already in the draft is not written again. An overlay without a recorded method (shown as `custom`, whose
/// stops are used as they are) takes Classic, with the Smoothness the editor shows, once the editor changes a midpoint
/// or Smoothness, which only a method bakes, so the edit reaches the document instead of being dropped. Classic bakes
/// the stops sent with it, and a command takes at most `MAX_STOPS`: on a longer list the gradient stays as it opened
/// and the status line says why, instead of an OK that refuses the whole dialog.
fn write_back(app: &mut PhotocraftApp, parent: DialogId, instance: EffectId, field: &str, edited: &EditedGradient, opened: &Opened) {
    let custom = matches!(&opened.method, Some(StyleValue::Text(method)) if method == "custom");
    let baked = !same_midpoints(&edited.stops, &opened.initial.stops) || edited.smoothness != opened.initial.smoothness;
    let max = photocraft_engine::layer_style::MAX_STOPS;
    let too_long = custom && baked && edited.stops.color.len() > max;
    if too_long {
        app.ui.status_error = true;
        app.ui.status = crate::i18n::fmt(tl!("Smoothness and colour midpoints need at most {count} colour stops"), &[("count", &max.to_string())]);
    }
    let edited = if too_long { &opened.initial } else { edited };
    let converted = custom && baked && !too_long;
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(parent) else { return };
    let stops = if edited.stops == opened.initial.stops { opened.stops.clone() } else { Some(StyleValue::Gradient(edited.stops.clone())) };
    // The Smoothness goes with an automatic Classic: it marks the conversion as the editor's, so OK bakes the stops
    // the editor showed even after a later session puts the midpoints back halfway, instead of rebuilding from the
    // end colours as a method chosen on the page does.
    let smoothness =
        if edited.smoothness == opened.initial.smoothness && !converted { opened.smoothness.clone() } else { Some(StyleValue::Number(edited.smoothness)) };
    let method = if converted { Some(StyleValue::Text("classic".to_owned())) } else { opened.method.clone() };
    for (key, value) in [(field, stops), (SMOOTHNESS_KEY, smoothness), (METHOD_KEY, method)] {
        let draft = dialog.draft_mut();
        let Some(held) = draft.style.effect(instance).map(|e| e.params.get(key).cloned()) else { return };
        if held == value {
            continue;
        }
        match value {
            Some(value) => draft.set_param(instance, key, value),
            None => {
                if let Some(e) = draft.style.effect_mut(instance) {
                    e.params.0.remove(key);
                }
            }
        }
    }
}

/// Where the gradient of each Gradient Overlay and Stroke in the Layer Style dialog `parent`, as the last pass left it,
/// is kept.
fn seen_id(parent: DialogId) -> egui::Id {
    egui::Id::unique(("photocraft.layerStyle.seenGradients", parent.value()))
}

/// Once per pass, after the Gradient Editor is answered: a gradient that reached an overlay or a stroke without a
/// recorded method (shown as `custom`, whose stops are used as they are) since the last pass, with colour midpoints
/// other than halfway (a pick in the popup brings an imported preset's), gives it Classic with the Smoothness the
/// Gradient Editor would show, as an editor change does ([`write_back`]). Only a method bakes midpoints, so OK brings
/// them to the document and New Style saves them, instead of dropping or refusing them. Custom chosen on the page
/// afterwards stays: the gradient did not change.
pub(super) fn picked(app: &mut PhotocraftApp, parent: DialogId) {
    let ctx = app.ctx().clone();
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(parent) else {
        ctx.data_mut(|d| d.remove_temp::<Vec<(EffectId, GradientStops)>>(seen_id(parent)));
        return;
    };
    let seen = ctx.data(|d| d.get_temp::<Vec<(EffectId, GradientStops)>>(seen_id(parent)));
    let mut now = Vec::new();
    for e in dialog.draft().style.effects.iter().filter(|e| matches!(e.kind, EffectKind::GradientOverlay | EffectKind::Stroke)) {
        if let Some(StyleValue::Gradient(stops)) = e.params.get(KEY) {
            now.push((e.id, stops.clone()));
        }
    }
    for (id, stops) in &now {
        // The first pass only records what the dialog opened with.
        let Some(seen) = &seen else { break };
        let changed = seen.iter().find(|(seen_id, _)| seen_id == id).is_none_or(|(_, before)| before != stops);
        let halfway = stops.color.iter().take(stops.color.len().saturating_sub(1)).all(|s| (s.midpoint - 0.5).abs() < 1e-6);
        let draft = dialog.draft_mut();
        let Some(params) = draft.style.effect(*id).map(|e| &e.params) else { continue };
        let custom = matches!(params.get(METHOD_KEY), Some(StyleValue::Text(method)) if method == "custom");
        if !changed || halfway || !custom {
            continue;
        }
        let smoothness = match params.get(SMOOTHNESS_KEY) {
            Some(StyleValue::Number(n)) => *n,
            _ => f64::from(photocraft_engine::layer_style::DEFAULT_SMOOTHNESS),
        };
        draft.set_param(*id, METHOD_KEY, StyleValue::Text("classic".to_owned()));
        draft.set_param(*id, SMOOTHNESS_KEY, StyleValue::Number(smoothness));
    }
    ctx.data_mut(|d| d.insert_temp(seen_id(parent), now));
}

// ------------------------------------------------------------------ the preset library

/// The folders the open Layer Style dialog's gradient popup shows, and what they were built from.
#[derive(Clone)]
struct Shown {
    /// The library's revision and the tool colours baked into the presets.
    stamp: u64,
    /// The folders, as the dialog has them.
    groups: std::sync::Arc<Vec<GradientPresetGroup>>,
    /// How many folders lead the list outside the library (the factory gradient).
    lead: usize,
    /// Where each library folder's rows sit in the library ([`super::gradient_positions`]).
    places: std::sync::Arc<Vec<Vec<usize>>>,
}

/// Where the popup's [`Shown`] folders are kept.
fn shown_id() -> egui::Id {
    egui::Id::unique("photocraft.layerStyle.gradientPresets")
}

/// What the popup's folders are built from: the library's revision and the tool colours.
fn stamp(app: &PhotocraftApp) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::hash::DefaultHasher::new();
    app.session.presets().revision().hash(&mut hasher);
    let tools = &app.session.tools;
    for c in tools.foreground.iter().chain(&tools.background) {
        c.to_bits().hash(&mut hasher);
    }
    hasher.finish()
}

/// The preset the gradient popup's `key` names: its folder's name, its own and its place in the folder, from the
/// folders the dialog shows, so an action acts on the preset that was clicked even when the library moved since, and
/// never on a like-named one. `None` for the factory gradient, which is no preset.
fn preset_at(app: &PhotocraftApp, key: GradientKey) -> Option<(String, String, usize)> {
    let GradientKey::Preset { group, index, .. } = key else { return None };
    let shown = app.ctx().data(|d| d.get_temp::<Shown>(shown_id()))?;
    let at = group.checked_sub(shown.lead)?;
    let folder = shown.groups.get(group)?;
    let (name, _) = folder.presets.get(index)?;
    let position = *shown.places.get(at)?.get(index)?;
    Some((folder.name.clone(), name.clone(), position))
}

/// `gradient.presets.new` params for `stops`: the colours as `#rrggbb` and the transparency in percent.
fn preset_params(stops: &GradientStops) -> Value {
    let color: Vec<Value> = stops.color.iter().map(|s| json!([s.location, color_picker_ui::hex([s.color.r, s.color.g, s.color.b])])).collect();
    let mut params = json!({KEY: color});
    if !stops.opacity.is_empty() {
        params["transparency"] = stops.opacity.iter().map(|s| json!([s.location, f64::from(s.opacity) * 100.0])).collect();
    }
    params
}

/// Gives the open Layer Style dialog the gradient presets as they are now.
fn refresh(app: &mut PhotocraftApp) {
    let groups = super::gradient_presets(app);
    let lead = groups.len() - super::gradient_library(app).len();
    let places = std::sync::Arc::new(super::gradient_positions(app));
    let shown = Shown { stamp: stamp(app), groups: std::sync::Arc::new(groups.clone()), lead, places };
    if let Some((id, ..)) = app.layer_style_target
        && let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(id)
    {
        dialog.set_gradient_groups(groups);
        app.ctx().data_mut(|d| d.insert_temp(shown_id(), shown));
    }
}

/// Once per pass, after the dialog's asks are answered: when the gradient library or the tool colours changed since the
/// popup's folders were built (a preset action, an import answered in a later question, an edit in the Gradients
/// panel), the open Layer Style dialog gets them anew.
pub(super) fn follow_library(app: &mut PhotocraftApp) {
    let built = app.ctx().data(|d| d.get_temp::<Shown>(shown_id())).map(|shown| shown.stamp);
    if built != Some(stamp(app)) {
        refresh(app);
    }
}

/// The gradient popup's gear menu and New button: New saves the gradient as a preset, Delete removes the preset,
/// Append Default Gradients adds the default folders, Import loads a `.grd` file, all through the Gradients panel's
/// commands. Rename and Export have no command of their own here, and the status line says so.
pub(super) fn preset_action(app: &mut PhotocraftApp, action: GradientAction) {
    let r = match action {
        GradientAction::New(stops) => app.run("gradient.presets.new", preset_params(&stops)).inspect(|saved| {
            let name = saved.get("name").and_then(Value::as_str).unwrap_or_default();
            app.ui.status_error = false;
            // A preset keeps neither colour midpoints nor a colour stop's own transparency: say so instead of
            // reporting the gradient as saved whole.
            let dropped = stops.color.iter().take(stops.color.len().saturating_sub(1)).any(|s| (s.midpoint - 0.5).abs() > 1e-6)
                || stops.color.iter().any(|s| s.color.a < 1.0);
            let message = if dropped {
                tl!("Gradient {name} saved without its colour midpoints and stop transparency, which presets do not keep")
            } else {
                tl!("Gradient {name} saved")
            };
            app.ui.status = crate::i18n::fmt(message, &[("name", name)]);
        }),
        GradientAction::Delete(key) => match preset_at(app, key) {
            Some((group, name, position)) => {
                app.run("gradient.presets.edit", json!({"action": "delete", "preset": name, "group": group, "position": position}))
            }
            None => Err(tl!("That gradient is not a preset").to_string()),
        },
        GradientAction::AppendDefaults => app.run("gradient.presets.reset", json!({"append": true})),
        GradientAction::Import => app.pick_file_bytes_filtered(&["grd"], |app, name, bytes| {
            let opened = crate::preset_files_ui::open(app, &name, &bytes).unwrap_or_else(|| Err(tl!("Choose a gradient file (.grd).").to_string()));
            opened.map(|()| Value::Null)
        }),
        GradientAction::Rename(_) => Err(tl!("Rename gradients in the Gradients panel").to_string()),
        GradientAction::Export(_) => Err(tl!("Exporting gradients is not available yet").to_string()),
        _ => return,
    };
    // The popup's folders are rebuilt once the pass's asks are answered ([`follow_library`]), not here: another Delete
    // in the same batch names a preset by its place in the folders the popup showed.
    if let Err(error) = r
        && error != crate::file_dialog::CANCELLED
    {
        app.ui.status_error = true;
        app.ui.status = error;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn locations(g: &GradientStops) -> Vec<f32> {
        g.color.iter().map(|s| s.location).collect()
    }

    #[test]
    fn stops_round_trip_through_the_field_grammar() {
        let params = json!({"stops": [[0.0, "#ff0000"], [0.5, "#00ff00"], [1.0, "#0000ff"]], "opacityStops": [[0.0, 100.0], [1.0, 50.0]]});
        let g = stops_from_json(&params).unwrap();
        assert_eq!(locations(&g), [0.0, 0.5, 1.0]);
        assert_eq!(g.opacity.iter().map(|s| s.opacity).collect::<Vec<_>>(), [1.0, 0.5]);
        let (stops, opacity) = stops_to_json(&g);
        assert_eq!(stops, params["stops"]);
        assert_eq!(opacity, params["opacityStops"]);

        // Unsorted input is sorted and bad entries are skipped.
        let g = stops_from_json(&json!({"stops": [[1.0, "#ffffff"], ["x", "#ff0000"], [0.25, "#000000"], [0.5, 7]]})).unwrap();
        assert_eq!(locations(&g), [0.25, 1.0]);
        assert!(g.opacity.is_empty(), "no transparency stops is opaque");

        // Fewer than two colour stops, a non-list and a missing key are nothing; one transparency stop is none.
        assert!(stops_from_json(&json!({"stops": [[0.0, "#000000"]]})).is_none());
        assert!(stops_from_json(&json!({"stops": "red"})).is_none());
        assert!(stops_from_json(&json!({})).is_none());
        let g = stops_from_json(&json!({"stops": [[0.0, "#000000"], [1.0, "#ffffff"]], "opacityStops": [[0.0, 100.0]]})).unwrap();
        assert!(g.opacity.is_empty());
    }
}
