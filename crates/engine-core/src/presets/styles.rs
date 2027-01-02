//! Window › Styles: layer style presets. A style is a list of layer effects plus, optionally,
//! the blending options it was saved with (blend mode, fill opacity). Applying one replaces the
//! selected layers' effects (Photoshop; ⇧-click adds instead: `"add": true`). A layer keeps its
//! Fill unless the style carries one, or is Default Style (None), which puts Fill back to 100%.
//!
//! The built-in groups are our own designs, built from the same effect params as
//! `layer.layerStyle.*`.

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use photocraft_color::{BlendMode, ColorMode, SampleType};
use photocraft_doc::{Document, Effect, Layer, Pattern, Size};
use photocraft_geom::Rect;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Group, Named, OUTSIDE_GROUPS, always, bad, edit_groups, find, find_param_loc, group_index, has_layer, req_str, split_outside, str_param, unique_name,
};
use crate::commands::CommandSpec;
use crate::layer_style::effect_from_params;
use crate::{EngineError, Result, Session};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct StylePreset {
    pub name: String,
    pub effects: Vec<Effect>,
    /// Blending options saved with the style ("Include Layer Blending Options").
    #[serde(default)]
    pub blend: Option<BlendMode>,
    #[serde(default)]
    pub fill_opacity: Option<f32>,
    /// Layer opacity saved with the blending options (0..1).
    #[serde(default)]
    pub opacity: Option<f32>,
    /// This is the built-in Default Style (None), whatever it is called now: applying it with `add` leaves the layer's blend
    /// mode, opacity and fill as they are (it still switches the effects stack on). A style
    /// the user saves with the same values is not it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub builtin_reset: bool,
}

impl Named for StylePreset {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, n: String) {
        self.name = n;
    }
}

impl StylePreset {
    /// From `[[kind, params], …]` in `layer.layerStyle.<kind>` form.
    fn from_spec(name: &str, fx: Value, fill: Option<f32>) -> Self {
        let effects = fx
            .as_array()
            .map(|a| a.iter().filter_map(|e| effect_from_params(e.get(0)?.as_str()?, e.get(1).unwrap_or(&Value::Null))).collect())
            .unwrap_or_default();
        StylePreset { name: name.into(), effects, blend: None, fill_opacity: fill, opacity: None, builtin_reset: false }
    }

    /// The Fill that replacing a layer's style with this preset writes: the one it carries, else
    /// 100% for [`Self::is_clear_style`]. `None` leaves the layer's Fill alone.
    pub fn replacing_fill(&self) -> Option<f32> {
        self.fill_opacity.or_else(|| self.is_clear_style().then_some(1.0))
    }

    /// Default Style (None) with no effects, blend mode or Opacity: one an earlier version saved, or
    /// a copy numbered to keep names unique ("… 2"). Any other preset that holds nothing is the
    /// user's own. Renaming a clear style stores its 100% Fill in it.
    fn is_clear_style(&self) -> bool {
        let named = self.name.strip_prefix(CLEAR_STYLE).is_some_and(|rest| rest.chars().all(|c| c == ' ' || c.is_ascii_digit()));
        named && self.effects.is_empty() && self.blend.is_none() && self.opacity.is_none()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "effects": self.effects.iter().map(|e| e.label()).collect::<Vec<_>>(),
            "blend": self.blend.map(|b| b.label()),
            "fillOpacity": self.fill_opacity.map(|f| (f * 100.0).round()),
            "opacity": self.opacity.map(|f| (f * 100.0).round()),
        })
    }
}

/// The built-in style that clears a layer's style.
const CLEAR_STYLE: &str = "Default Style (None)";

/// Default Style (None): no effects and plain blending.
fn none_style() -> StylePreset {
    StylePreset { blend: Some(BlendMode::Normal), opacity: Some(1.0), builtin_reset: true, ..StylePreset::from_spec(CLEAR_STYLE, json!([]), Some(1.0)) }
}

/// The `styles_version` a library is saved with. A library saved without it (before Default Style (None) held its blending)
/// is read by [`upgrade_saved`]; one saved with it is read as it stands.
pub(crate) const SAVED_VERSION: u32 = 2;

/// The groups of a saved library, saved with `version` (`styles_version`, `None` when the file has none). A library saved
/// before Default Style (None) held its blending gets the entry of today (#32109). That entry is told by its name and its empty
/// values alone, so a library of a later version, where such an entry is the user's own, is left as it is.
pub(crate) fn upgrade_saved(mut groups: Vec<Group<StylePreset>>, version: Option<u64>) -> Vec<Group<StylePreset>> {
    if version.is_some_and(|v| v >= u64::from(SAVED_VERSION)) {
        return groups;
    }
    let none = none_style();
    let old = StylePreset { blend: None, fill_opacity: None, opacity: None, builtin_reset: false, ..none.clone() };
    // Subgroups too: a library file can hold them, and the version it is saved with afterwards ends the upgrade.
    let mut pending: Vec<&mut Group<StylePreset>> = groups.iter_mut().collect();
    while let Some(group) = pending.pop() {
        pending.extend(group.subgroups.iter_mut());
        group.items.iter_mut().filter(|style| **style == old).for_each(|style| *style = none.clone());
    }
    groups
}

/// Built-in style groups (our own designs).
pub fn builtin() -> Vec<Group<StylePreset>> {
    let s = StylePreset::from_spec;
    vec![
        Group::new(
            "Basics",
            vec![
                none_style(),
                s("Drop Shadow", json!([["dropShadow", {"distance": 6, "size": 8, "opacity": 60}]]), None),
                s("Soft Shadow", json!([["dropShadow", {"distance": 2, "size": 16, "opacity": 45}]]), None),
                s("Black Stroke", json!([["stroke", {"size": 3, "color": "#000000", "position": "outside"}]]), None),
                s("White Stroke", json!([["stroke", {"size": 3, "color": "#ffffff", "position": "outside"}]]), None),
                s("Inner Shadow", json!([["innerShadow", {"distance": 4, "size": 6, "opacity": 55}]]), None),
                s("Outer Glow", json!([["outerGlow", {"size": 14, "color": "#ffe9a8", "opacity": 80}]]), None),
                s("Emboss", json!([["bevelEmboss", {"style": "emboss", "size": 4, "depth": 120}]]), None),
            ],
        ),
        Group::new(
            "Text Effects",
            vec![
                s(
                    "Neon Blue",
                    json!([["colorOverlay", {"color": "#d8f4ff"}], ["innerGlow", {"color": "#3fb6ff", "size": 6, "opacity": 90, "blend": "normal"}], ["outerGlow", {"color": "#1e90ff", "size": 22, "opacity": 90}]]),
                    None,
                ),
                s(
                    "Neon Pink",
                    json!([["colorOverlay", {"color": "#ffe1f3"}], ["innerGlow", {"color": "#ff4fb4", "size": 6, "opacity": 90, "blend": "normal"}], ["outerGlow", {"color": "#ff2d95", "size": 22, "opacity": 90}]]),
                    None,
                ),
                s(
                    "Chrome",
                    json!([["gradientOverlay", {"from": "#3a3f47", "to": "#f4f6f8", "angle": 90}], ["bevelEmboss", {"style": "inner", "size": 6, "depth": 250, "soften": 1}], ["stroke", {"size": 1, "color": "#2a2d33", "position": "outside"}]]),
                    None,
                ),
                s(
                    "Gold",
                    json!([["gradientOverlay", {"from": "#8a5a12", "to": "#ffe08a", "angle": 90}], ["bevelEmboss", {"style": "inner", "size": 5, "depth": 180}], ["dropShadow", {"distance": 3, "size": 5, "opacity": 50}]]),
                    None,
                ),
                s(
                    "Comic Outline",
                    json!([["colorOverlay", {"color": "#ffd23f"}], ["stroke", {"size": 4, "color": "#111111", "position": "outside"}], ["dropShadow", {"distance": 6, "size": 0, "opacity": 100, "angle": 135}]]),
                    None,
                ),
                s(
                    "Letterpress",
                    json!([["colorOverlay", {"color": "#5b6168"}], ["innerShadow", {"distance": 2, "size": 2, "opacity": 70}], ["dropShadow", {"distance": 1, "size": 0, "color": "#ffffff", "opacity": 60, "blend": "screen", "angle": 90}]]),
                    None,
                ),
                s("Hollow", json!([["stroke", {"size": 2, "color": "#222222", "position": "inside"}]]), Some(0.0)),
            ],
        ),
        Group::new(
            "Buttons",
            vec![
                s(
                    "Glass",
                    json!([["gradientOverlay", {"from": "#2b6cb0", "to": "#90cdf4", "angle": 90}], ["innerGlow", {"color": "#ffffff", "size": 6, "opacity": 45, "blend": "screen"}], ["bevelEmboss", {"style": "inner", "size": 8, "depth": 100, "soften": 4}], ["dropShadow", {"distance": 3, "size": 8, "opacity": 40}]]),
                    None,
                ),
                s(
                    "Gel Green",
                    json!([["gradientOverlay", {"from": "#1f7a3a", "to": "#7be495", "angle": 90}], ["innerShadow", {"distance": 2, "size": 5, "opacity": 35}], ["bevelEmboss", {"style": "inner", "size": 10, "depth": 150, "soften": 6}]]),
                    None,
                ),
                s(
                    "Pressed",
                    json!([["colorOverlay", {"color": "#d7dbe0"}], ["innerShadow", {"distance": 3, "size": 6, "opacity": 60}], ["stroke", {"size": 1, "color": "#9aa1a9", "position": "inside"}]]),
                    None,
                ),
                s(
                    "Pill Red",
                    json!([["gradientOverlay", {"from": "#9b1c1c", "to": "#f87171", "angle": 90}], ["bevelEmboss", {"style": "pillow", "size": 6, "depth": 120}], ["dropShadow", {"distance": 2, "size": 4, "opacity": 45}]]),
                    None,
                ),
                s("Flat Shadow", json!([["colorOverlay", {"color": "#3b82f6"}], ["dropShadow", {"distance": 5, "size": 0, "opacity": 35, "angle": 90}]]), None),
                s(
                    "Satin Plum",
                    json!([["colorOverlay", {"color": "#7e3a8c"}], ["satin", {"color": "#1b0420", "opacity": 55, "size": 18, "distance": 14}], ["bevelEmboss", {"style": "inner", "size": 4, "depth": 80}]]),
                    None,
                ),
            ],
        ),
    ]
}

pub fn find_style<'a>(s: &'a Session, p: &Value, cmd: &str) -> Result<&'a StylePreset> {
    let name = req_str(p, "preset", cmd)?;
    let (gi, ii) = find(&s.presets().styles, name, str_param(p, "group")).ok_or_else(|| bad(cmd, format!("no style \"{name}\" (see style.presets.list)")))?;
    Ok(&s.presets().styles[gi].items[ii])
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let (groups, outside) = split_outside(&s.presets().styles);
    let groups: Vec<Value> = groups.iter().map(|g| json!({"name": g.name, "presets": g.items.iter().map(StylePreset::to_json).collect::<Vec<_>>()})).collect();
    Ok(json!({"groups": groups, "ungrouped": outside.into_iter().map(StylePreset::to_json).collect::<Vec<_>>()}))
}

/// Target layers: `"layers": [ids]`, `"layer": id`, else every selected layer.
fn targets(s: &Session, p: &Value) -> Vec<photocraft_doc::LayerId> {
    if let Some(a) = p.get("layers").and_then(Value::as_array) {
        return a.iter().filter_map(Value::as_u64).map(photocraft_doc::LayerId).collect();
    }
    if let Some(id) = p.get("layer").and_then(Value::as_u64) {
        return vec![photocraft_doc::LayerId(id)];
    }
    if let Some(id) = drop_layer(s, p) {
        return vec![id];
    }
    crate::layer_multi_cmds::selected(s)
}

/// The document pixel a canvas drop's `at` names: `None` without one, an error when it is not two whole numbers.
fn drop_point(p: &Value) -> Result<Option<(i32, i32)>> {
    let Some(at) = p.get("at").filter(|at| !at.is_null()) else { return Ok(None) };
    let pixel = |coord: &Value| coord.as_i64().and_then(|n| i32::try_from(n).ok());
    match at.as_array().map(Vec::as_slice) {
        Some([x, y]) => pixel(x).zip(pixel(y)).map(Some),
        _ => None,
    }
    .ok_or_else(|| bad("style.presets.apply", "`at` must be [x, y] in whole document pixels"))
}

/// The layer a style dropped on the canvas at `at` goes to: the uppermost one with content under the drop point, as for a
/// dropped pattern or gradient (#32112). `None` keeps the selected layers, as before: no `at` or `layer`/`layers` given,
/// a point outside the canvas, several layers selected, or a hit on an adjustment layer, an artboard or a layer with Lock
/// All (those cases were not measured).
fn drop_layer(s: &Session, p: &Value) -> Option<photocraft_doc::LayerId> {
    if p.get("layers").is_some() || p.get("layer").is_some() {
        return None;
    }
    let (x, y) = drop_point(p).ok().flatten()?;
    let st = s.active()?;
    if st.selected_layers().len() > 1 || !st.doc.bounds().contains(x, y) {
        return None;
    }
    // With a piece floating, the layer is the one found with the piece placed, as it is once the piece has dropped, so the
    // call judges the same layer before and after.
    let placed = crate::float_cmds::displayed(st, (0, 0));
    let doc = placed.as_ref().unwrap_or(&st.doc);
    let id = super::gradients::drop_target(doc, x, y)?;
    let layer = doc.layer(id)?;
    let styleable = !matches!(layer.content, photocraft_doc::LayerContent::Adjustment(_)) && layer.artboard().is_none() && !layer.locks.all;
    styleable.then_some(id)
}

/// Whether a drop at `at` lands where only the Background is: the Background then becomes active and takes nothing.
fn drops_on_background(s: &Session, p: &Value) -> Option<photocraft_doc::LayerId> {
    let id = drop_layer(s, p)?;
    s.active().is_some_and(|st| st.doc.is_background(id)).then_some(id)
}

/// Resolves each effect's pattern, plus the patterns that strokes and bevels name, copied from the library.
fn resolve_style_effects(s: &Session, fx_list: &[Effect]) -> Result<(Vec<Effect>, Vec<Pattern>)> {
    let mut effects = Vec::new();
    let mut pats = Vec::new();
    for fx in fx_list {
        let (fx, pat) = crate::pattern_cmds::resolve_effect(s, fx.clone())?;
        // A pattern stroke saved with no pattern yet (a stroke just switched to Pattern) takes the Patterns panel's
        // selected pattern, else the first library pattern, as `layer.layerStyle.stroke` does (#16766); one that names
        // its pattern stays as it is. Without a usable pattern the preset still applies, with a stroke that paints
        // nothing.
        let (fx, stroke_pat) = crate::pattern_cmds::resolve_stroke_pattern(s, fx.clone(), &Value::Null).unwrap_or((fx, None));
        effects.push(fx);
        pats.extend(pat);
        pats.extend(stroke_pat);
    }
    // Pattern strokes and bevel textures name their pattern too: copy it when the library has it.
    for (name, id) in photocraft_io::asl_map::referenced_patterns(&effects) {
        if let Some(pat) = crate::pattern_cmds::resolve(s, if id.is_empty() { &name } else { &id }).filter(|_| !(id.is_empty() && name.is_empty())) {
            pats.push(pat);
        }
    }
    Ok((effects, pats))
}

/// Writes a preset onto one layer: replaces its effects, or appends to them when `add`.
pub(crate) fn apply_to_layer(l: &mut Layer, style: &StylePreset, effects: &[Effect], add: bool) {
    if add {
        l.effects.items.extend(effects.iter().cloned());
    } else {
        l.effects.items = effects.to_vec();
        l.effects.psd_raw = None;
    }
    // A preset's effects sit in Photoshop's canonical kind order on the layer, whatever order the
    // preset stored them in (drop shadow last); same-kind instances keep their relative order.
    photocraft_doc::sort_effects_canonical(&mut l.effects.items);
    l.effects.psd_raw = None;
    l.effects.enabled = true;
    // Adding keeps the layer's blending unless the preset carries some: a blend mode, or
    // an Opacity saved on its own (`style.presets.new` with `includeBlending: false`). The built-in Default Style (None) adds
    // no blending, opacity or fill (a style saved with the same values does); as with any added style, the sort, the reset of
    // `psd_raw` and `effects.enabled = true` above still happen.
    if !add || ((style.blend.is_some() || style.opacity.is_some()) && !style.builtin_reset) {
        if let Some(b) = style.blend {
            l.blend = b;
        }
        // A clear style has no blend or Opacity, so only a replacing apply gets here with one.
        if let Some(f) = style.replacing_fill() {
            l.fill_opacity = f;
        }
        if let Some(o) = style.opacity {
            l.opacity = o;
        }
    }
}

/// Whether `style.presets.apply` with `p` only makes the Background active (a drop where only the Background is): it adds no
/// History step, so a floating selection stays floating ([`crate::float_cmds::before_dispatch`] asks).
pub(crate) fn drop_only_selects(s: &Session, id: &str, p: &Value) -> bool {
    id == "style.presets.apply" && drops_on_background(s, p).is_some()
}

/// A malformed `at` is refused, and the Background alone takes no style (#32106), also when it is named more than once.
/// Among several layers, or with `add`, it still becomes a normal one. Asked before a floating selection drops, so that a
/// refused style changes nothing.
pub(crate) fn admit_apply(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id != "style.presets.apply" {
        return Ok(());
    }
    drop_point(p)?;
    if p.get("add").and_then(Value::as_bool) == Some(true) || drops_on_background(s, p).is_some() {
        return Ok(());
    }
    check_background(s, &targets(s, p), id)
}

/// The refusal of [`admit_apply`] for the command `id`.
pub(crate) fn check_background(s: &Session, ids: &[photocraft_doc::LayerId], id: &str) -> Result<()> {
    if !ids.is_empty() && s.active().is_some_and(|d| ids.iter().all(|id| d.doc.is_background(*id))) {
        return Err(bad(id, "the Background can't have a style; nothing was applied"));
    }
    Ok(())
}

/// Refuses a style when every layer it would go to has Lock All of its own (#32107). Several layers of which only some
/// are locked still all take it (not measured). Not part of the command's `enabled` check: that one sees only the
/// active layer, and would refuse a call whose `layers` name an unlocked one.
pub(crate) fn check_locks(s: &Session, ids: &[photocraft_doc::LayerId]) -> Result<()> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    match ids.first() {
        Some(first) if ids.iter().all(|id| doc.layer(*id).is_some_and(|l| l.locks.all)) => crate::layer_style::check_not_lock_all(s, *first),
        _ => Ok(()),
    }
}

/// [`check_locks`] for a call that has not run yet: `Session::admit` asks before a floating selection drops, so a
/// refused call leaves it floating.
pub(crate) fn locked_refusal(s: &Session, p: &Value) -> Result<()> {
    if drops_on_background(s, p).is_some() {
        return Ok(());
    }
    check_locks(s, &targets(s, p))
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "style.presets.apply";
    let style = find_style(s, p, CMD)?.clone();
    let add = p.get("add").and_then(Value::as_bool).unwrap_or(false);
    drop_point(p)?;
    // A drop where only the Background is selects it and applies nothing (#32112). A floating selection stays floating:
    // `drop_only_selects` keeps it from dropping.
    if let Some(background) = drops_on_background(s, p) {
        let floating = s.active().is_some_and(|st| crate::float_cmds::floating(st).is_some());
        s.select_layer(background)?;
        // A change of the layer selection moves the revision a floating piece is valid for; the piece stays floating through it.
        if floating
            && let Some(st) = s.active_mut()
            && let Some(f) = st.floating.as_mut()
        {
            f.revision = st.revision;
        }
        return Ok(json!({"layers": [], "style": style.name}));
    }
    let dropped = drop_layer(s, p);
    let ids = targets(s, p);
    if ids.is_empty() {
        return Err(bad(CMD, "no target layers"));
    }
    check_locks(s, &ids)?;
    // Pattern overlays name their pattern; resolve to library patterns copied into the document.
    let (effects, pats) = resolve_style_effects(s, &style.effects)?;
    s.edit("Apply Style", |doc, active| {
        // The layer a drop styles becomes the active one, in the same History step.
        if dropped.is_some() {
            *active = dropped;
        }
        for pat in &pats {
            crate::pattern_cmds::ensure_in_doc(doc, pat);
        }
        // A preset's colours are RGB; the layer's are in the document's mode.
        let mode = doc.mode;
        let effects: Vec<_> = effects.iter().cloned().map(|e| e.in_mode(mode)).collect();
        for id in &ids {
            // Styles can't sit on the Background: Photoshop turns it into a normal layer first.
            crate::extra_cmds::background_to_layer(doc, *id);
            let l = doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?;
            apply_to_layer(l, &style, &effects, add);
        }
        Ok(())
    })?;
    Ok(json!({"layers": ids.iter().map(|i| i.0).collect::<Vec<_>>(), "style": style.name}))
}

fn new_preset(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "style.presets.new";
    let id = crate::commands::layer_param(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let l = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let with_fx = p.get("includeEffects").and_then(Value::as_bool).unwrap_or(true);
    let with_blend = p.get("includeBlending").and_then(Value::as_bool).unwrap_or(true);
    if !with_fx && !with_blend {
        return Err(bad(CMD, "include effects and/or blending options"));
    }
    // An explicit effect list (the Layer Style dialog's pending state, in
    // `layer.layerStyle.<kind>` param form) replaces the layer's own effects.
    let listed = p
        .get("effects")
        .and_then(Value::as_array)
        .map(|list| -> Result<Vec<Effect>> {
            list.iter()
                .map(|e| {
                    let kind = e.get(0).and_then(Value::as_str).ok_or_else(|| bad(CMD, "each effect is [kind, params] or [kind, params, snapshot]"))?;
                    let params = e.get(1).unwrap_or(&Value::Null);
                    // Malformed gradient stops are refused here as the style commands refuse them, not built as a default.
                    crate::layer_style::check_gradient_params(params, CMD)?;
                    match e.get(2) {
                        // The effect as the layer stores it, with the params present laid over it: a
                        // value the dialog left out keeps what the layer has, outside the page's
                        // typed ranges included (#21668), as the dialog's OK does.
                        Some(snapshot) => {
                            // A number past f32 in the snapshot would parse as infinity and be saved.
                            crate::commands::check_f32_values(CMD, snapshot)?;
                            let mut fx: Effect = serde_json::from_value(snapshot.clone()).map_err(|err| bad(CMD, format!("bad effect snapshot: {err}")))?;
                            if crate::layer_style::kind_of(&fx) != kind {
                                return Err(bad(CMD, format!("effect snapshot is a {}, not `{kind}`", crate::layer_style::kind_of(&fx))));
                            }
                            // Transparency alone is fine on a glow that already is a gradient.
                            let stored_gradient =
                                matches!(&fx, Effect::OuterGlow(g) | Effect::InnerGlow(g) if matches!(g.paint, photocraft_doc::FxPaint::Gradient(_)));
                            crate::layer_style::check_glow_opacity_stops(kind, params, stored_gradient, CMD)?;
                            // A value past f32 is refused here: the overlay would skip it silently
                            // and save the snapshot as it was.
                            crate::commands::check_f32_values(CMD, params)?;
                            crate::layer_style::overlay_effect(&mut fx, params);
                            // Colour midpoints are refused here as the layer commands refuse them, not stored for the
                            // renderer to drop or fill in (#14911).
                            crate::layer_style::check_midpoints(&fx, params, CMD)?;
                            Ok(fx)
                        }
                        None => {
                            crate::layer_style::check_glow_opacity_stops(kind, params, false, CMD)?;
                            let fx = effect_from_params(kind, params).ok_or_else(|| bad(CMD, format!("unknown effect {kind}")))?;
                            crate::layer_style::check_midpoints(&fx, params, CMD)?;
                            Ok(fx)
                        }
                    }
                })
                .collect()
        })
        .transpose()?;
    let style = StylePreset {
        name: unique_name(&s.presets().styles, str_param(p, "name").unwrap_or("Style")),
        effects: match listed {
            Some(fx) => fx,
            None => {
                if with_fx {
                    l.effects.items.clone()
                } else {
                    Vec::new()
                }
            }
        },
        blend: p.get("blend").and_then(Value::as_str).and_then(crate::commands::parse_blend).or_else(|| with_blend.then_some(l.blend)),
        fill_opacity: p.get("fillOpacity").and_then(Value::as_f64).map(|v| (v / 100.0).clamp(0.0, 1.0) as f32).or_else(|| with_blend.then_some(l.fill_opacity)),
        opacity: p.get("opacity").and_then(Value::as_f64).map(|v| (v / 100.0).clamp(0.0, 1.0) as f32).or_else(|| with_blend.then_some(l.opacity)),
        builtin_reset: false,
    };
    // Without a group the style stands outside them, after the last one (#32118).
    let group = str_param(p, "group");
    let gi = group_index(&mut s.presets_mut().styles, Some(group.unwrap_or(OUTSIDE_GROUPS)));
    let out = json!({"name": style.name, "group": group, "effects": style.effects.len()});
    s.presets_mut().styles[gi].items.push(style);
    presets_changed(s);
    Ok(out)
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let action = req_str(p, "action", "style.presets.edit")?.to_string();
    // A clear style is known by its name: find one about to be renamed, so it can keep its reset.
    let styles = &s.presets().styles;
    let clear =
        str_param(p, "preset").filter(|_| action == "rename").and_then(|name| find_param_loc(styles, name, p)).filter(|loc| loc.item(styles).is_clear_style());
    let r = edit_groups(&mut s.presets_mut().styles, &action, p, "style.presets.edit")?;
    if let Some(loc) = clear {
        let style = loc.item_mut(&mut s.presets_mut().styles);
        if !style.is_clear_style() {
            style.fill_opacity.get_or_insert(1.0);
        }
    }
    // Once its last style is gone, the library is as it was before the first one.
    s.presets_mut().styles.retain(|g| g.name != OUTSIDE_GROUPS || !g.items.is_empty());
    presets_changed(s);
    Ok(r)
}

fn reset(s: &mut Session, p: &Value) -> Result<Value> {
    let mut b = builtin();
    if p.get("append").and_then(Value::as_bool).unwrap_or(false) {
        for g in &mut b {
            g.name = super::gradients::unique_group(&s.presets().styles, &g.name);
        }
        s.presets_mut().styles.extend(b);
    } else {
        s.presets_mut().styles = b;
    }
    presets_changed(s);
    Ok(json!({"groups": split_outside(&s.presets().styles).0.len()}))
}

/// Swatch for the Styles panel: the style on a rounded square, `size`² RGBA8 (straight alpha,
/// transparent around the square).
///
/// A style that adds nothing (Default Style (None), or one saved with blending options only) draws
/// the "none" picture, whatever its blend mode and Fill; see [`sample_thumbnail`] for the sample
/// tile the blending options do act on.
pub fn thumbnail(s: &Session, style: &StylePreset, size: u32) -> Vec<u8> {
    if style.effects.is_empty() {
        return none_thumbnail(size);
    }
    sample_thumbnail(s, style, size)
}

/// The "none" swatch: a white tile crossed by a red line from its bottom-left to its top-right
/// corner, so it reads as "no style" by its shape. A thin grey edge keeps the tile visible on light
/// panels. `size`² RGBA8, like [`thumbnail`].
fn none_thumbnail(size: u32) -> Vec<u8> {
    let size = size.clamp(8, 256);
    let m = (size as f32 * 0.2).round();
    let (x0, x1) = (m, size as f32 - m);
    let r = size as f32 * 0.12;
    let half_line = (size as f32 * 0.03).max(0.75);
    let mut px = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let qx = (cx - (x0 + x1) / 2.0).abs() - ((x1 - x0) / 2.0 - r);
            let qy = (cy - (x0 + x1) / 2.0).abs() - ((x1 - x0) / 2.0 - r);
            let d = (qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0)) - r;
            let a = (0.5 - d).clamp(0.0, 1.0);
            let edge = (1.5 + d).clamp(0.0, 1.0);
            let line = (half_line + 0.5 - (cx + cy - (x0 + x1)).abs() / std::f32::consts::SQRT_2).clamp(0.0, 1.0);
            let mix = |white: f32, grey: f32, red: f32| {
                let v = white + (grey - white) * edge;
                ((v + (red - v) * line) * 255.0).round().clamp(0.0, 255.0) as u8
            };
            px.extend_from_slice(&[mix(1.0, 0.6, 0.85), mix(1.0, 0.6, 0.1), mix(1.0, 0.6, 0.1), (a * 255.0).round() as u8]);
        }
    }
    px
}

/// The style's effects, blend mode and Fill on the grey sample tile: `thumbnail` for a style with
/// effects, and the Layer Style dialog's live preview for any draft, so a draft without effects
/// still shows its Fill. `size`² RGBA8, like [`thumbnail`].
pub fn sample_thumbnail(s: &Session, style: &StylePreset, size: u32) -> Vec<u8> {
    let size = size.clamp(8, 256);
    let mut doc = Document::new("style", Size::new(size, size), ColorMode::Rgb, SampleType::U8);
    let fmt = doc.pixel_format();
    let mut l = Layer::raster("swatch", fmt);
    let m = (size as f32 * 0.2).round();
    let (x0, x1) = (m, size as f32 - m);
    let r = size as f32 * 0.12;
    if let Some(surf) = l.surface_mut() {
        let mut px = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            for x in 0..size {
                // Coverage of a rounded square (1 px anti-aliasing).
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                let qx = (cx - (x0 + x1) / 2.0).abs() - ((x1 - x0) / 2.0 - r);
                let qy = (cy - (x0 + x1) / 2.0).abs() - ((x1 - x0) / 2.0 - r);
                let d = (qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0)) - r;
                let a = (0.5 - d).clamp(0.0, 1.0);
                px.extend_from_slice(&[0.86, 0.86, 0.86, a]);
            }
        }
        surf.write_region(Rect::new(0, 0, size as i32, size as i32), &px);
    }
    for fx in &style.effects {
        if let Ok((fx, pat)) = crate::pattern_cmds::resolve_effect(s, fx.clone()) {
            if let Some(p) = pat {
                crate::pattern_cmds::ensure_in_doc(&mut doc, &p);
            }
            l.effects.items.push(fx);
        }
    }
    l.effects.enabled = true;
    if let Some(b) = style.blend {
        l.blend = b;
    }
    if let Some(f) = style.fill_opacity {
        l.fill_opacity = f;
    }
    doc.layers.push(l);
    photocraft_compose::render(&doc, doc.bounds()).to_rgba8().pixels
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "style.presets.list",
            label: "Style Presets",
            menu: &[],
            shortcut: None,
            params: "{} → {groups:[{name,presets:[{name,effects,blend,fillOpacity,opacity}]}],ungrouped:[preset] (the styles outside the groups)}",
            enabled: always,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: "style.presets.apply",
            label: "Apply Style",
            menu: &[],
            shortcut: None,
            params: r##"{"preset":name,"group":name?,"layers":[ids]? (takes precedence over layer),"layer":id? (default: the selected layers),"add":bool=false (⇧-click: add to the existing effects),"at":[x,y]? (a drop on the canvas at this document pixel: the uppermost layer with content there takes the style and becomes active; where only the Background is, the Background becomes active and nothing is applied (layers: []), a floating selection stays floating; a malformed point is refused before a floating selection drops; layers/layer take precedence, and outside the canvas, with several layers selected, or on an adjustment layer, an artboard or a layer with Lock All the selected layers take it)} → {layers,style}"##,
            enabled: has_layer,
            run: apply,
            journal: true,
        },
        CommandSpec {
            id: "style.presets.new",
            label: "New Style…",
            menu: &[],
            shortcut: None,
            params: r##"{"name":str="Style","group":name? (default: after the groups, outside them),"layer":id?,"includeEffects":bool=true,"includeBlending":bool=true,"effects":[[kind, params, effect?]]? (explicit list, e.g. the Layer Style dialog's pending state; overrides includeEffects; `effect` is a stored effect the params are applied over),"blend":str?,"fillOpacity":0..100?,"opacity":0..100? (override the layer's blending options)}"##,
            enabled: has_layer,
            run: new_preset,
            journal: true,
        },
        CommandSpec {
            id: "style.presets.edit",
            label: "Edit Style Presets",
            menu: &[],
            shortcut: None,
            params: super::GROUP_EDIT_PARAMS,
            enabled: always,
            run: edit,
            journal: true,
        },
        CommandSpec {
            id: "style.presets.reset",
            label: "Restore Default Styles",
            menu: &[],
            shortcut: None,
            params: r##"{"append":bool=false}"##,
            enabled: always,
            run: reset,
            journal: true,
        },
    ]
}

#[cfg(test)]
#[path = "styles_fill_tests.rs"]
mod styles_fill_tests;

#[cfg(test)]
#[path = "styles_ungrouped_tests.rs"]
mod styles_ungrouped_tests;

#[cfg(test)]
#[path = "styles_locked_tests.rs"]
mod styles_locked_tests;
