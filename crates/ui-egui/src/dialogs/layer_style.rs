//! Photoshop-style Layer Style dialog: the framework's `HostedLayerStyle` on the dialog host over a
//! `LayerStyleDraft`. This module converts the layer's effects to and from the draft's typed style
//! (`draft_of`, `apply`), answers the dialog's asks (`take`) and builds the canvas preview.
//!
//! The effect parameters keep the command grammar (`layer.layerStyle.replace`): a parameter the
//! dialog's field tables do not name, and the `fx` snapshot of each loaded effect, travel in the
//! draft as `StyleValue::Other` so everything the dialog doesn't model (imported contours, PSD data)
//! survives an apply.

use photocraft_engine::presets::PresetsExt;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;

use craft::color_ui::gradient::GradientStops;
use craft::color_ui::ui::ColorPickerDialog;
use craft::imaging::layer_style::{
    BlendIf, BlendIfRange, Blending, EffectField, EffectId, EffectInstance, EffectKind, EffectSpec, FieldKind, FieldUnit, Knockout, LayerStyle,
    LayerStyleDraft, LayerStylePage, StyleParams, StyleValue,
};
use craft::imaging::ui::layer_style::{ContourEditorDialog, GradientPresetGroup, HostedLayerStyle, LayerStyleAsk};
use craft::theme::Srgba;
use craft::ui::contract::Entry;
use craft::ui::contract::Tracked;
use craft::ui::dialog::{DialogId, DialogResult};
use craft::ui::list::ThumbAspect;
use craft::ui::patterns::blend_keys::blend_entries;
use craft::ui::patterns::presets::{PresetFns, PresetRow, PresetSource, ThumbInfo};
use craft::ui::primitives::ContentPainterCx;
use craft::ui::primitives::FacePaint;
use craft::ui::primitives::textures::TextureCache;
use craft::ui::runtime::env::{Env, Label};
use craft::ui::runtime::memory::{SaveKey, run_value, set_run_value};
use egui::{ColorImage, Pos2, Rect, pos2};
use photocraft_doc::effects::{FxPaint, GlowSource, GlowTechnique, StrokePosition};
use photocraft_doc::{Document, Effect, Layer, LayerId};
use photocraft_engine::Session;
use photocraft_engine::pattern_cmds::PatternLibrary;
use photocraft_engine::presets::gradients::GradientPreset;
use photocraft_engine::presets::styles::StylePreset;
use serde_json::{Map, Value, json};

use crate::panels::preset_browser::{Folder, StyleLibrary};
use crate::state::Tool;
use crate::{PhotocraftApp, color_picker_ui};

#[cfg(test)]
mod bevel_last_used_tests;
#[cfg(test)]
mod bevel_range_alert_tests;
#[cfg(test)]
mod bevel_reset_angle_tests;
#[cfg(test)]
mod blend_mode_list_tests;
#[cfg(test)]
mod channel_names_tests;
#[cfg(test)]
mod color_overlay_picker_title_tests;
pub(crate) mod color_picker;
mod contour;
#[cfg(not(target_arch = "wasm32"))] // the control channel it serves is native only.
pub(crate) mod control_fields;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))] // `crate::control`, which the tests drive, is native only.
mod control_fields_tests;
#[cfg(test)]
mod drop_shadow_last_values_tests;
#[cfg(test)]
mod drop_shadow_max_ten_tests;
#[cfg(test)]
mod drop_shadow_ranges_tests;
#[cfg(test)]
mod effect_blend_separators_tests;
mod gradient_field;
#[cfg(test)]
mod gradient_method_tests;
#[cfg(test)]
mod gradient_overlay_dither_tests;
#[cfg(test)]
mod gradient_overlay_group_tests;
#[cfg(test)]
mod gradient_overlay_last_values_tests;
#[cfg(test)]
mod gradient_overlay_method_menu_tests;
#[cfg(test)]
mod gradient_overlay_preset_picker_tests;
#[cfg(test)]
mod gradient_overlay_reset_alignment_tests;
#[cfg(test)]
mod inner_shadow_last_values_tests;
#[cfg(test)]
mod inner_shadow_local_angle_tests;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))] // `crate::control`, which the tests drive, is native only.
mod name_field_tests;
#[cfg(test)]
mod new_style_shadow_ranges_tests;
#[cfg(test)]
mod opacity_alert_tests;
#[cfg(test)]
mod outer_glow_last_values_tests;
#[cfg(test)]
mod panel_live_tests;
#[cfg(test)]
mod pattern_delete_confirm_tests;
pub(crate) mod pattern_field;
#[cfg(test)]
mod pattern_overlay_drag_tests;
#[cfg(test)]
mod pattern_overlay_gear_tests;
#[cfg(test)]
mod pattern_overlay_last_values_tests;
#[cfg(test)]
mod pattern_overlay_link_toggle_tests;
#[cfg(test)]
mod pattern_overlay_picker_tests;
#[cfg(test)]
mod picker_canvas_sample_tests;
#[cfg(test)]
mod preview_swatch_size_tests;
#[cfg(test)]
mod satin_canvas_drag_tests;
#[cfg(test)]
mod satin_ranges_tests;
#[cfg(test)]
mod saved_pattern_preview_tests;
mod stroke_fill;
#[cfg(test)]
mod stroke_fill_tests;
#[cfg(test)]
mod stroke_last_values_tests;
#[cfg(test)]
mod stroke_max_ten_tests;

/// The Styles preset gallery page id.
pub const STYLES_PAGE: &str = "styles";
/// The Blending Options page id (not an effect).
pub const BLENDING: &str = "blendingOptions";

/// Effect kinds in Photoshop's list order: (command kind, label).
pub const KINDS: &[(&str, &str)] = &[
    ("bevelEmboss", "Bevel & Emboss"),
    ("stroke", "Stroke"),
    ("innerShadow", "Inner Shadow"),
    ("innerGlow", "Inner Glow"),
    ("satin", "Satin"),
    ("colorOverlay", "Color Overlay"),
    ("gradientOverlay", "Gradient Overlay"),
    ("patternOverlay", "Pattern Overlay"),
    ("outerGlow", "Outer Glow"),
    ("dropShadow", "Drop Shadow"),
];

fn kind_of(e: &Effect) -> &'static str {
    photocraft_engine::layer_style::kind_of(e)
}

/// The engine's factory defaults for `kind`. Gradient Overlay's From and To are left out: the page
/// models a stop list, and the engine would let a From/To pair override it.
fn defaults(kind: &str) -> Value {
    let mut p = photocraft_engine::layer_style::effect_defaults(kind);
    if kind == "gradientOverlay" {
        drop_from_to(&mut p);
        // Dither starts off, as in the reference application (#14901).
        p["dither"] = json!(false);
    } else if kind == "stroke" {
        // The Gradient and Pattern Fill Types' rows (#16766).
        stroke_fill::defaults(&mut p);
    } else if kind == EffectKind::PatternOverlay.key() {
        p["phaseX"] = json!(0.0);
        p["phaseY"] = json!(0.0);
    }
    p
}

fn drop_from_to(p: &mut Value) {
    if let Some(o) = p.as_object_mut() {
        o.remove("from");
        o.remove("to");
    }
}

/// `params` over the factory defaults of `kind`.
fn with_defaults(kind: &str, params: &Value) -> Value {
    let mut p = defaults(kind);
    if let (Some(o), Some(pv)) = (p.as_object_mut(), params.as_object()) {
        for (k, v) in pv {
            o.insert(k.clone(), v.clone());
        }
    }
    if kind == "stroke" {
        // A stroke default saved before Fill Type existed keeps its gradient (#16766).
        stroke_fill::legacy_fill_type(&mut p, params);
    }
    p
}

/// Params for a new instance: the user default saved by Make Default over the factory
/// defaults (#9477), with the shared light angle filled in.
fn fresh_params(kind: &str, light: f32, user: Option<&Value>) -> Value {
    let mut p = user.map_or_else(|| defaults(kind), |u| with_defaults(kind, u));
    if p.get("useGlobalLight").and_then(Value::as_bool) == Some(true) {
        p["angle"] = json!(light);
    }
    p
}

fn hex(c: &photocraft_doc::Color) -> String {
    let [r, g, b, _] = c.to_rgba8();
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Current values of an existing effect, in the command's parameter units —
/// only the keys this dialog models. Everything else (such as imported contour curves)
/// is left out so the apply overlay can't clobber it.
/// `light` is the document's global light angle: an effect that uses it shows that angle.
fn values_of(e: &Effect, light: f32) -> Value {
    let mut v = defaults(kind_of(e));
    let set = |v: &mut Value, k: &str, x: Value| {
        v[k] = x;
    };
    let drop_keys = |v: &mut Value, keys: &[&str]| {
        if let Some(o) = v.as_object_mut() {
            for k in keys {
                o.remove(*k);
            }
        }
    };
    match e {
        Effect::DropShadow(s) | Effect::InnerShadow(s) => {
            set(&mut v, "blend", json!(s.common.blend.label()));
            set(&mut v, "opacity", json!((s.common.opacity * 100.0).round()));
            set(&mut v, "color", json!(hex(&s.color)));
            set(&mut v, "angle", json!(if s.use_global_light { light } else { s.angle }));
            set(&mut v, "useGlobalLight", json!(s.use_global_light));
            set(&mut v, "distance", json!(s.distance));
            set(&mut v, if matches!(e, Effect::DropShadow(_)) { "spread" } else { "choke" }, json!((s.spread * 100.0).round()));
            set(&mut v, "size", json!(s.size));
            set(&mut v, "contour", photocraft_engine::layer_style::contour_param(&s.contour));
            set(&mut v, "antiAlias", json!(s.anti_alias));
            set(&mut v, "noise", json!((s.noise * 100.0).round()));
            if matches!(e, Effect::DropShadow(_)) {
                set(&mut v, "knocksOut", json!(s.knocks_out));
            }
        }
        Effect::OuterGlow(g) | Effect::InnerGlow(g) => {
            set(&mut v, "blend", json!(g.common.blend.label()));
            set(&mut v, "opacity", json!((g.common.opacity * 100.0).round()));
            if let FxPaint::Color(c) = &g.paint {
                set(&mut v, "color", json!(hex(c)));
            } else {
                drop_keys(&mut v, &["color"]);
            }
            set(&mut v, "technique", json!(if g.technique == GlowTechnique::Precise { "precise" } else { "softer" }));
            set(&mut v, if matches!(e, Effect::OuterGlow(_)) { "spread" } else { "choke" }, json!((g.spread * 100.0).round()));
            set(&mut v, "size", json!(g.size));
            set(&mut v, "range", json!((g.range * 100.0).round()));
            set(&mut v, "jitter", json!((g.jitter * 100.0).round()));
            set(&mut v, "contour", photocraft_engine::layer_style::contour_param(&g.contour));
            set(&mut v, "antiAlias", json!(g.anti_alias));
            set(&mut v, "noise", json!((g.noise * 100.0).round()));
            if matches!(e, Effect::InnerGlow(_)) {
                set(&mut v, "source", json!(if g.source == GlowSource::Center { "center" } else { "edge" }));
            }
        }
        Effect::Stroke(s) => {
            set(&mut v, "blend", json!(s.common.blend.label()));
            set(&mut v, "opacity", json!((s.common.opacity * 100.0).round()));
            set(&mut v, "size", json!(s.size));
            set(
                &mut v,
                "position",
                json!(match s.position {
                    StrokePosition::Inside => "inside",
                    StrokePosition::Center => "center",
                    _ => "outside",
                }),
            );
            set(&mut v, "overprint", json!(s.overprint));
            // The Fill Type and its rows (#16766); an unchanged value is not sent back (`stroke_fill::entry`).
            stroke_fill::paint_values(&mut v, s);
        }
        Effect::ColorOverlay { common, color } => {
            set(&mut v, "blend", json!(common.blend.label()));
            set(&mut v, "opacity", json!((common.opacity * 100.0).round()));
            set(&mut v, "color", json!(hex(color)));
        }
        Effect::GradientOverlay { common, gradient: g, dither, interpolation } => {
            set(&mut v, "blend", json!(common.blend.label()));
            set(&mut v, "dither", json!(dither));
            set(&mut v, "opacity", json!((common.opacity * 100.0).round()));
            let stops = interpolation.as_ref().map_or(&g.stops, |source| &source.stops);
            if let Some(source) = interpolation {
                set(&mut v, "method", json!(source.method));
                set(&mut v, "smoothness", json!(source.smoothness));
            } else {
                // No recorded method (a baked PSD curve): the factory Smooth (#14900) must not
                // rebuild it on an unchanged OK, so the page shows its stops as they are.
                set(&mut v, "method", json!("custom"));
                drop_keys(&mut v, &["smoothness"]);
            }
            // Photoshop's own opacity stops when the overlay keeps them (#13557).
            let opacity = interpolation.as_ref().filter(|source| !source.opacity_stops.is_empty()).map_or(&g.opacity_stops, |source| &source.opacity_stops);
            // The recorded colour midpoints belong to the source stops (#14911); a baked curve has none.
            let midpoints = interpolation.as_ref().map_or(&[][..], |source| &source.midpoints[..]);
            let shown = gradient_field::with_midpoints(gradient_field::stops_of_doc(stops, opacity), midpoints);
            let (stops, opacity) = gradient_field::stops_to_json(&shown);
            set(&mut v, gradient_field::KEY, stops);
            set(&mut v, gradient_field::OPACITY_KEY, opacity);
            set(&mut v, gradient_field::MIDPOINTS_KEY, gradient_field::midpoints_to_json(&shown));
            set(&mut v, "reverse", json!(g.reverse));
            set(&mut v, "offset", json!([g.offset.0, g.offset.1]));
            set(
                &mut v,
                "style",
                json!(match g.style {
                    photocraft_doc::effects::GradientStyle::Radial => "radial",
                    photocraft_doc::effects::GradientStyle::Angle => "angle",
                    photocraft_doc::effects::GradientStyle::Reflected => "reflected",
                    photocraft_doc::effects::GradientStyle::Diamond => "diamond",
                    photocraft_doc::effects::GradientStyle::ShapeBurst => "shapeburst",
                    photocraft_doc::effects::GradientStyle::Linear => "linear",
                }),
            );
            set(&mut v, "angle", json!(g.angle));
            set(&mut v, "scale", json!((g.scale * 100.0).round()));
        }
        Effect::PatternOverlay { common, name, id, scale, angle, link, phase } => {
            set(&mut v, "blend", json!(common.blend.label()));
            set(&mut v, "opacity", json!((common.opacity * 100.0).round()));
            set(&mut v, "pattern", json!(if id.is_empty() { name } else { id }));
            set(&mut v, "scale", json!((scale * 100.0).round()));
            set(&mut v, "angle", json!(angle));
            set(&mut v, "link", json!(link));
            set(&mut v, "phaseX", json!(phase.0));
            set(&mut v, "phaseY", json!(phase.1));
        }
        Effect::Satin(s) => {
            set(&mut v, "blend", json!(s.common.blend.label()));
            set(&mut v, "opacity", json!((s.common.opacity * 100.0).round()));
            set(&mut v, "color", json!(hex(&s.color)));
            set(&mut v, "angle", json!(s.angle));
            set(&mut v, "distance", json!(s.distance));
            set(&mut v, "size", json!(s.size));
            set(&mut v, "invert", json!(s.invert));
            set(&mut v, "contour", photocraft_engine::layer_style::contour_param(&s.contour));
            set(&mut v, "antiAlias", json!(s.anti_alias));
        }
        Effect::BevelEmboss(b) => {
            set(
                &mut v,
                "style",
                json!(match b.style {
                    photocraft_doc::effects::BevelStyle::OuterBevel => "outer",
                    photocraft_doc::effects::BevelStyle::Emboss => "emboss",
                    photocraft_doc::effects::BevelStyle::PillowEmboss => "pillow",
                    photocraft_doc::effects::BevelStyle::StrokeEmboss => "stroke",
                    photocraft_doc::effects::BevelStyle::InnerBevel => "inner",
                }),
            );
            set(
                &mut v,
                "technique",
                json!(match b.technique {
                    photocraft_doc::effects::BevelTechnique::ChiselHard => "chiselHard",
                    photocraft_doc::effects::BevelTechnique::ChiselSoft => "chiselSoft",
                    photocraft_doc::effects::BevelTechnique::Smooth => "smooth",
                }),
            );
            set(&mut v, "depth", json!((b.depth * 100.0).round()));
            set(&mut v, "size", json!(b.size));
            set(&mut v, "soften", json!(b.soften));
            set(&mut v, "angle", json!(if b.use_global_light { light } else { b.angle }));
            set(&mut v, "useGlobalLight", json!(b.use_global_light));
            set(&mut v, "altitude", json!(b.altitude));
            set(&mut v, "direction", json!(if b.up { "up" } else { "down" }));
            set(&mut v, "glossContour", photocraft_engine::layer_style::contour_param(&b.gloss_contour));
            set(&mut v, "glossAntiAlias", json!(b.gloss_anti_alias));
            set(&mut v, "highlightBlend", json!(b.highlight.blend.label()));
            set(&mut v, "highlightColor", json!(hex(&b.highlight_color)));
            set(&mut v, "highlightOpacity", json!((b.highlight.opacity * 100.0).round()));
            set(&mut v, "shadowBlend", json!(b.shadow.blend.label()));
            set(&mut v, "shadowColor", json!(hex(&b.shadow_color)));
            set(&mut v, "shadowOpacity", json!((b.shadow.opacity * 100.0).round()));
            set(&mut v, "contour", json!(b.contour.is_some()));
            if let Some(c) = &b.contour {
                set(&mut v, "contourName", photocraft_engine::layer_style::contour_param(&c.contour));
                set(&mut v, "contourRange", json!((c.range * 100.0).round()));
                set(&mut v, "contourAntiAlias", json!(c.anti_alias));
            }
        }
    }
    v
}

// ------------------------------------------------------------------ the draft's typed style

/// The point a parameter value holds (a Gradient Overlay's `offset`).
fn point(v: &Value) -> Option<[f64; 2]> {
    let a = v.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?])
}

/// A parameter no field table types: by its JSON type, else kept as JSON text.
fn json_value(v: &Value) -> StyleValue {
    match v {
        Value::Bool(b) => StyleValue::Bool(*b),
        Value::Number(n) => StyleValue::Number(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => StyleValue::Text(s.clone()),
        other => StyleValue::Other(other.to_string()),
    }
}

/// The draft's parameters for the command parameters `values` of an effect of `kind`: each typed by
/// the spec's field kind, the rest by their JSON type. `fx` is the effect snapshot, kept as `Other`
/// under `"fx"`.
fn style_params(kind: EffectKind, values: &Value, fx: Option<&Value>) -> StyleParams {
    let spec = EffectSpec::photoshop(kind);
    let mut params = BTreeMap::new();
    for (key, v) in values.as_object().into_iter().flatten() {
        // Gradient metadata belongs to the Gradient value. Pattern bookkeeping is set by the dialog.
        if matches!(key.as_str(), gradient_field::OPACITY_KEY | gradient_field::MIDPOINTS_KEY | PATTERN_OVERLAY_AT_LOAD | RECALLED_PATTERN) {
            continue;
        }
        let typed = match spec.field(key).map(|f| &f.kind) {
            Some(FieldKind::Color) => v.as_str().and_then(color_picker_ui::parse_hex).map(|rgb| StyleValue::Color(Srgba::from_rgb_array(rgb))),
            Some(FieldKind::Contour { .. }) => contour::from_param(v).map(StyleValue::Contour),
            Some(FieldKind::Gradient) => gradient_field::stops_from_json(values).map(StyleValue::Gradient),
            // A gradient stroke's stops (#16766): the Stroke page's Gradient row is the host's, not the base spec's.
            _ if kind == EffectKind::Stroke && key == gradient_field::KEY => gradient_field::stops_from_json(values).map(StyleValue::Gradient),
            _ if key == "offset" => point(v).map(StyleValue::Point),
            _ => None,
        };
        params.insert(key.clone(), typed.unwrap_or_else(|| json_value(v)));
    }
    if let Some(fx) = fx {
        params.insert("fx".into(), StyleValue::Other(fx.to_string()));
    }
    StyleParams(params)
}

/// The command parameters for the draft's `params`, without snapshots or recalled pattern metadata.
fn style_params_json(params: &StyleParams) -> Value {
    let mut o = Map::new();
    for (key, v) in &params.0 {
        let value = match v {
            StyleValue::Number(n) => json!(n),
            StyleValue::Bool(b) => json!(b),
            StyleValue::Text(t) => json!(t),
            StyleValue::Color(c) => json!(color_picker_ui::hex(c.to_rgb_array())),
            StyleValue::Contour(c) => contour::to_param(c),
            StyleValue::Gradient(g) => {
                let (stops, opacity) = gradient_field::stops_to_json(g);
                o.insert(key.clone(), stops);
                o.insert(gradient_field::OPACITY_KEY.into(), opacity);
                o.insert(gradient_field::MIDPOINTS_KEY.into(), gradient_field::midpoints_to_json(g));
                continue;
            }
            StyleValue::Point(p) => json!(p),
            StyleValue::Other(_) if matches!(key.as_str(), "fx" | PATTERN_OVERLAY_AT_LOAD | RECALLED_PATTERN) => continue,
            StyleValue::Other(s) => serde_json::from_str(s).unwrap_or(Value::Null),
            // A value kind the dialog does not know carries nothing the command grammar names.
            _ => continue,
        };
        o.insert(key.clone(), value);
    }
    Value::Object(o)
}

/// Adds each effect's command parameters (`params`, as [`style_params_json`] gives them, and the `fx` snapshot used
/// when applying it) and the Blending Options (`blendingOptions`) to the open Layer Style dialog's entry of `dialogs`, the
/// `ui.inspect` listing: the framework's own listing names the effects but not their values, and an agent reads a
/// gradient's stops or a colour from here and edits them as `p:<id>` / `p:blendingOptions` (`control_fields`).
pub(crate) fn describe_params(app: &PhotocraftApp, dialogs: &mut Value) {
    let Some((id, ..)) = app.layer_style_target else { return };
    let Some(dialog) = app.framework.dialogs.get_by_id::<HostedLayerStyle>(id) else { return };
    let key = id.value().to_string();
    let Some(entry) = dialogs.as_array_mut().and_then(|list| list.iter_mut().find(|d| d["id"] == key.as_str())) else { return };
    if let Some(fields) = entry.get_mut("fields").and_then(Value::as_object_mut) {
        let mut blending = blending_json(&dialog.draft().style.blending, LayerId(0));
        if let Some(o) = blending.as_object_mut() {
            o.remove("layer");
        }
        fields.insert(BLENDING.into(), blending);
    }
    let Some(effects) = entry.pointer_mut("/fields/effects").and_then(Value::as_array_mut) else { return };
    for effect in effects {
        let instance = effect["id"].as_str().and_then(EffectId::from_key).and_then(|id| dialog.draft().style.effect(id));
        if let Some(instance) = instance {
            effect["params"] = style_params_json(&instance.params);
            effect["fx"] = fx_of(&instance.params).unwrap_or(Value::Null);
        }
    }
}

/// The current snapshot for applying the instance, including any re-anchoring from Reset to Default.
fn fx_of(params: &StyleParams) -> Option<Value> {
    match params.get("fx") {
        Some(StyleValue::Other(s)) => serde_json::from_str(s).ok().filter(Value::is_object),
        _ => None,
    }
}

fn effect_params(kind: EffectKind, e: &Effect, light: f32) -> StyleParams {
    style_params(kind, &values_of(e, light), serde_json::to_value(e).ok().as_ref())
}

/// The draft's style for `layer`: one instance per effect (`fxN`, N from 1, in the layer's order),
/// the Blending Options of a `mode` document and the document's global `light` angle.
pub(crate) fn draft_of(layer: &Layer, light: f32, mode: photocraft_color::ColorMode) -> LayerStyle {
    let effects = layer
        .effects
        .items
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let kind = EffectKind::from_key(kind_of(e))?;
            Some(EffectInstance { id: EffectId(i as u32 + 1), kind, on: e.enabled(), params: effect_params(kind, e, light) })
        })
        .collect();
    let mut blending = Blending::default();
    set_blending_fields(&mut blending, layer, mode);
    let mut style = LayerStyle { effects, blending, global_light: light };
    record_loaded_pattern_overlays(&mut style);
    style
}

/// The Channels check boxes of a document mode on the Blending Options page, as the reference application names
/// them (#14858). A Grayscale document shows the "Channels:" label with no check box while its one channel blends;
/// `open` keeps a "Gray" check box for a layer whose channel is excluded, so the user can turn it back on.
pub fn channel_names(mode: photocraft_color::ColorMode) -> Vec<&'static str> {
    use photocraft_color::ColorMode as M;
    match mode {
        M::Rgb | M::Indexed | M::Multichannel => vec!["R", "G", "B"],
        M::Cmyk => vec!["C", "M", "Y", "K"],
        M::Lab => vec!["L", "A", "B"],
        M::Grayscale => Vec::new(),
        _ => vec!["Gray"],
    }
}

/// The colour both Blend If bars ramp to from black, per entry of a `mode` document's Blend If list in order (#14860):
/// an RGB document's Gray, Red, Green and Blue ramp to white and pure red, green and blue. Other modes give none, so
/// every entry keeps the black to white ramp (their ramp colours are not measured).
fn blend_if_ramp_ends(mode: photocraft_color::ColorMode) -> Vec<Srgba> {
    match mode {
        photocraft_color::ColorMode::Rgb => {
            vec![Srgba::WHITE, Srgba::rgb(1.0, 0.0, 0.0), Srgba::rgb(0.0, 1.0, 0.0), Srgba::rgb(0.0, 0.0, 1.0)]
        }
        _ => Vec::new(),
    }
}

/// The number of colour channels the Blending Options of a `mode` document cover: one per Channels flag, and the
/// Blend If entries after Gray.
fn blending_channels(mode: photocraft_color::ColorMode) -> usize {
    match mode {
        photocraft_color::ColorMode::Grayscale => 1,
        _ => channel_names(mode).len(),
    }
}

/// The Blend If list of a `mode` document, in the reference application's order and words (#14858): each entry's
/// value is its range index in the command's form ([`set_blending_fields`]). Lab lists no Gray: the layer's Gray
/// range stays in the style as it was. `None` for the modes the reference was not measured in (Indexed, Bitmap,
/// Multichannel, Duotone), which keep the names the channel names give.
fn blend_if_entries(mode: photocraft_color::ColorMode) -> Option<Vec<Entry<usize>>> {
    use photocraft_color::ColorMode as M;
    let names: Vec<String> = match mode {
        M::Rgb => [tl!("Gray"), tl!("Red"), tl!("Green"), tl!("Blue")].map(String::from).into(),
        M::Cmyk => [tl!("Gray"), tl!("Cyan"), tl!("Magenta"), tl!("Yellow"), tl!("Black")].map(String::from).into(),
        M::Lab => return Some(vec![Entry::new(1, tl!("Lightness").to_string()), Entry::new(2, "a".to_string()), Entry::new(3, "b".to_string())]),
        M::Grayscale => return Some(vec![Entry::new(1, tl!("Gray").to_string())]),
        _ => return None,
    };
    Some(names.into_iter().enumerate().map(|(channel, name)| Entry::new(channel, name)).collect())
}

/// Reads `layer`'s Blending Options of a `mode` document into `b`.
pub(crate) fn set_blending_fields(b: &mut Blending, layer: &Layer, mode: photocraft_color::ColorMode) {
    let n = blending_channels(mode);
    let a = &layer.advanced;
    // Blend If entries in the command's form: index 0 is Gray for colour documents; a one-channel
    // document's Gray is its channel's own entry (index 1).
    let first = if n == 1 { 1 } else { 0 };
    b.blend = layer.blend.label().to_string();
    b.opacity = (layer.opacity * 100.0).round();
    b.fill_opacity = (layer.fill_opacity * 100.0).round();
    b.channels = (0..n).map(|i| layer.excluded_channels & (1 << i) == 0).collect();
    b.knockout = match a.knockout.name() {
        "shallow" => Knockout::Shallow,
        "deep" => Knockout::Deep,
        _ => Knockout::None,
    };
    b.blend_interior_effects_as_group = a.blend_interior;
    b.blend_clipped_layers_as_group = a.blend_clipped;
    b.transparency_shapes_layer = a.transparency_shapes;
    b.layer_mask_hides_effects = a.layer_mask_hides_effects;
    b.vector_mask_hides_effects = a.vector_mask_hides_effects;
    b.blend_if = (first..=n)
        .map(|i| {
            let [this, under] = layer.blend_if.get(i);
            // Each pair is already ordered within itself; the black pair may run past the white
            // pair (#23998), so the dialog shows the stored values as they are.
            BlendIf { channel: i, this_layer: BlendIfRange(this.to_bytes()), underlying: BlendIfRange(under.to_bytes()) }
        })
        .collect();
}

/// The parameters of `layer.layerStyle.blendingOptions` for `b`.
fn blending_json(b: &Blending, layer: LayerId) -> Value {
    json!({
        "layer": layer.0,
        "blend": b.blend,
        "opacity": b.opacity,
        "fillOpacity": b.fill_opacity,
        "channels": b.channels,
        "knockout": match b.knockout {
            Knockout::None => "none",
            Knockout::Shallow => "shallow",
            Knockout::Deep => "deep",
        },
        "blendInteriorEffectsAsGroup": b.blend_interior_effects_as_group,
        "blendClippedLayersAsGroup": b.blend_clipped_layers_as_group,
        "transparencyShapesLayer": b.transparency_shapes_layer,
        "layerMaskHidesEffects": b.layer_mask_hides_effects,
        "vectorMaskHidesEffects": b.vector_mask_hides_effects,
        "blendIf": b.blend_if.iter().map(|e| json!({"channel": e.channel, "thisLayer": e.this_layer.0, "underlying": e.underlying.0})).collect::<Vec<_>>(),
    })
}

// ------------------------------------------------------------------ opening

/// Why [`open`] opened nothing, for a caller that reports it: a question waits for its answer, the
/// live-shape one or one a transform box waits for (#16902), else there is no active layer.
pub(crate) fn refusal(app: &PhotocraftApp) -> String {
    if super::alerts::prompt_open(app) { tl!("Answer the open question first.").into() } else { "no active layer".into() }
}

/// Opens the Layer Style dialog on the active layer; `select` is a `KINDS` key, `STYLES_PAGE` or
/// `BLENDING`. `None` when there is no active layer, when a Free Transform box refuses to apply, or
/// while the live-shape question is open ([`refusal`]).
pub fn open(app: &mut PhotocraftApp, select: Option<&str>) -> Option<DialogId> {
    // An open Free Transform box is applied first, as in Photoshop (#4821): the canvas shows the
    // box's preview while it is open, so the dialog's preview would not show until Enter.
    if app.ui.transform.is_some() {
        crate::transform_tool::commit(app);
        if app.ui.transform.is_some() && crate::transform_tool::committing(app).is_none() {
            return None; // refused: the box stays open, with the reason in the status bar
        }
    }
    if super::live_shape_prompt::open_question(app).is_some() {
        return None; // the live-shape question, which that commit may have asked, is answered first (#16902)
    }
    let idx = app.session.active_index()?;
    let st = app.session.active()?;
    let layer_id = st.active_layer?;
    let layer = st.doc.layer(layer_id)?.clone();
    let (light, mode, doc) = (st.doc.global_light.angle, st.doc.mode, st.doc.id);
    let keys = blend_keys();
    let specs = dialog_specs(app, light);
    let mut draft = LayerStyleDraft::new(draft_of(&layer, light, mode));
    let loaded = loaded_instances(&draft.style);
    app.layer_style_pattern_edits = PatternOverlayEdits::new(&draft.style);
    match select {
        None => {
            if let Some(first) = draft.style.effects.first() {
                draft.page = LayerStylePage::Effect(first.id);
            }
        }
        Some(STYLES_PAGE) => draft.page = LayerStylePage::Styles,
        Some(BLENDING) => draft.page = LayerStylePage::Blending,
        Some(key) => {
            if let Some(kind) = EffectKind::from_key(key) {
                match specs.iter().find(|s| s.kind == kind) {
                    Some(spec) if draft.style.instances(kind).next().is_none() => {
                        draft.add_instance(kind, &spec.defaults);
                    }
                    _ => draft.open_on(kind),
                }
            }
        }
    }
    app.opened_on_satin = matches!(draft.page, LayerStylePage::Effect(id) if draft.style.effect(id).is_some_and(|effect| effect.kind == EffectKind::Satin));
    // A Grayscale page shows no check box while its one channel blends; a layer whose channel a script or a file
    // excluded keeps its "Gray" check box, so the user can turn it back on.
    let channels = if mode == photocraft_color::ColorMode::Grayscale && layer.excluded_channels & 1 != 0 {
        vec!["Gray".to_string()]
    } else {
        channel_names(mode).into_iter().map(String::from).collect()
    };
    let blend_if = blend_if_entries(mode);
    if mode == photocraft_color::ColorMode::Lab {
        // The Lab list has no Gray and opens on Lightness, the style's entry after Gray.
        draft.blend_if_channel = draft.style.blending.blend_if.iter().position(|entry| entry.channel == 1).unwrap_or_default();
    }
    let ctx = app.ctx().clone();
    let mut hosted = HostedLayerStyle::new(tl!("Layer Style").to_string(), draft, channels);
    if let Some(entries) = blend_if {
        hosted = hosted.blend_if_entries(entries);
    }
    // The Name field above the effect list holds the layer's name; OK renames the layer to its text (#14852).
    let hosted = hosted
        .name(layer.name.clone())
        .specs(specs)
        .blend_keys(keys)
        .blend_modes(blend_modes(&layer))
        .blending_options_modes(blending_options_modes(&layer))
        .blend_if_ramp_ends(blend_if_ramp_ends(mode))
        .patterns(PresetSource::new(pattern_presets(app, &ctx), PresetFns::new(pattern_rows)))
        .pattern_picker(pattern_field::settings(&ctx))
        .group_titles(pattern_field::group_titles())
        .user_contours(contour::user_contours(app))
        .sampler(contour::sampler)
        .style_presets(style_presets(app))
        .gradient_groups(gradient_presets(app))
        .gradient_dialog(true)
        .preview_thumb(preview_thumb(app))
        .canvas(crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id());
    let id = app.framework.dialogs.open(hosted);
    app.layer_style_target = Some((id, doc, layer_id));
    // The folders the popup shows, kept for the asks it makes.
    gradient_field::follow_library(app);
    app.layer_style_loaded = loaded;
    app.layer_style_opened_name = layer.name.clone();
    Some(id)
}

/// The effect pages the dialog opens with at the document's `light` angle: [`specs`], the last committed values of
/// the kinds that start from them ([`start_from_last_committed`]) and this session's Outer Glow (#14945) and Bevel & Emboss (#25681).
fn dialog_specs(app: &PhotocraftApp, light: f32) -> Vec<EffectSpec> {
    let mut user: Map<String, Value> = app.session.presets().layer_defaults.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    if let Some(last) = app.session.presets().last_satin.as_ref() {
        user.insert("satin".into(), last.clone());
    }
    let mut specs = specs(&blend_keys(), &user, light);
    if let Some(spec) = specs.iter_mut().find(|spec| spec.kind == EffectKind::PatternOverlay) {
        let values = restore_pattern(&app.session, style_params_json(&spec.defaults));
        spec.defaults = style_params(spec.kind, &values, None).over(&spec.defaults);
    }
    start_from_last_committed(app, &mut specs, light);
    new_gradient_overlay_method(&mut specs);
    if let Some(spec) = specs.iter_mut().find(|spec| spec.kind == EffectKind::OuterGlow)
        && let Some(values) = run_value::<Option<Value>>(app.ctx(), &OUTER_GLOW_SESSION)
    {
        spec.defaults = style_params(spec.kind, &values, None).over(&spec.defaults);
    }
    if let Some(spec) = specs.iter_mut().find(|spec| spec.kind == EffectKind::BevelEmboss)
        && let Some(mut values) = run_value::<Option<Value>>(app.ctx(), &BEVEL_SESSION)
    {
        if values.get("useGlobalLight").and_then(Value::as_bool) == Some(true) {
            values["angle"] = json!(light);
        }
        spec.defaults = style_params(spec.kind, &values, None).over(&spec.defaults);
    }
    specs
}

/// Double-click on an effect row of the Layers panel: open Layer Style for that row's layer. A
/// row of another layer selects it first, as its right-click menu does (Photoshop does the same).
pub fn open_for_layer(app: &mut PhotocraftApp, layer: LayerId, select: Option<&str>) -> Option<DialogId> {
    let active = app.session.active().is_some_and(|s| s.active_layer == Some(layer));
    if !active {
        app.run("layer.select", json!({"layer": layer.0})).ok()?;
    }
    open(app, select)
}

/// The layer the open Layer Style dialog edits; `None` when it is closed or another document is active.
pub(crate) fn open_layer(app: &PhotocraftApp) -> Option<LayerId> {
    let (id, doc, layer) = app.layer_style_target?;
    app.framework.dialogs.get_by_id::<HostedLayerStyle>(id)?;
    (app.session.active()?.doc.id == doc).then_some(layer)
}

/// The option-bar hint while the active Layer Style page takes over canvas drags.
pub(crate) fn canvas_drag_hint(app: &PhotocraftApp) -> Option<&'static str> {
    let tool = app.ui.tool;
    if app.ui.transform.is_some() || !matches!(tool, Tool::Hand | Tool::Move) {
        return None;
    }
    let (id, doc, layer) = app.layer_style_target?;
    let dialogs = &app.framework.dialogs;
    if app.session.active()?.doc.id != doc || dialogs.stack().top() != Some(id) {
        return None;
    }
    match dialogs.get_by_id::<HostedLayerStyle>(id)?.draft().selected_kind()? {
        EffectKind::GradientOverlay if tool == Tool::Hand && gradient_layer_bounds(&app.session, layer).is_some() => {
            Some(tl!("Click and drag to reposition the gradient."))
        }
        EffectKind::DropShadow => Some(tl!("Click and drag to reposition the effect.")),
        // Measured under the Hand tool only (#14966); the Move tool keeps its own bar.
        EffectKind::PatternOverlay if tool == Tool::Hand => Some(tl!("Click and drag to reposition the pattern.")),
        _ => None,
    }
}

/// The edit order of enabled Pattern Overlays in the open dialog.
#[derive(Default)]
pub(crate) struct PatternOverlayEdits {
    overlays: HashMap<EffectId, (StyleParams, u64)>,
    edit_order: u64,
}

fn enabled_pattern_overlay_drafts(style: &LayerStyle) -> impl Iterator<Item = &EffectInstance> {
    style.effects.iter().filter(|effect| effect.on && effect.kind == EffectKind::PatternOverlay)
}

impl PatternOverlayEdits {
    fn new(style: &LayerStyle) -> Self {
        Self { overlays: enabled_pattern_overlay_drafts(style).map(|effect| (effect.id, (effect.params.clone(), 0))).collect(), edit_order: 0 }
    }

    fn observe(&mut self, style: &LayerStyle) {
        let enabled: HashSet<_> = enabled_pattern_overlay_drafts(style).map(|effect| effect.id).collect();
        self.overlays.retain(|id, _| enabled.contains(id));
        // An atomic preset can change several overlays in one pass. Use their draft order.
        for effect in enabled_pattern_overlay_drafts(style) {
            if self.overlays.get(&effect.id).is_some_and(|(params, _)| params == &effect.params) {
                continue;
            }
            self.edit_order = self.edit_order.saturating_add(1);
            self.overlays.insert(effect.id, (effect.params.clone(), self.edit_order));
        }
    }

    fn order_of(&self, id: EffectId) -> Option<u64> {
        self.overlays.get(&id).map(|(_, order)| *order).filter(|order| *order != 0)
    }
}

/// The page's value for a stored pattern: the one with `id`, else the one with `name` (an empty key finds none), in this
/// document or the library. A missing pattern falls back to the first library pattern.
fn stored_pattern(session: &Session, id: &str, name: &str) -> String {
    use photocraft_doc::pattern::find;
    let in_document = session.active().and_then(|st| find(&st.doc.patterns, id, name));
    let found = in_document.or_else(|| find(&session.patterns.items, id, name)).or(session.patterns.items.first());
    found.map(|pattern| if pattern.id.is_empty() { &pattern.name } else { &pattern.id }).cloned().unwrap_or_default()
}

/// Resolves the pattern of a stored default, which holds an id or a name as the commands take it.
fn restore_pattern(session: &Session, mut params: Value) -> Value {
    if let Some(key) = params["pattern"].as_str().filter(|key| !key.is_empty()) {
        params["pattern"] = json!(stored_pattern(session, key, key));
    }
    params
}

/// The key a remembered Pattern Overlay's pattern goes under when it has no id. `pattern` then holds ids only: a deleted
/// pattern's id must not find another pattern that has it for a name (#15745 review).
const PATTERN_NAME: &str = "patternName";
/// Draft-only identity, alongside the display key in `pattern`.
const RECALLED_PATTERN: &str = "recalledPattern";

fn recalled_pattern_choice(params: &StyleParams) -> Option<Value> {
    let Some(StyleValue::Other(identity)) = params.get(RECALLED_PATTERN) else { return None };
    let Some(StyleValue::Text(shown)) = params.get("pattern") else { return None };
    let mut identity: Value = serde_json::from_str(identity).ok()?;
    (identity["shown"].as_str() == Some(shown.as_str())).then(|| identity["pattern"].take())
}

/// Drops the recalled identity of each instance whose Pattern field no longer shows what the recall showed, unless
/// `keep_recalled` is set: choosing the shown pattern again is then a choice of the remembered one, by its typed id or
/// name, which a plain key would not keep apart from another pattern's name. Only a remembered pattern that was found
/// keeps an identity ([`recall_pattern`]); the fallback shown for a missing one is a plain key, so a pattern imported
/// since never takes its place. Commands that set a field name a plain key, so they drop it (`keep_recalled` unset).
fn drop_changed_recalled_patterns(style: &mut LayerStyle, keep_recalled: bool) {
    for effect in &mut style.effects {
        drop_changed_recalled_pattern(&mut effect.params, keep_recalled);
    }
}

/// [`drop_changed_recalled_patterns`] for one instance's `params`.
fn drop_changed_recalled_pattern(params: &mut StyleParams, keep_recalled: bool) {
    if !keep_recalled && recalled_pattern_choice(params).is_none() {
        params.0.remove(RECALLED_PATTERN);
    }
}

/// Puts the first library pattern in place of a recalled pattern that has gone from the document and the library since
/// the dialog opened, as opening without it shows: the engine refuses an identity that finds nothing.
fn replace_lost_recalled_patterns(session: &Session, style: &mut LayerStyle) {
    for effect in &mut style.effects {
        let Some(identity) = recalled_pattern_choice(&effect.params) else { continue };
        let key = |field| identity[field].as_str().unwrap_or_default();
        if photocraft_engine::pattern_cmds::recalled_overlay_pattern(session, key("id"), key("name")).is_some() {
            continue;
        }
        effect.params.0.remove(RECALLED_PATTERN);
        effect.params.0.insert("pattern".into(), StyleValue::Text(stored_pattern(session, "", "")));
    }
}

/// The values an applied Pattern Overlay leaves for new ones ([`recall_pattern`] reads its pattern back).
fn remembered_pattern_overlay(effect: &Effect, light: f32) -> Value {
    let mut values = values_of(effect, light);
    if let Effect::PatternOverlay { name, id, .. } = effect
        && id.is_empty()
        && let Some(o) = values.as_object_mut()
    {
        o.remove("pattern");
        o.insert(PATTERN_NAME.into(), json!(name));
    }
    values
}

/// Resolves the pattern of remembered values. The page shows the remembered pattern, or the first library pattern when
/// it is in neither the document nor the library. Only a remembered pattern that was found keeps its identity for
/// preview and OK; the fallback goes on as the plain key shown, so it is never taken for the remembered pattern.
fn recall_pattern(session: &Session, last: &mut Value) -> Option<Value> {
    let last = last.as_object_mut()?;
    let mut take_key = |key| last.remove(key).and_then(|value| value.as_str().map(str::to_owned)).unwrap_or_default();
    let (id, name) = (take_key("pattern"), take_key(PATTERN_NAME));
    if id.is_empty() && name.is_empty() {
        return None;
    }
    let found = photocraft_engine::pattern_cmds::recalled_overlay_pattern(session, &id, &name).map(|(pattern, _)| pattern);
    let shown = found.or_else(|| session.patterns.items.first()).map_or("", |p| if p.id.is_empty() { p.name.as_str() } else { p.id.as_str() });
    let identity = found.map(|_| if id.is_empty() { json!({"name": name}) } else { json!({"id": id}) });
    last.insert("pattern".into(), json!(shown));
    identity.map(|identity| json!({"shown": shown, "pattern": identity}))
}

/// Effects whose new instances start from the last successful OK. Drop Shadow, Gradient Overlay,
/// Inner Glow, Color Overlay, Inner Shadow (#14932) and Pattern Overlay (#14972) use saved memory;
/// Stroke (#25702) remembers only this app session.
const STARTS_FROM_LAST: &[EffectKind] = &[
    EffectKind::DropShadow,
    EffectKind::GradientOverlay,
    EffectKind::InnerGlow,
    EffectKind::ColorOverlay,
    EffectKind::InnerShadow,
    EffectKind::Stroke,
    EffectKind::PatternOverlay,
];

/// The memory key for an effect's last committed values.
fn last_committed_key(kind: EffectKind) -> craft::ui::runtime::memory::SaveKey {
    craft::ui::runtime::memory::SaveKey::named(format!("photocraft.layerStyle.lastCommitted.{}", kind.key()))
}

/// Stroke's starting values are session-only. The other kinds retain their existing saved memory.
fn last_committed_values(app: &PhotocraftApp, kind: EffectKind) -> Option<Value> {
    let key = last_committed_key(kind);
    if kind == EffectKind::Stroke { run_value(app.ctx(), &key) } else { craft::ui::runtime::memory::saved_value(app.ctx(), &key) }
}

fn set_last_committed_values(app: &PhotocraftApp, kind: EffectKind, values: Option<Value>) {
    let key = last_committed_key(kind);
    if kind == EffectKind::Stroke {
        set_run_value(app.ctx(), &key, values);
    } else {
        craft::ui::runtime::memory::set_saved_value(app.ctx(), &key, values);
    }
}

/// A new instance of the [`STARTS_FROM_LAST`] kinds starts from the last committed values over the usual defaults; an
/// effect lit by the shared light keeps the document's light angle. Reset to Default still writes the Make Default (or
/// factory) values, which it reads from the engine. A kept snapshot (`fx`, see [`keep_last_committed`]) goes with the
/// new instance as a loaded effect's does; one that does not read as an effect is dropped.
fn start_from_last_committed(app: &PhotocraftApp, specs: &mut [EffectSpec], light: f32) {
    for spec in specs.iter_mut().filter(|s| STARTS_FROM_LAST.contains(&s.kind)) {
        let Some(mut last) = last_committed_values(app, spec.kind) else { continue };
        let recalled_pattern = (spec.kind == EffectKind::PatternOverlay).then(|| recall_pattern(&app.session, &mut last)).flatten();
        let fx = last.as_object_mut().and_then(|o| o.remove("fx")).and_then(|fx| serde_json::from_str::<Value>(fx.as_str()?).ok());
        let fx = fx.filter(|fx| serde_json::from_value::<Effect>(fx.clone()).is_ok());
        let mut values = style_params_json(&spec.defaults);
        if let (Some(o), Some(l)) = (values.as_object_mut(), last.as_object()) {
            // Values remembered before midpoints were kept (#14911) hold stops without them: those stops start
            // halfway, not with the default gradient's midpoints.
            if l.contains_key(gradient_field::KEY) && !l.contains_key(gradient_field::MIDPOINTS_KEY) {
                o.remove(gradient_field::MIDPOINTS_KEY);
            }
            o.extend(l.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        if values.get("useGlobalLight").and_then(Value::as_bool) == Some(true) {
            values["angle"] = json!(light);
        }
        spec.defaults = style_params(spec.kind, &values, fx.as_ref()).over(&spec.defaults);
        if let Some(identity) = recalled_pattern {
            spec.defaults.0.insert(RECALLED_PATTERN.into(), StyleValue::Other(identity.to_string()));
        }
    }
}

/// A new Gradient Overlay made from a recalled baked curve has an editable method (#25579).
/// Classic at zero Smoothness keeps straight stops. A recalled snapshot for a large imported
/// stop list needs its own source record too, so confirming a new instance keeps all its stops.
/// The layer's existing effects are read separately by `draft_of` and keep their original curve.
fn new_gradient_overlay_method(specs: &mut [EffectSpec]) {
    let Some(spec) = specs.iter_mut().find(|s| s.kind == EffectKind::GradientOverlay) else { return };
    let params = &mut spec.defaults;
    if !matches!(params.get("method"), Some(StyleValue::Text(method)) if method == "custom") {
        return;
    }
    params.0.insert("method".into(), StyleValue::Text("classic".into()));
    params.0.insert("smoothness".into(), StyleValue::Number(0.0));
    if let Some(mut fx) = fx_of(params).and_then(|fx| serde_json::from_value::<Effect>(fx).ok())
        && let Effect::GradientOverlay { gradient, interpolation, .. } = &mut fx
        && interpolation.is_none()
    {
        let source = photocraft_doc::effects::GradientInterpolation::new("classic", 0.0, gradient.stops.clone());
        gradient.stops = photocraft_io::gradient_bake::bake_interpolation(&source);
        *interpolation = Some(source);
        if let Ok(snapshot) = serde_json::to_string(&fx) {
            params.0.insert("fx".into(), StyleValue::Other(snapshot));
        }
    }
}

/// The loaded instances of other effect kinds, each with its snapshot (`fx`). A new instance started from the last OK
/// may carry that OK's snapshot too, so the snapshot alone does not identify a loaded instance (#16354 review).
/// Pattern Overlay keeps its original snapshot with the instance itself ([`record_loaded_pattern_overlays`]).
fn loaded_instances(style: &LayerStyle) -> Vec<(EffectId, String)> {
    style
        .effects
        .iter()
        .filter(|e| e.kind != EffectKind::PatternOverlay)
        .filter_map(|e| match e.params.get("fx") {
            Some(StyleValue::Other(fx)) => Some((e.id, fx.clone())),
            _ => None,
        })
        .collect()
}

/// Whether instance `e` was added or changed in the dialog: it is not one of the `loaded` instances (with the snapshot
/// it was loaded with), or its values or on state differ from that snapshot's. A loaded effect confirmed as it was
/// (made by a script, a preset or a file) is not a value the user set on the page (#14899).
fn edited_in_dialog(e: &EffectInstance, light: f32, loaded: &[(EffectId, String)]) -> bool {
    let is_loaded = matches!(e.params.get("fx"), Some(StyleValue::Other(fx)) if loaded.iter().any(|(id, at_load)| *id == e.id && at_load == fx));
    if !is_loaded {
        return true;
    }
    let Some(loaded) = fx_of(&e.params).and_then(|fx| serde_json::from_value::<Effect>(fx).ok()) else { return true };
    // The own angle kept while Use Global Light is on is the dialog's: the applied effect does not store it, so a
    // reset that writes it is no edit (#15895 review).
    let mut params = e.params.clone();
    params.0.remove(LOCAL_ANGLE);
    loaded.enabled() != e.on || style_params_json(&effect_params(e.kind, &loaded, light)) != style_params_json(&params)
}

/// Pattern Overlay keeps its loaded snapshot with its draft instance. The instance id distinguishes a copy
/// from its source, and the dialog's Reset restores the record along with the opening draft.
const PATTERN_OVERLAY_AT_LOAD: &str = "patternOverlayAtLoad";

fn record_loaded_pattern_overlays(style: &mut LayerStyle) {
    for effect in style.effects.iter_mut().filter(|e| e.kind == EffectKind::PatternOverlay) {
        if let Some(StyleValue::Other(fx)) = effect.params.get("fx") {
            let loaded = format!("{}:{fx}", effect.id.0);
            effect.params.0.insert(PATTERN_OVERLAY_AT_LOAD.into(), StyleValue::Other(loaded));
        }
    }
}

fn pattern_overlay_at_load(draft: &EffectInstance) -> Option<Effect> {
    let Some(StyleValue::Other(loaded)) = draft.params.get(PATTERN_OVERLAY_AT_LOAD) else { return None };
    let (id, fx) = loaded.split_once(':')?;
    if id.parse::<u32>().ok()? != draft.id.0 {
        return None;
    }
    serde_json::from_str(fx).ok()
}

/// Compares the applied Pattern Overlay with what OK makes of the effect it was loaded as. Reset to Default can
/// re-anchor the current snapshot, and OK fills in the id of a pattern the loaded effect only names.
fn pattern_overlay_edited(session: &Session, draft: &EffectInstance, applied: &Effect, light: f32) -> bool {
    let Some(at_load) = pattern_overlay_at_load(draft) else { return true };
    let unedited = photocraft_engine::pattern_cmds::resolve_effect(session, at_load.clone()).map_or(at_load, |(effect, _)| effect);
    unedited.enabled() != applied.enabled() || values_of(&unedited, light) != values_of(applied, light)
}

/// After an OK: keeps the values of the committed style's last enabled instance of each [`STARTS_FROM_LAST`] kind that
/// was added or changed in the dialog (`loaded`: see [`loaded_instances`]); a kind with no such instance keeps what it
/// had. Pattern Overlay uses dialog edit order and compares applied values to its own loaded snapshot.
fn keep_last_committed(app: &PhotocraftApp, layer: LayerId, style: &LayerStyle, loaded: &[(EffectId, String)]) {
    for kind in STARTS_FROM_LAST {
        if *kind == EffectKind::PatternOverlay {
            // Within a kind the engine preserves draft order. Keep the resolved pattern and
            // the applied phase after Link with Layer, in edit order rather than list order.
            let Some(layer) = app.session.active().and_then(|st| st.doc.layer(layer)) else { continue };
            let drafts = style.effects.iter().filter(|e| e.kind == *kind);
            let applied = layer.effects.items.iter().filter(|e| matches!(e, Effect::PatternOverlay { .. }));
            let latest = drafts
                .zip(applied)
                .filter_map(|(draft, effect)| {
                    let order = app.layer_style_pattern_edits.order_of(draft.id)?;
                    (effect.enabled() && pattern_overlay_edited(&app.session, draft, effect, style.global_light)).then_some((order, effect))
                })
                .max_by_key(|(order, _)| *order);
            if let Some((_, effect)) = latest {
                set_last_committed_values(app, *kind, Some(remembered_pattern_overlay(effect, style.global_light)));
            }
            continue;
        }
        let Some(e) = style.effects.iter().rev().find(|e| e.kind == *kind && e.on && edited_in_dialog(e, style.global_light, loaded)) else { continue };
        let mut values = style_params_json(&e.params);
        if let Some(o) = values.as_object_mut() {
            // A loaded gradient can hold more stops than a command takes, or a single colour stop (a file has no
            // limits). Too many stops are kept with the loaded effect's snapshot (`fx`): a new instance started with
            // them carries it, and while its stops are unchanged the engine takes them from the snapshot (#16354
            // review). A single colour stop is not kept: the next instance starts with the default gradient and the
            // rest of this OK. Fewer than two transparency stops read as none on the page, so only too many count.
            let max = photocraft_engine::layer_style::MAX_STOPS;
            let count = |key: &str| o.get(key).and_then(Value::as_array).map(Vec::len);
            let too_many = count(gradient_field::KEY).is_some_and(|n| n > max) || count(gradient_field::OPACITY_KEY).is_some_and(|n| n > max);
            let too_few = count(gradient_field::KEY).is_some_and(|n| n < 2);
            match fx_of(&e.params) {
                Some(fx) if too_many && !too_few => {
                    o.insert("fx".into(), Value::String(fx.to_string()));
                }
                _ if too_many || too_few => {
                    o.remove(gradient_field::KEY);
                    o.remove(gradient_field::OPACITY_KEY);
                    o.remove(gradient_field::MIDPOINTS_KEY);
                }
                _ => {}
            }
        }
        set_last_committed_values(app, *kind, Some(values));
    }
}

/// The starting values of a new Outer Glow live only in this app session (#14945).
const OUTER_GLOW_SESSION: SaveKey = SaveKey::new("photocraft.layerStyle.outerGlow.session");

/// The starting values of a new Bevel & Emboss live only in this app session, as the Outer Glow's do (#25681).
const BEVEL_SESSION: SaveKey = SaveKey::new("photocraft.layerStyle.bevelEmboss.session");

/// Remember the last enabled glow added or edited by this confirmation, in the units shown by
/// the page. The original snapshot distinguishes an edit from an unchanged layer effect.
fn keep_outer_glow(app: &PhotocraftApp, layer: LayerId, style: &LayerStyle) {
    keep_session_values(app, layer, style, EffectKind::OuterGlow, &OUTER_GLOW_SESSION);
}

/// The same for the last enabled Bevel & Emboss added or edited by this confirmation.
fn keep_bevel_emboss(app: &PhotocraftApp, layer: LayerId, style: &LayerStyle) {
    keep_session_values(app, layer, style, EffectKind::BevelEmboss, &BEVEL_SESSION);
}

fn keep_session_values(app: &PhotocraftApp, layer: LayerId, style: &LayerStyle, kind: EffectKind, key: &SaveKey) {
    let Some(layer) = app.session.active().and_then(|state| state.doc.layer(layer)) else { return };
    let light = style.global_light;
    let changed_values = |(draft, applied): (&EffectInstance, &Effect)| {
        if !applied.enabled() {
            return None;
        }
        let values = values_of(applied, light);
        let original = fx_of(&draft.params).and_then(|fx| serde_json::from_value::<Effect>(fx).ok());
        original.is_none_or(|original| !original.enabled() || values_of(&original, light) != values).then_some(values)
    };
    // Canonical sorting changes the order between kinds but preserves it within each kind.
    let last = style
        .effects
        .iter()
        .filter(|draft| draft.kind == kind)
        .zip(layer.effects.items.iter().filter(|applied| EffectKind::from_key(kind_of(applied)) == Some(kind)))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .find_map(changed_values);
    if let Some(values) = last {
        set_run_value(app.ctx(), key, Some(values));
    }
}

/// The Drop Shadow page's longest Distance, in px (#14893).
const DROP_SHADOW_MAX_DISTANCE: f64 = 30_000.0;

/// The effect pages with the user's defaults (Make Default) over the factory ones.
/// Outer Glow starts at factory values after a restart; Reset still uses the saved default.
fn specs(keys: &HashMap<String, String>, user: &Map<String, Value>, light: f32) -> Vec<EffectSpec> {
    KINDS
        .iter()
        .filter_map(|(key, _)| {
            let kind = EffectKind::from_key(key)?;
            let mut spec = EffectSpec::photoshop(kind).with_blend_keys(keys);
            if kind == EffectKind::OuterGlow {
                // #14944: the reference application puts the Outer Glow's Noise right under Opacity.
                // The hosted page draws the spec's rows in order, so the host moves the row. The
                // framework's Inner Glow spec has Noise there already, inside its Structure group
                // row (#16723), so the host leaves that page's rows as they are.
                if let Some(noise) = spec.fields.iter().position(|f| f.key == "noise") {
                    let field = spec.fields.remove(noise);
                    let after = spec.fields.iter().position(|f| f.key == "opacity").unwrap_or(0);
                    spec.fields.insert(after + 1, field);
                }
            }
            if kind == EffectKind::DropShadow
                && let Some(distance) = spec.fields.iter_mut().find(|f| f.key == "distance")
                && let FieldKind::Slider { max, .. } = &mut distance.kind
            {
                // #14893: the Drop Shadow's Distance goes up to 30000 px, as the command's range does.
                *max = DROP_SHADOW_MAX_DISTANCE;
            }
            if matches!(kind, EffectKind::OuterGlow | EffectKind::InnerGlow) {
                // #14949, #14925: Jitter closes the Quality group, below Range, 0..100 %.
                let jitter = EffectField {
                    key: "jitter".into(),
                    label: tl!("Jitter").to_string().into(),
                    kind: FieldKind::Slider { min: 0.0, max: 100.0, unit: FieldUnit::Percent },
                };
                let after = spec.fields.iter().position(|f| f.key == "range").map_or(spec.fields.len(), |i| i + 1);
                spec.fields.insert(after, jitter);
            }
            if kind == EffectKind::Satin {
                // #14987: the reference application's Satin Distance runs 1..250 px; a typed 0 becomes 1.
                if let Some(FieldKind::Slider { min, .. }) = spec.fields.iter_mut().find(|f| f.key == "distance").map(|f| &mut f.kind) {
                    *min = 1.0;
                }
            }
            if kind == EffectKind::Stroke {
                // #16766, #21742: Fill Type, then the rows of every type, each shown only while Fill Type holds it.
                spec = stroke_fill::configure(spec);
            }
            if kind == EffectKind::GradientOverlay {
                // #14901: the reference application's Dither check sits by Blend Mode; the hosted
                // page draws one row per field, so it is the row right after it.
                let after = spec.fields.iter().position(|f| f.key == "blend").map_or(0, |at| at + 1);
                spec.fields.insert(after, EffectField { key: "dither".into(), label: tl!("Dither").to_string().into(), kind: FieldKind::Check });
            }
            let saved = if kind == EffectKind::OuterGlow { None } else { user.get(*key) };
            spec.defaults = style_params(kind, &fresh_params(key, light, saved), None).over(&spec.defaults);
            Some(spec)
        })
        .collect()
}

/// The blend modes of the effect pages' selects: the Layers panel's list without Pass Through, so
/// the layer modes plus the layer's own Paint.NET mode when it has one (an imported .pdn).
fn blend_modes(layer: &Layer) -> Vec<Entry<String>> {
    mode_entries(false, layer)
}

/// The Blending Options page's Blend Mode list: the Layers panel's modes, so a group offers Pass
/// Through first, with a separator between it and Normal (#14853).
fn blending_options_modes(layer: &Layer) -> Vec<Entry<String>> {
    mode_entries(layer.is_group(), layer)
}

fn mode_entries(group: bool, layer: &Layer) -> Vec<Entry<String>> {
    use photocraft_color::BlendMode;
    let modes: Vec<_> = crate::panels::blend_options(group, layer.blend)
        .into_iter()
        .map(|(mode, label)| crate::panels::blend_entry(label.to_string(), mode))
        .map(|entry| if group && entry.key == BlendMode::Normal.label() { entry.heads_group() } else { entry })
        .collect();
    blend_entries(&modes, |mode| Label::from(tl!(mode.key.as_str()).to_string()))
}

/// English blend-mode name to the app's key: PhotoCraft keys modes by their label.
fn blend_keys() -> HashMap<String, String> {
    photocraft_color::BlendMode::LAYER_MODES.into_iter().map(|m| (m.label().to_string(), m.label().to_string())).collect()
}

/// The patterns the Pattern field offers (the document's, then the library's, deduplicated by id), as the session
/// holds them: a reference, so the same pattern names both its row and its swatch.
fn picker_patterns(app: &PhotocraftApp) -> Vec<&photocraft_doc::Pattern> {
    let mut seen = HashSet::new();
    let doc_pats = app.session.active().map(|d| d.doc.patterns.as_slice()).unwrap_or_default();
    doc_pats.iter().chain(app.session.patterns.items.iter()).filter(|p| seen.insert(&p.id)).collect()
}

/// What the Pattern field's picker shows: the library's folders with their patterns, the patterns in no folder after
/// them, and the swatch each pattern paints. Taken when the dialog opens, like the rest of what it opens with: a
/// library edited while the dialog is open shows at the next opening.
#[derive(craft::ui::contract::MemoProps)]
pub(crate) struct PatternPresets {
    folders: Vec<Folder>,
    loose: Vec<(String, String)>,
    /// The pattern's id, the key of its face and the texture of its swatch.
    #[memo_props(hash = "an id, the key of its picture and the texture it paints")]
    swatches: Vec<(String, u64, egui::TextureId)>,
    #[memo_props(
        covered_by = "swatches",
        reason = "the owners of those textures: the picker paints by id and does not ask the store again, so the dialog holds them while it is open (#16252)"
    )]
    _textures: Vec<egui::TextureHandle>,
}

impl PatternPresets {
    /// The face key and the texture of the pattern `id`, as [`pattern_presets`] loaded them.
    fn swatch(&self, id: &str) -> Option<(u64, egui::TextureId)> {
        self.swatches.iter().find(|(swatch, _, _)| *swatch == id).map(|(_, face, texture)| (*face, *texture))
    }
}

/// The key of a pattern's thumbnail face: its id, the generation of its pixels, and the scratch read-error
/// generation, so a pattern replaced under its id keys a new picture and one that failed to read keys again once it
/// reads (`crate::scratch_reads`, as the preview swatch's own key does).
fn pattern_face_key(pattern: &photocraft_doc::Pattern) -> u64 {
    let mut hasher = DefaultHasher::new();
    (&pattern.id, pattern.surface.generation(), crate::scratch_reads::generation()).hash(&mut hasher);
    hasher.finish()
}

/// The presets of the Pattern field, its swatches loaded on `ctx` while the dialog opens (as the Pattern Fill
/// dialog loads its own): each folder of the library that holds one of those patterns and the patterns it holds, then
/// the patterns in no folder, in the same order as the list.
pub(crate) fn pattern_presets(app: &PhotocraftApp, ctx: &egui::Context) -> PatternPresets {
    let patterns = picker_patterns(app);
    let groups = &app.session.presets().pattern_groups;
    let shown = |pattern: &&photocraft_doc::Pattern| (pattern.id.clone(), crate::pattern_names::pattern_label(pattern));
    let folders: Vec<Folder> = groups
        .iter()
        .map(|group| {
            let items = group.items.iter().filter_map(|id| patterns.iter().find(|pattern| &pattern.id == id)).map(shown).collect();
            Folder::new(group.name.clone(), items).labelled(crate::pattern_names::group_label(&group.name))
        })
        // A folder with none of the picker's patterns would be an empty header.
        .filter(|folder| !folder.items.is_empty())
        .collect();
    let loose: Vec<(String, String)> =
        patterns.iter().filter(|pattern| !groups.iter().any(|group| group.items.iter().any(|id| id == &pattern.id))).map(shown).collect();
    let mut swatches = Vec::new();
    let mut textures = Vec::new();
    for pattern in patterns {
        let handle = crate::panels::preset_browser::pattern_texture_handle(ctx, pattern);
        swatches.push((pattern.id.clone(), pattern_face_key(pattern), handle.id()));
        textures.push(handle);
    }
    PatternPresets { folders, loose, swatches, _textures: textures }
}

/// The picker's rows: each folder, its patterns below it, and the patterns in no folder after the folders. This order
/// is also what the page reads an empty Pattern value from - it takes the first row that is not a folder - so a new
/// Pattern Overlay starts on the first pattern of the first folder.
///
/// A folder row's key carries its place in the folder list, so two folders that carry the same name (the preset store
/// does not refuse that) keep their chevrons apart, and a pattern id - which a file may carry verbatim - would have to
/// be spelled like `folder/0/Name` to be mistaken for one. A pattern listed in two folders is a row once, under the
/// first of them, so no pattern id is ever a row twice.
fn pattern_rows(inputs: &PatternPresets, _: &Env) -> Vec<PresetRow<String>> {
    let mut rows = Vec::new();
    let mut placed = HashSet::new();
    for (at, folder) in inputs.folders.iter().enumerate() {
        let items: Vec<&(String, String)> = folder.items.iter().filter(|(id, _)| placed.insert(id.clone())).collect();
        if items.is_empty() {
            continue; // every pattern of this folder stands in an earlier one: no empty header
        }
        rows.push(PresetRow::group(format!("folder/{at}/{}", folder.name), folder.label.clone(), 0));
        rows.extend(items.into_iter().map(|(id, name)| pattern_row(id, name, 1, inputs)));
    }
    // The loose ones are in no folder at all, so none of them was placed above.
    rows.extend(inputs.loose.iter().map(|(id, name)| pattern_row(id, name, 0, inputs)));
    rows
}

/// One pattern's row: keyed and named by the pattern, painting the swatch loaded for it. A pattern whose swatch did
/// not load keeps the row's name, which is what the picker's face falls back to.
fn pattern_row(id: &str, name: &str, depth: usize, inputs: &PatternPresets) -> PresetRow<String> {
    let row = PresetRow::item(id.to_string(), name.to_string(), depth);
    match inputs.swatch(id) {
        Some((face, texture)) => row.preview_face(
            ThumbAspect::SQUARE,
            FacePaint::new(face, move |cx, rect| {
                cx.picture(texture, rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), 0.0);
            }),
        ),
        None => row,
    }
}

/// The Gradient field's popup (#14911): the Gradient Overlay's factory gradient first, at the top level under the name
/// the reference application shows for it, "Gray, White" (#16710), then the Gradients panel's folders resolved with the
/// tool colours (foreground and background baked in when the dialog opens or the library changes). The page names the
/// stops by the first preset they equal, so a new overlay reads "Gray, White" until its gradient is edited; the
/// Gradients panel's library does not hold that gradient, unless the user has named one "Gray, White", which then
/// stands in for it.
fn gradient_presets(app: &PhotocraftApp) -> Vec<GradientPresetGroup> {
    let library = gradient_library(app);
    // The page resolves a pick by name, first match: a library gradient the user named like the factory one keeps its
    // own entry, so picking it applies its stops, not the factory ones.
    let factory_name = tl!("Gray, White").to_string();
    let factory = gradient_field::stops_from_json(&defaults("gradientOverlay"))
        .filter(|_| library.iter().flat_map(|g| g.presets.iter()).all(|(name, _)| *name != factory_name));
    factory.map(|stops| GradientPresetGroup::new("", vec![(factory_name, stops)])).into_iter().chain(library).collect()
}

/// The Gradients panel's presets in its folders, resolved with the tool colours, with their colour midpoints.
fn gradient_library(app: &PhotocraftApp) -> Vec<GradientPresetGroup> {
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    app.session
        .presets()
        .gradients
        .iter()
        .map(|g| {
            let presets = g.items.iter().filter_map(|p| popup_stops(p, fg, bg).map(|stops| (p.name.clone(), stops))).collect();
            GradientPresetGroup::new(g.name.clone(), presets)
        })
        .collect()
}

/// The gradient the popup shows for the preset `p`; `None` when it shows no row for it (fewer than two colour stops).
fn popup_stops(p: &GradientPreset, fg: [f32; 4], bg: [f32; 4]) -> Option<GradientStops> {
    let (stops, opacity) = p.fill_stops(fg, bg);
    // An imported preset's colour midpoints go with it, so a pick applies the gradient it holds. The preset keeps one
    // per stop as a .grd does, each for the segment that ends at its stop; the page takes one per segment, for the
    // segment after each stop.
    let midpoints = p.color_midpoints.get(1..).unwrap_or_default();
    (stops.len() >= 2).then(|| gradient_field::with_midpoints(gradient_field::stops_of_doc(&stops, &opacity), midpoints))
}

/// Where each row of [`gradient_library`]'s folders sits in its folder of the library.
fn gradient_positions(app: &PhotocraftApp) -> Vec<Vec<usize>> {
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let places = |items: &[GradientPreset]| items.iter().enumerate().filter_map(|(i, p)| popup_stops(p, fg, bg).map(|_| i)).collect();
    app.session.presets().gradients.iter().map(|g| places(&g.items)).collect()
}

/// What the Styles page's presets are built from: each style group's name and its styles' names, and the library the
/// thumbnails draw from, as the app held them when the dialog opened.
#[derive(craft::ui::contract::MemoProps)]
struct StylePresets {
    groups: Vec<(String, Vec<String>)>,
    /// The styles outside the groups, after the last one as in the Styles panel (#32118).
    outside: Vec<String>,
    library: std::sync::Arc<Tracked<StyleLibrary>>,
}

/// The Styles page's presets.
fn style_presets(app: &mut PhotocraftApp) -> PresetSource<'static, String> {
    let (groups, outside) = photocraft_engine::presets::split_outside(&app.session.presets().styles);
    let groups = groups.iter().map(|group| (group.name.clone(), group.items.iter().map(|st| st.name.clone()).collect())).collect();
    let outside = outside.iter().map(|st| st.name.clone()).collect();
    let inputs = StylePresets { groups, outside, library: StyleLibrary::held(app) };
    PresetSource::new(inputs, PresetFns::new(style_rows).thumb(style_thumb))
}

/// The Styles page's rows: each group with its presets, presets keyed by name and groups by `group/<name>`.
fn style_rows(inputs: &StylePresets, _: &Env) -> Vec<PresetRow<String>> {
    let mut rows = Vec::new();
    for (group, styles) in &inputs.groups {
        rows.push(PresetRow::group(format!("group/{group}"), group.clone(), 0).count(styles.len()));
        rows.extend(styles.iter().map(|name| PresetRow::item(name.clone(), name.clone(), 1)));
    }
    rows.extend(inputs.outside.iter().map(|name| PresetRow::item(name.clone(), name.clone(), 0)));
    rows
}

/// Paints a style preset's thumbnail; the Styles panel shares the textures.
fn style_thumb(inputs: &StylePresets, cx: &ContentPainterCx, rect: Rect, info: ThumbInfo<'_, String>) {
    inputs.library.paint(cx, rect, info.key);
}

fn paint_picture(cx: &ContentPainterCx, rect: Rect, key: impl std::hash::Hash + 'static, image: impl FnOnce() -> ColorImage) {
    let texture = TextureCache::texture(cx.painter.ctx(), key, image);
    cx.picture(texture, rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), 0.0);
}

/// The texture store key of the preview swatch: the draft's render hash and the scratch read-error generation, as the
/// swatch draws over the patterns' pixels, which a tile that fails to read shows as zeros until it reads again
/// (`crate::scratch_reads`).
fn swatch_key(draft: &LayerStyleDraft) -> (&'static str, u64, u64) {
    ("layer-style-swatch", draft.render_hash(), crate::scratch_reads::generation())
}

/// Renders the Layer Style dialog's preview swatch image for `style` using `patterns`: always on the
/// sample tile, so the blend mode and Fill show for a draft without effects as well (the Styles panel's
/// "none" picture is for saved styles).
fn preview_swatch_image(patterns: &PatternLibrary, style: &LayerStyle) -> ColorImage {
    match pending_style(patterns, style) {
        Some(preset) => crate::panels::preset_browser::preview_sample_image(patterns, &preset),
        None => ColorImage::from_rgba_unmultiplied([1, 1], &[0, 0, 0, 0]),
    }
}

/// Paints the preview swatch: the draft's style on a sample square, rebuilt when its render hash changes.
fn preview_thumb(app: &PhotocraftApp) -> impl Fn(&ContentPainterCx, Rect, &LayerStyleDraft) + Send + Sync + 'static {
    let patterns = app.session.patterns.clone();
    move |cx, rect, draft| {
        paint_picture(cx, rect, swatch_key(draft), || preview_swatch_image(&patterns, &draft.style));
    }
}

// ------------------------------------------------------------------ applying

fn effect_entry(fx: Option<&Value>, kind: &str, mut params: Value, initial_light_angle: Option<f64>) -> Value {
    if kind == "stroke" {
        return stroke_fill::entry(fx, params);
    }
    if kind == "gradientOverlay" {
        drop_custom_midpoints(&mut params);
    }
    match fx {
        Some(fx) => {
            if kind == "bevelEmboss"
                && let Ok(original) = serde_json::from_value::<Effect>(fx.clone())
                && let Some(edits) = params.as_object_mut()
            {
                let shown = values_of(&original, initial_light_angle.unwrap_or(120.0) as f32);
                // Unedited display values must not quantize imported shading in the snapshot.
                for key in ["highlightBlend", "highlightColor", "highlightOpacity", "shadowBlend", "shadowColor", "shadowOpacity"] {
                    if edits.get(key) == shown.get(key) {
                        edits.remove(key);
                    }
                }
            }
            if (kind == "innerShadow" || kind == "dropShadow")
                && let Ok(original) = serde_json::from_value::<Effect>(fx.clone())
                && let Some(edits) = params.as_object_mut()
            {
                let shown = values_of(&original, initial_light_angle.unwrap_or(120.0) as f32);
                // A file can carry a Distance or Size outside the page's typed ranges (#14940,
                // #14893) that the command clamps. An untouched field must not send it back through the clamp.
                for key in ["distance", "size"] {
                    if edits.get(key) == shown.get(key) {
                        edits.remove(key);
                    }
                }
                // The Angle field shows the shared light while the effect is lit by it, so the
                // effect's own angle is only what the field showed when the check is off; with it on,
                // the light angle is written as before.
                if shown.get("useGlobalLight") == Some(&Value::Bool(false)) && edits.get("angle") == shown.get("angle") {
                    edits.remove("angle");
                }
            }
            if matches!(kind, "outerGlow" | "innerGlow")
                && let Ok(original) = serde_json::from_value::<Effect>(fx.clone())
                && let Some(edits) = params.as_object_mut()
            {
                // The slider shows whole percents; an untouched one must not round an imported Jitter.
                let shown = values_of(&original, initial_light_angle.unwrap_or(120.0) as f32);
                if edits.get("jitter") == shown.get("jitter") {
                    edits.remove("jitter");
                }
            }
            if kind == "gradientOverlay"
                && let Ok(original) = serde_json::from_value::<Effect>(fx.clone())
                && let Some(edits) = params.as_object_mut()
            {
                // Unedited stops must not rebuild a baked curve from their rounded copy.
                let shown = values_of(&original, initial_light_angle.unwrap_or(120.0) as f32);
                // Unedited transparency stops stay out too when only the colours changed: a loaded list
                // can hold more stops than a command takes (#16354 review).
                if let Some((edited, opened)) = gradient_field::stops_from_json(&Value::Object(edits.clone())).zip(gradient_field::stops_from_json(&shown)) {
                    // An overlay without a method that the Gradient Editor's Smoothness gave one bakes the stops the
                    // editor showed, all of them: unedited, they would leave the engine to rebuild from the end
                    // colours, as a first method choice on the page does.
                    let method = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_owned);
                    let baked_by_editor = method(shown.get("method")).as_deref() == Some("custom")
                        && method(edits.get("method")).is_some_and(|m| m != "custom")
                        && edits.contains_key("smoothness");
                    // Edited midpoints go with their stops, so a first method choice does not put them on a
                    // rebuild from the end colours.
                    let same_midpoints = gradient_field::same_midpoints(&edited, &opened) && !baked_by_editor;
                    // An overlay with a recorded method keeps its own stops, so edited midpoints need not carry
                    // unedited ones: a loaded list can hold more stops than a command takes.
                    let recorded = method(shown.get("method")).is_some_and(|m| m != "custom");
                    if gradient_field::same(&edited, &opened) && (same_midpoints || recorded) {
                        edits.remove(gradient_field::KEY);
                    }
                    if gradient_field::same_opacity(&edited, &opened) {
                        edits.remove(gradient_field::OPACITY_KEY);
                    }
                    // Unedited midpoints stay out too: the overlay keeps its own (#14911).
                    if same_midpoints {
                        edits.remove(gradient_field::MIDPOINTS_KEY);
                    }
                }
            }
            json!({"kind": kind, "fx": fx, "params": params})
        }
        // A new instance: the page shows the factory defaults merged with the edits, and the engine
        // builds from the full set.
        None => json!({"kind": kind, "params": with_defaults(kind, &params)}),
    }
}

/// Custom uses a gradient's stops as they are and bakes no midpoints, which the commands refuse without a method: the
/// Gradient Overlay's or Stroke's `params` with Custom go without them.
fn drop_custom_midpoints(params: &mut Value) {
    if params.get("method").and_then(Value::as_str) == Some("custom")
        && let Some(o) = params.as_object_mut()
    {
        o.remove(gradient_field::MIDPOINTS_KEY);
    }
}

/// The global light angle to apply: the style's own when it moved, else the angle of an enabled
/// instance lit by it that differs from the opening angle (an unchanged angle is not applied, so an
/// unchanged shadow angle does not undo a bevel angle).
fn light_to_apply(style: &LayerStyle, initial: Option<f64>) -> Option<f64> {
    let shared = f64::from(style.global_light);
    if initial != Some(shared) {
        return Some(shared);
    }
    let mut light_angle = None;
    for e in style.effects.iter().filter(|e| e.on) {
        if e.params.bool("useGlobalLight") == Some(true)
            && let Some(angle) = e.params.number("angle")
            && initial.is_none_or(|i| angle != i)
        {
            light_angle = Some(angle);
        }
    }
    light_angle
}

/// The point a linked Pattern Overlay's phase is measured from, as the renderer anchors it
/// (`Placement::anchored`): the layer's effects reference point, else the top-left of its effects frame.
fn pattern_anchor(doc: &Document, layer: LayerId) -> Option<(f64, f64)> {
    let layer = doc.layer(layer)?;
    let sb = photocraft_compose::effects_frame(layer, doc.bounds());
    let fallback = if sb.is_empty() { (0.0, 0.0) } else { (f64::from(sb.x0), f64::from(sb.y0)) };
    Some(layer.effects.reference.unwrap_or(fallback))
}

/// `style` with the phase of each loaded Pattern Overlay, and of each loaded pattern Stroke still of the Pattern Fill
/// Type (#16766), whose Link with Layer the dialog changed moved into the other space (#14963): a linked phase is
/// relative to `anchor`, an unlinked one is in canvas space, so the flag alone would make the pattern jump by the anchor.
fn relinked(style: &LayerStyle, anchor: (f64, f64)) -> LayerStyle {
    let mut style = style.clone();
    for e in style.effects.iter_mut().filter(|e| matches!(e.kind, EffectKind::PatternOverlay | EffectKind::Stroke)) {
        relink_params(&mut e.params, anchor);
    }
    style
}

/// [`relinked`] for one Pattern Overlay's or Stroke's `params`. The page has no phase rows for a stroke: its phase
/// comes from the loaded snapshot.
fn relink_params(params: &mut StyleParams, anchor: (f64, f64)) {
    let (opened, phase) = match fx_of(params).and_then(|fx| serde_json::from_value(fx).ok()) {
        Some(Effect::PatternOverlay { link, phase, .. }) => (link, phase),
        Some(Effect::Stroke(st)) if matches!(st.paint, FxPaint::Pattern { .. }) && stroke_fill::fill_type(params) == stroke_fill::PATTERN => {
            (st.fill.link, st.fill.phase)
        }
        _ => return,
    };
    let Some(link) = params.bool("link").filter(|link| *link != opened) else { return };
    let (px, py) = (params.number("phaseX").unwrap_or(f64::from(phase.0)), params.number("phaseY").unwrap_or(f64::from(phase.1)));
    let (x, y) = if link { (px - anchor.0, py - anchor.1) } else { (px + anchor.0, py + anchor.1) };
    if x.is_finite() && y.is_finite() {
        params.0.insert("phaseX".into(), StyleValue::Number(x));
        params.0.insert("phaseY".into(), StyleValue::Number(y));
    }
}

/// Applies blending, the ordered effect snapshots, and any shared light change in one edit.
pub(crate) fn apply(style: &LayerStyle, layer: LayerId, light: Option<f64>, run: impl FnOnce(&str, Value) -> Result<Value, String>) -> Result<Value, String> {
    let entries: Vec<Value> = style
        .effects
        .iter()
        .map(|e| {
            let mut params = style_params_json(&e.params);
            params["enabled"] = json!(e.on);
            if let Some(identity) = recalled_pattern_choice(&e.params) {
                params["pattern"] = identity;
            }
            effect_entry(fx_of(&e.params).as_ref(), e.kind.key(), params, light)
        })
        .collect();
    let mut params = json!({"layer": layer.0, "blendingOptions": blending_json(&style.blending, layer), "effects": entries});
    if let Some(angle) = light_to_apply(style, light) {
        params["globalLight"] = json!({"angle": angle});
    }
    run("layer.layerStyle.replace", params)?;
    Ok(Value::Null)
}

/// The child dialog the Layer Style dialog has open, kept until its result is taken: the dialog host
/// holds a result by the child's id only, and the id is not derivable once the child is gone.
#[derive(Clone)]
pub(crate) enum Child {
    /// A colour picker over the draft colour `key` names, opened at `opening`.
    Picker {
        /// The picker's dialog id.
        id: DialogId,
        /// The colour request key.
        key: String,
        /// The colour it opened with.
        opening: Srgba,
    },
    /// A Contour Editor over the contour `key` names, opened on `initial`.
    Editor {
        /// The editor's dialog id.
        id: DialogId,
        /// The contour request key.
        key: String,
        /// The contour it opened with.
        initial: craft::imaging::layer_style::Contour,
    },
    /// A Gradient Editor over the gradient `key` names (#14911), opened on `initial`.
    Gradient {
        /// The editor's dialog id.
        id: DialogId,
        /// The gradient request key, `"{instance id}/{parameter key}"`.
        key: String,
        /// The gradient and Smoothness it opened with.
        initial: gradient_field::EditedGradient,
        /// The instance's own gradient when the editor opened; `None` when it showed the default.
        own_stops: Option<StyleValue>,
        /// The instance's own Smoothness when the editor opened; `None` when it showed the default.
        own_smoothness: Option<StyleValue>,
        /// The instance's own method when the editor opened; `None` when it had none.
        own_method: Option<StyleValue>,
    },
}

/// The child of the Layer Style dialog `parent`.
fn child_of(app: &PhotocraftApp, parent: DialogId) -> Option<&Child> {
    app.layer_style_child.as_ref().filter(|(p, _)| *p == parent).map(|(_, c)| c)
}

/// Takes the child record of `parent`.
fn take_child(app: &mut PhotocraftApp, parent: DialogId) -> Option<Child> {
    if app.layer_style_child.as_ref().is_some_and(|(p, _)| *p == parent) { app.layer_style_child.take().map(|(_, c)| c) } else { None }
}

/// The Layer Style dialog `parent` closed: its child goes with it.
fn discard_child(app: &mut PhotocraftApp, parent: DialogId) {
    match take_child(app, parent) {
        Some(Child::Picker { id, .. }) => {
            drop(app.framework.dialogs.take_by_id::<ColorPickerDialog>(id));
            color_picker::release_dropper(app, id);
        }
        Some(Child::Editor { id, .. }) => drop(app.framework.dialogs.take_by_id::<ContourEditorDialog>(id)),
        Some(Child::Gradient { id, .. }) => drop(app.framework.dialogs.take_by_id::<gradient_field::GradientEditorDialog>(id)),
        None => {}
    }
}

fn fail(app: &mut PhotocraftApp, error: String) {
    app.ui.status = error;
    app.ui.status_error = true;
}

/// Once per pass, after the host ran: the dialog's result (OK applies the style) or, while it is
/// open, its asks and its children's answers.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let gear = pattern_field::take_pick(ctx);
    let Some((id, doc, layer)) = app.layer_style_target else { return };
    if let Some(result) = app.framework.dialogs.take_by_id::<HostedLayerStyle>(id) {
        app.layer_style_target = None;
        app.style_preview = None;
        discard_child(app, id);
        let loaded = std::mem::take(&mut app.layer_style_loaded);
        let opened_name = std::mem::take(&mut app.layer_style_opened_name);
        if let DialogResult::Ok(mut answer) = result {
            drop_changed_recalled_patterns(&mut answer.style, true);
            replace_lost_recalled_patterns(&app.session, &mut answer.style);
            let name = answer.name.as_deref().filter(|text| *text != opened_name);
            app.layer_style_pattern_edits.observe(&answer.style);
            finish(app, doc, layer, &answer.style, name, &loaded);
        }
        app.layer_style_pattern_edits = PatternOverlayEdits::default();
        return;
    }
    if app.framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_none() {
        app.layer_style_target = None;
        app.layer_style_pattern_edits = PatternOverlayEdits::default();
        return;
    }
    // The document or layer went away under the dialog: the cancel result is taken on the next pass.
    if !app.session.active().is_some_and(|s| s.doc.id == doc && s.doc.layer(layer).is_some()) {
        app.framework.dialogs.cancel_by_id(ctx, id);
        return;
    }
    let asks = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(id).map(HostedLayerStyle::take_asks).unwrap_or_default();
    for ask in asks {
        match ask {
            LayerStyleAsk::PickColor(request) => {
                if let Err(error) = color_picker::open_request(app, id, request) {
                    fail(app, error);
                }
            }
            LayerStyleAsk::ApplyStyle(name) => apply_style_preset(app, id, &name),
            LayerStyleAsk::NewStyle => save_new_style(app, id, layer),
            LayerStyleAsk::MakeDefault(kind, mut params) => {
                // The stored defaults reach new instances from the next open and, through `set_defaults`, the open dialog.
                // Same Link with Layer conversion as the preview and OK, so the default keeps the previewed position.
                // A loaded pattern stroke's phase lives only in its snapshot, so it is added as Save New Style adds it,
                // after the same conversion (#16766).
                if matches!(kind, EffectKind::PatternOverlay | EffectKind::Stroke)
                    && let Some(anchor) = app.session.active().and_then(|s| pattern_anchor(&s.doc, layer))
                {
                    relink_params(&mut params, anchor);
                }
                if kind == EffectKind::Stroke {
                    with_stroke_phase(&mut params);
                }
                let values = style_params_json(&params);
                match app.run("layer.layerStyle.makeDefault", json!({"kind": kind.key(), "params": values})) {
                    Ok(_) => {
                        if kind == EffectKind::OuterGlow {
                            set_run_value(app.ctx(), &OUTER_GLOW_SESSION, Some(values.clone()));
                        }
                        if kind == EffectKind::BevelEmboss {
                            set_run_value(app.ctx(), &BEVEL_SESSION, Some(values));
                        }
                        if matches!(kind, EffectKind::ColorOverlay | EffectKind::InnerShadow | EffectKind::Stroke) {
                            // A Make Default after the last OK is the newer choice for new instances.
                            set_last_committed_values(app, kind, None);
                        }
                        if matches!(kind, EffectKind::PatternOverlay | EffectKind::Stroke) {
                            // The loaded snapshot still has the link the phase was converted from above: an effect added
                            // from these defaults would convert it a second time. Defaults carry no loaded instance record.
                            params.0.remove("fx");
                            params.0.remove(PATTERN_OVERLAY_AT_LOAD);
                            params.0.remove(RECALLED_PATTERN);
                        }
                        if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(id) {
                            dialog.set_defaults(kind, params);
                        }
                    }
                    Err(error) => fail(app, error),
                }
            }
            LayerStyleAsk::ResetToDefault(instance) => reset_to_default(app, id, instance),
            LayerStyleAsk::Contour(action) => contour::library_action(app, action),
            LayerStyleAsk::EditContour(request) => contour::open_editor(app, id, request),
            LayerStyleAsk::EditGradient(request) => gradient_field::open_editor(app, id, request),
            LayerStyleAsk::Gradient(action) => gradient_field::preset_action(app, action),
            _ => {}
        }
    }
    // The gradient popup follows the library only after its asks are answered, so they act on the folders it showed
    // when they were clicked.
    gradient_field::follow_library(app);
    pattern_field::answer(app, ctx, gear, id);
    color_picker::answered(app, id);
    contour::answered(app, id);
    gradient_field::answered(app, id);
    gradient_field::picked(app, id);
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(id) {
        drop_changed_recalled_patterns(&mut dialog.draft_mut().style, true);
        app.layer_style_pattern_edits.observe(&dialog.draft().style);
    }
}

/// The new name OK gives `layer` from the Name field's `text`: none when the field is empty (the layer keeps its name)
/// or holds the layer's name.
fn new_name(layer: &Layer, text: Option<&str>) -> Option<String> {
    text.filter(|text| !text.is_empty() && layer.name != *text).map(str::to_owned)
}

/// `style` without the dialog's own angle (`localAngle`) kept while Use Global Light is on: the applied effect does not
/// store it, so it is no change to the layer's style.
fn without_local_angle(style: &LayerStyle) -> LayerStyle {
    let mut style = style.clone();
    for effect in &mut style.effects {
        effect.params.0.remove(LOCAL_ANGLE);
    }
    style
}

/// OK: replaces the layer's effects with the style's, as one history step, then renames the layer to the Name field's
/// `name` (#14852; `None` when the field holds the name it opened with). When only the name changed, the rename is the one step (Name Change), as in the reference application.
fn finish(app: &mut PhotocraftApp, doc: photocraft_doc::DocId, layer: LayerId, style: &LayerStyle, name: Option<&str>, loaded: &[(EffectId, String)]) {
    let Some((light, anchor, rename, style_unchanged)) = app.session.active().filter(|s| s.doc.id == doc).map(|s| {
        let current = s.doc.layer(layer);
        let rename = current.and_then(|l| new_name(l, name));
        // The style the dialog opened with is the layer's (`draft_of`); one left as it was needs no step of its own.
        let unchanged = current.is_some_and(|l| draft_of(l, s.doc.global_light.angle, s.doc.mode) == without_local_angle(style));
        (f64::from(s.doc.global_light.angle), pattern_anchor(&s.doc, layer), rename, unchanged)
    }) else {
        return fail(app, "Layer Style target document changed".into());
    };
    let satin = |app: &PhotocraftApp| {
        let layer = app.session.active()?.doc.layer(layer)?;
        layer.effects.items.iter().find(|effect| matches!(effect, Effect::Satin(_)) && effect.enabled()).map(|effect| values_of(effect, 0.0))
    };
    let before = satin(app);
    // An OK that changes nothing keeps today's Layer Style step; a rename alone records only its Name Change.
    if rename.is_none() || !style_unchanged {
        let applied = anchor.map(|anchor| relinked(style, anchor));
        if let Err(error) = apply(applied.as_ref().unwrap_or(style), layer, Some(light), |id, p| app.run(id, p)) {
            return fail(app, error);
        }
    }
    // A failed rename is reported without returning: a style applied above still needs the bookkeeping below.
    if let Some(name) = rename
        && let Err(error) = app.run("layer.renameLayer", json!({"layer": layer.0, "name": name}))
    {
        fail(app, error);
    }
    if let Some(after) = satin(app)
        && (app.opened_on_satin || before.as_ref() != Some(&after))
        && let Some(confirmed) = style.effects.iter().find(|e| e.kind == EffectKind::Satin && e.on)
    {
        // The dialog's values: the applied effect's colour is already converted to the document's mode.
        app.session.presets_mut().last_satin = Some(style_params_json(&confirmed.params));
    }
    keep_last_committed(app, layer, style, loaded);
    keep_outer_glow(app, layer, style);
    keep_bevel_emboss(app, layer, style);
}

/// Applies a style preset to the draft without touching the document: Cancel leaves the document
/// untouched, OK commits.
fn apply_style_preset(app: &mut PhotocraftApp, dialog: DialogId, name: &str) {
    let Ok(style) = photocraft_engine::presets::styles::find_style(&app.session, &json!({"preset": name}), "apply_style_preset") else { return };
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(dialog) else { return };
    let light = dialog.draft().style.global_light;
    let effects =
        style.effects.iter().filter_map(|e| EffectKind::from_key(kind_of(e)).map(|kind| (kind, e.enabled(), effect_params(kind, e, light)))).collect();
    dialog.draft_mut().apply_preset(effects);
    record_loaded_pattern_overlays(&mut dialog.draft_mut().style);
    let loaded = loaded_instances(&dialog.draft().style);
    let b = &mut dialog.draft_mut().style.blending;
    if let Some(blend) = style.blend {
        b.blend = blend.label().to_string();
    }
    if let Some(fo) = style.replacing_fill() {
        b.fill_opacity = (fo * 100.0).round();
    }
    if let Some(o) = style.opacity {
        b.opacity = (o * 100.0).round();
    }
    // Added to the layer's own, which the dialog's Reset brings back.
    app.layer_style_loaded.extend(loaded);
}

/// The `style.presets.new` effect list for the draft's enabled instances, each with the factory
/// defaults for what the page leaves unset. An Inner or Drop Shadow the layer already had goes with its
/// stored effect, and a Distance or Size the user did not touch is left out, as OK leaves it out:
/// one a file carries outside the page's ranges is not clamped into the saved style (#21668).
fn new_style_entries(style: &LayerStyle, light: f32) -> Vec<Value> {
    style
        .effects
        .iter()
        .filter(|e| e.on)
        .map(|e| {
            let kind = e.kind.key();
            let mut params = with_defaults(kind, &style_params_json(&e.params));
            if matches!(kind, "innerShadow" | "dropShadow")
                && let Some(fx) = fx_of(&e.params)
                && let Ok(original) = serde_json::from_value::<Effect>(fx.clone())
                && let Some(edits) = params.as_object_mut()
            {
                let shown = values_of(&original, light);
                for key in ["distance", "size"] {
                    if edits.get(key) == shown.get(key) {
                        edits.remove(key);
                    }
                }
                // Only enabled instances are listed, and one the file had switched off may have
                // been switched on in the dialog: the snapshot's own state must not win.
                edits.insert("enabled".into(), json!(true));
                return json!([kind, params, fx]);
            }
            // As on OK ([`effect_entry`]), so the style is saved instead of refused. After the defaults: a stroke's
            // hold midpoints of their own.
            if matches!(e.kind, EffectKind::GradientOverlay | EffectKind::Stroke) {
                drop_custom_midpoints(&mut params);
            }
            json!([kind, params])
        })
        .collect()
}

/// Saves the draft's enabled instances and blending page as a style preset.
fn save_new_style(app: &mut PhotocraftApp, dialog: DialogId, layer: LayerId) {
    let Some(style) = app.framework.dialogs.get_by_id::<HostedLayerStyle>(dialog).map(|d| d.draft().style.clone()) else { return };
    // The light the layer's effects were read with, as OK compares against it.
    let light = app.session.active().map_or(120.0, |s| s.doc.global_light.angle);
    // Same Link with Layer conversion as the preview and OK, so the preset keeps the previewed position.
    let mut style = match app.session.active().and_then(|s| pattern_anchor(&s.doc, layer)) {
        Some(anchor) => relinked(&style, anchor),
        None => style,
    };
    for e in style.effects.iter_mut().filter(|e| e.kind == EffectKind::Stroke) {
        with_stroke_phase(&mut e.params);
    }
    let entries = new_style_entries(&style, light);
    let b = &style.blending;
    let params = json!({"layer": layer.0, "effects": entries, "blend": b.blend, "fillOpacity": b.fill_opacity, "opacity": b.opacity});
    if let Ok(v) = app.run("style.presets.new", params) {
        app.ui.status = crate::i18n::fmt(tl!("Style {name} saved"), &[("name", v["name"].as_str().unwrap_or("Style"))]);
    }
}

/// A loaded pattern stroke still of the Pattern Fill Type with its phase as `phaseX`/`phaseY` where `params` lack it:
/// only the snapshot holds it (the page has no phase rows), and a style preset is built from the params alone, so a
/// saved style keeps the pattern where OK puts it (#16766).
fn with_stroke_phase(params: &mut StyleParams) {
    let Some(Effect::Stroke(st)) = fx_of(params).and_then(|fx| serde_json::from_value(fx).ok()) else { return };
    if !matches!(st.paint, FxPaint::Pattern { .. }) || stroke_fill::fill_type(params) != stroke_fill::PATTERN {
        return;
    }
    for (key, phase) in [("phaseX", st.fill.phase.0), ("phaseY", st.fill.phase.1)] {
        if params.number(key).is_none() {
            params.0.insert(key.into(), StyleValue::Number(f64::from(phase)));
        }
    }
}

/// Re-anchors a loaded Pattern Overlay's snapshot, or a loaded pattern Stroke's still of the Pattern Fill Type
/// (#16766), after Reset to Default supplies phase coordinates: the explicit default phase is already in the reset's
/// `link` space, so [`relinked`] must not shift it by the layer anchor while still keeping any unsupplied axis and
/// subsequent Link toggles in place. A stroke has no phase rows: its unsupplied axis comes from the snapshot.
fn reanchor_pattern_snapshot(draft: &mut LayerStyleDraft, instance: EffectId, has_phase_x: bool, has_phase_y: bool, anchor: Option<(f64, f64)>) {
    let Some((mut fx, current_link, px, py)) = draft.style.effect(instance).and_then(|e| {
        let fx: Effect = fx_of(&e.params).and_then(|fx| serde_json::from_value(fx).ok())?;
        let (opened, kept) = match &fx {
            Effect::PatternOverlay { link, .. } => (*link, (0.0, 0.0)),
            Effect::Stroke(st) if matches!(st.paint, FxPaint::Pattern { .. }) && stroke_fill::fill_type(&e.params) == stroke_fill::PATTERN => {
                (st.fill.link, (f64::from(st.fill.phase.0), f64::from(st.fill.phase.1)))
            }
            _ => return None,
        };
        let current_link = e.params.bool("link").unwrap_or(opened);
        Some((fx, current_link, e.params.number("phaseX").unwrap_or(kept.0), e.params.number("phaseY").unwrap_or(kept.1)))
    }) else {
        return;
    };
    let opened = match &mut fx {
        Effect::PatternOverlay { link, .. } => link,
        Effect::Stroke(st) => &mut st.fill.link,
        _ => return,
    };
    if *opened != current_link {
        if let Some(anchor) = anchor {
            if !has_phase_x {
                let x = if current_link { px - anchor.0 } else { px + anchor.0 };
                if x.is_finite() {
                    draft.set_param(instance, "phaseX", StyleValue::Number(x));
                }
            }
            if !has_phase_y {
                let y = if current_link { py - anchor.1 } else { py + anchor.1 };
                if y.is_finite() {
                    draft.set_param(instance, "phaseY", StyleValue::Number(y));
                }
            }
        }
        *opened = current_link;
        if let Ok(text) = serde_json::to_string(&fx) {
            draft.set_param(instance, "fx", StyleValue::Other(text));
        }
    }
}

/// The parameter that keeps an effect's own angle apart from the shared light while Use Global Light is on; the draft
/// shows it as the Angle once the check is turned off (craft-libs' `LayerStyleDraft::set_param`, #15895).
const LOCAL_ANGLE: &str = "localAngle";

/// Writes the user's default (or the factory defaults before the first Make Default) into the instance.
/// An effect lit by the shared light takes the dialog's light angle, not the default's own `angle`
/// (120 for the factory): the same seeding [`fresh_params`] and the draft's `add_instance` apply to a
/// new instance, so Reset to Default leaves a globally lit effect at the shared angle (#14843).
///
/// Use Global Light is written first, so no other value is written under the instance's old check: an `angle` written
/// to an instance still lit would move the shared light, and turning the check on after it would keep that angle as
/// the instance's own. A lit effect then gets its default own angle (`localAngle`): the stored default's, else the
/// page's factory one (90 for the Inner Shadow, as the reference application measures), else the shared angle a new
/// instance keeps. The shared light does not move (#15895).
fn reset_to_default(app: &mut PhotocraftApp, dialog: DialogId, instance: EffectId) {
    let Some((kind, light, lit_now)) = app
        .framework
        .dialogs
        .get_by_id::<HostedLayerStyle>(dialog)
        .and_then(|d| d.draft().style.effect(instance).map(|e| (e.kind, f64::from(d.draft().style.global_light), e.params.bool("useGlobalLight"))))
    else {
        return;
    };
    let Ok(v) = app.run("layer.layerStyle.defaultFor", json!({"kind": kind.key()})) else { return };
    let mut values = v["params"].clone();
    if matches!(kind, EffectKind::OuterGlow | EffectKind::InnerGlow | EffectKind::Satin | EffectKind::ColorOverlay | EffectKind::BevelEmboss) {
        // A partial saved default should clear every field seeded from the last OK.
        values = with_defaults(kind.key(), &values);
    } else if kind == EffectKind::Stroke {
        // A stroke default saved before Fill Type existed is a gradient, as a new stroke from it is (#16766).
        let saved = values.clone();
        stroke_fill::legacy_fill_type(&mut values, &saved);
        // A gradient row the default leaves out goes back to the page's factory value, as a new stroke from the
        // same default gets it, instead of keeping the loaded gradient's.
        stroke_fill::reset_gradient_rows(&mut values, &defaults(kind.key()));
    }
    drop_from_to(&mut values);
    if kind == EffectKind::PatternOverlay {
        values = restore_pattern(&app.session, values);
    }
    let mut params = style_params(kind, &values, None);
    let starts_from_last = STARTS_FROM_LAST.contains(&kind);
    if starts_from_last {
        // A new instance of this kind may start from the last OK, so a key the stored default leaves out goes back to
        // the page's factory value instead of keeping the last OK's (#14899): the engine's factory values over the
        // framework's, as a new page gets them in `specs` (#14900 made them differ for Gradient Overlay).
        let factory = style_params(kind, &fresh_params(kind.key(), light as f32, None), None).over(&EffectSpec::photoshop(kind).defaults);
        params = params.over(&factory);
    }
    // A loaded pattern with only one saved phase axis keeps the other in its original
    // coordinate space until reanchor_pattern_snapshot converts it below.
    if kind == EffectKind::PatternOverlay
        && values["phaseX"].is_number() != values["phaseY"].is_number()
        && let Some(e) = app.framework.dialogs.get_by_id::<HostedLayerStyle>(dialog).and_then(|d| d.draft().style.effect(instance))
        && e.params.get("fx").is_some()
    {
        params.0.remove(if values["phaseX"].is_number() { "phaseY" } else { "phaseX" });
    }
    if kind == EffectKind::GradientOverlay && !params.0.contains_key("smoothness") {
        // Set, not left out: a loaded overlay's recorded interpolation keeps its Smoothness for a missing key, so a
        // reset would keep it.
        params.0.insert("smoothness".into(), StyleValue::Number(f64::from(photocraft_engine::layer_style::DEFAULT_SMOOTHNESS)));
    }
    let (has_phase_x, has_phase_y) = (params.number("phaseX").is_some(), params.number("phaseY").is_some());
    // A loaded pattern stroke's phase lives in its snapshot as a Pattern Overlay's does (#16766).
    let patterned = matches!(kind, EffectKind::PatternOverlay | EffectKind::Stroke);
    let anchor = (patterned && has_phase_x != has_phase_y)
        .then_some(app.layer_style_target)
        .flatten()
        .and_then(|(id, doc, layer)| (id == dialog).then_some((doc, layer)))
        .and_then(|(doc, layer)| app.session.active().filter(|s| s.doc.id == doc).and_then(|s| pattern_anchor(&s.doc, layer)));
    // The check the effect has after the reset: the stored default's, else the factory one merged above, else the
    // instance's own. Decided once every value is merged, so a partial default's `angle` never reaches a lit effect.
    let lit = params.bool("useGlobalLight").or(lit_now) == Some(true);
    if lit {
        params.0.insert("angle".into(), StyleValue::Number(light));
    }
    let local_angle = lit.then(|| params.number(LOCAL_ANGLE).or_else(|| EffectSpec::photoshop(kind).defaults.number(LOCAL_ANGLE)).unwrap_or(light));
    if let Some(d) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(dialog) {
        let keys: Vec<String> = params.0.keys().cloned().collect();
        if let Some(on) = params.0.remove("useGlobalLight") {
            d.draft_mut().set_param(instance, "useGlobalLight", on);
        }
        for (key, value) in params.0 {
            d.draft_mut().set_param(instance, &key, value);
        }
        // A key neither default gives may still hold the last OK's value: it goes, so the engine's default for a
        // missing key applies. Keep the snapshots and any unprovided pattern phase.
        if starts_from_last && let Some(e) = d.draft_mut().style.effect_mut(instance) {
            e.params.0.retain(|key, _| {
                key == "fx"
                    || keys.contains(key)
                    || (kind == EffectKind::PatternOverlay && matches!(key.as_str(), PATTERN_OVERLAY_AT_LOAD | "phaseX" | "phaseY"))
            });
        }
        if let Some(angle) = local_angle {
            d.draft_mut().set_param(instance, LOCAL_ANGLE, StyleValue::Number(angle));
        }
        if patterned && (has_phase_x || has_phase_y) {
            reanchor_pattern_snapshot(d.draft_mut(), instance, has_phase_x, has_phase_y, anchor);
        }
    }
}

// ------------------------------------------------------------------ canvas preview

/// The style the canvas shows for document `idx` with its memo key: the draft's style (an open
/// picker's colour laid over it) while Preview is on; `None` for another document, with Preview off
/// or while the box is held to compare. Documents can share a revision, so the key also includes
/// the document and the layer the draft is applied to.
fn preview_source(app: &PhotocraftApp, idx: usize) -> Option<(LayerStyle, LayerId, u64)> {
    let (id, doc, layer) = app.layer_style_target?;
    if app.session.active_index() != Some(idx) {
        return None;
    }
    let st = app.session.documents().get(idx)?;
    if st.doc.id != doc {
        return None;
    }
    let dialog = app.framework.dialogs.get_by_id::<HostedLayerStyle>(id)?;
    if !dialog.draft().preview || dialog.is_comparing() {
        return None;
    }
    let mut style = color_picker::preview_style(app)?;
    replace_lost_recalled_patterns(&app.session, &mut style);
    let mut hasher = DefaultHasher::new();
    (doc, layer, st.revision, style.render_hash()).hash(&mut hasher);
    for identity in style.effects.iter().filter_map(|effect| recalled_pattern_choice(&effect.params)) {
        let id = identity["id"].as_str().unwrap_or_default();
        let name = identity["name"].as_str().unwrap_or_default();
        let found = photocraft_engine::pattern_cmds::recalled_overlay_pattern(&app.session, id, name);
        found.map(|(p, in_library)| (&p.id, &p.name, in_library)).hash(&mut hasher);
        app.session.patterns.pixels_rev.hash(&mut hasher);
    }
    let key = hasher.finish() | 1 << 63;
    Some((style, layer, key))
}

/// What the canvas shows of the dialog's preview, for its version (`region_versions::canvas`): the draft's key while it
/// previews on the active document. Edits in the dialog change the draft with no command and no input to the canvas.
pub(crate) fn canvas_key(app: &PhotocraftApp) -> Option<u64> {
    preview_source(app, app.session.active_index()?).map(|(_, _, key)| key)
}

/// `session`'s pattern library with every saved pattern `style` names read in full. The library holds a saved pattern
/// as a small preview and reads its pixels from the preset store when it is used (`pattern_cmds::full`); a scratch
/// session has no preset store, so it can't (#23536).
fn scratch_patterns(session: &Session, style: &LayerStyle) -> PatternLibrary {
    let mut library = session.patterns.clone();
    let keys = style.effects.iter().flat_map(|effect| effect.params.0.values()).filter_map(|value| match value {
        StyleValue::Text(key) => photocraft_doc::pattern::find(&session.patterns.items, key, key).map(|p| &p.id),
        _ => None,
    });
    let recalled = style.effects.iter().filter_map(|effect| {
        let identity = recalled_pattern_choice(&effect.params)?;
        let id = identity["id"].as_str().unwrap_or_default();
        let name = identity["name"].as_str().unwrap_or_default();
        let (pattern, in_library) = photocraft_engine::pattern_cmds::recalled_overlay_pattern(session, id, name)?;
        in_library.then_some(&pattern.id)
    });
    for id in keys.chain(recalled) {
        if !library.stored.contains_key(id) {
            continue;
        }
        let Some(at) = library.items.iter().position(|p| &p.id == id) else { continue };
        if let Ok(full) = photocraft_engine::pattern_cmds::full(session, &library.items[at]) {
            library.stored.remove(&full.id);
            library.items[at] = full;
        }
    }
    library
}

/// The active document with `style` applied, run on a scratch session (no history).
fn build_preview(app: &PhotocraftApp, style: &LayerStyle, layer: LayerId) -> Result<Document, String> {
    let st = app.session.active().ok_or("no active document")?;
    let light = f64::from(st.doc.global_light.angle);
    let applied = pattern_anchor(&st.doc, layer).map(|anchor| relinked(style, anchor));
    let mut s = Session::new();
    s.patterns = scratch_patterns(&app.session, applied.as_ref().unwrap_or(style));
    s.add_document((*st.doc).clone(), None);
    apply(applied.as_ref().unwrap_or(style), layer, Some(light), |id, p| s.execute(id, p).map_err(|e| e.to_string()))?;
    s.active().map(|d| (*d.doc).clone()).ok_or_else(|| "no preview document".into())
}

#[cfg(test)]
/// The preview of the open dialog's style on the active document, built afresh, with its key.
pub(crate) fn preview_document(app: &PhotocraftApp) -> Option<(Arc<Document>, u64)> {
    let (style, layer, key) = preview_source(app, app.session.active_index()?)?;
    build_preview(app, &style, layer).ok().map(|doc| (Arc::new(doc), key))
}

/// The open dialog's live preview of document `doc`, as the canvas shows it while Preview is on, for the Layers panel's
/// Opacity, Fill and blending badge (#14861). `None` with Preview off, while comparing, on another document, or before
/// the canvas built the preview for the dialog's current values.
pub(crate) fn live_document(app: &PhotocraftApp, doc: photocraft_doc::DocId) -> Option<Arc<Document>> {
    let idx = app.session.active_index()?;
    if app.session.active()?.doc.id != doc {
        return None;
    }
    let (_, _, key) = preview_source(app, idx)?;
    match &app.style_preview {
        Some((built, Ok(shown))) if *built == key => Some(Arc::clone(shown)),
        _ => None,
    }
}

/// The Layer Style step of `canvas::display_doc`: the preview for document `idx`, built once per
/// key into `app.style_preview` (the only writer); `None` shows the document.
pub(crate) fn display_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    let Some((style, layer, key)) = preview_source(app, idx) else {
        app.style_preview = None;
        return None;
    };
    if app.style_preview.as_ref().map(|p| p.0) != Some(key) {
        let shown = build_preview(app, &style, layer).map(Arc::new);
        if let Err(error) = &shown {
            fail(app, error.clone());
        }
        app.style_preview = Some((key, shown));
    }
    app.style_preview.as_ref()?.1.as_ref().ok().map(|doc| (doc.clone(), key))
}

/// The dialog's style as a preset, built on a scratch layer the way the canvas preview builds it on
/// the real one (instance snapshots, blending options and patterns all apply).
pub(crate) fn pending_style(patterns: &PatternLibrary, style: &LayerStyle) -> Option<StylePreset> {
    let mut s = Session::new();
    s.patterns = crate::panels::preset_browser::preview_patterns(patterns);
    s.execute("file.new", json!({"width": 8, "height": 8})).ok()?;
    let layer = LayerId(s.execute("layer.new.layer", json!({})).ok()?.get("layer")?.as_u64()?);
    apply(style, layer, None, |cmd, p| s.execute(cmd, p).map_err(|e| e.to_string())).ok()?;
    let l = s.active()?.doc.layer(layer)?;
    Some(StylePreset {
        name: String::new(),
        effects: l.effects.items.clone(),
        blend: Some(l.blend),
        opacity: Some(l.opacity),
        fill_opacity: Some(l.fill_opacity),
        builtin_reset: false,
    })
}

/// The width and height of the layer a Gradient Overlay's offset is a fraction of
/// (`photocraft_compose::layer_bounds`, what the renderer paints against): `None` once that layer
/// is gone or while it is empty (a gradient paints nothing there), when a drag on the image has
/// nothing to move and the Hand tool pans.
pub(crate) fn gradient_layer_bounds(session: &Session, layer: LayerId) -> Option<[f64; 2]> {
    let st = session.active()?;
    let b = photocraft_compose::layer_bounds(st.doc.layer(layer)?, st.doc.bounds());
    let [w, h] = [f64::from(b.width()), f64::from(b.height())];
    (w > 0.0 && h > 0.0).then_some([w, h])
}

#[cfg(test)]
mod blend_if_color_tests;
#[cfg(test)]
mod drop_shadow_hint_tests;
#[cfg(test)]
mod gradient_overlay_hint_tests;
#[cfg(test)]
mod ok_history_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod color_overlay_last_values_tests;
#[cfg(test)]
mod satin_last_values_tests {
    use super::*;

    #[test]
    fn satin_reset_and_scripted_defaults_replace_remembered_settings() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width":32,"height":32})).unwrap();
        app.run("layer.layerStyle.makeDefault", json!({"kind":"satin","params":{"opacity":30}})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("layer.layerStyle.satin", json!({"opacity":60,"size":15})).unwrap();
        let existing = open(&mut app, None).unwrap();
        crate::dialogs::testing::confirm(&mut app, existing).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        let fresh = open(&mut app, Some("satin")).unwrap();
        let dialog = app.framework.dialogs.get_by_id::<HostedLayerStyle>(fresh).unwrap();
        let id = dialog.draft().style.instances(EffectKind::Satin).next().unwrap();
        reset_to_default(&mut app, fresh, id);
        let dialog = app.framework.dialogs.get_by_id::<HostedLayerStyle>(fresh).unwrap();
        let params = &dialog.draft().style.effect(id).unwrap().params;
        assert_eq!(params.number("opacity"), Some(30.0));
        assert_eq!(params.number("size"), defaults("satin")["size"].as_f64());
        crate::dialogs::testing::confirm(&mut app, fresh).unwrap();
        app.run("layer.layerStyle.makeDefault", json!({"kind":"satin","params":{"opacity":45}})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        let fresh = open(&mut app, Some("satin")).unwrap();
        let dialog = app.framework.dialogs.get_by_id::<HostedLayerStyle>(fresh).unwrap();
        let satin = dialog.draft().style.effects.iter().find(|e| e.kind == EffectKind::Satin).unwrap();
        assert_eq!(satin.params.number("opacity"), Some(45.0));
    }

    #[test]
    fn confirming_the_initial_satin_page_remembers_its_existing_values() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("layer.layerStyle.satin", json!({"opacity": 60.0, "size": 15.0})).unwrap();
        let existing = open(&mut app, None).unwrap();
        crate::dialogs::testing::confirm(&mut app, existing).unwrap();

        app.run("layer.new.layer", json!({})).unwrap();
        let fresh = open(&mut app, Some("satin")).unwrap();
        let dialog = app.framework.dialogs.get_by_id::<HostedLayerStyle>(fresh).unwrap();
        let satin = dialog.draft().style.effects.iter().find(|effect| effect.kind == EffectKind::Satin).unwrap();
        assert_eq!(satin.params.number("opacity"), Some(60.0));
        assert_eq!(satin.params.number("size"), Some(15.0));
    }

    #[test]
    fn confirmed_satin_seeds_a_new_layer() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width":32,"height":32})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        let first = open(&mut app, Some("satin")).unwrap();
        let dialog = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(first).unwrap();
        let effect = dialog.draft_mut().style.effects.iter_mut().find(|effect| effect.kind == EffectKind::Satin).unwrap();
        effect.params.0.insert("opacity".into(), StyleValue::Number(60.0));
        crate::dialogs::testing::confirm(&mut app, first).unwrap();

        app.run("layer.new.layer", json!({})).unwrap();
        let next = open(&mut app, Some("satin")).unwrap();
        let dialog = app.framework.dialogs.get_by_id::<HostedLayerStyle>(next).unwrap();
        let style = &dialog.draft().style;
        let satin = style.instances(EffectKind::Satin).next().and_then(|id| style.effect(id)).unwrap();
        assert_eq!(style_params_json(&satin.params)["opacity"].as_f64(), Some(60.0));
    }

    #[test]
    fn a_satin_confirmed_in_grayscale_keeps_its_colour_for_the_next_document() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width":32,"height":32,"mode":"grayscale"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        let first = open(&mut app, Some("satin")).unwrap();
        let dialog = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(first).unwrap();
        let id = dialog.draft().style.instances(EffectKind::Satin).next().unwrap();
        dialog.draft_mut().set_param(id, "color", StyleValue::Color(Srgba::from_rgb_array([1.0, 0.0, 0.0])));
        let picked = style_params_json(&dialog.draft().style.effect(id).unwrap().params)["color"].clone();
        crate::dialogs::testing::confirm(&mut app, first).unwrap();

        app.run("file.new", json!({"width":32,"height":32})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        let next = open(&mut app, Some("satin")).unwrap();
        let dialog = app.framework.dialogs.get_by_id::<HostedLayerStyle>(next).unwrap();
        let satin = dialog.draft().style.effects.iter().find(|effect| effect.kind == EffectKind::Satin).unwrap();
        assert_eq!(style_params_json(&satin.params)["color"], picked);
    }
}

#[cfg(test)]
mod contour_editor_save_tests;
#[cfg(test)]
mod inner_glow_groups_tests;
#[cfg(test)]
mod inner_glow_last_values_tests;
#[cfg(test)]
mod style_thumbnail_saved_pattern_tests;
