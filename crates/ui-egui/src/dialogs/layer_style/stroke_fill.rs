//! The Stroke page's Fill Type (#16766, #21742): every stroke offers Color, Gradient and Pattern, as the reference
//! application's does, new or loaded. A gradient fill has its stops, Reverse, Dither, Style (with Shape Burst, the
//! stroke's own style), Align with Layer, Angle, Scale and Method; a pattern fill the pattern picker, Scale and Link
//! with Layer.
//!
//! The Stroke spec holds the rows of every type, each with a rule ([`EffectSpec::show_when`]) that shows it only while
//! Fill Type holds its type. The framework's page checks the rules on every pass, so picking another type, or showing
//! a stroke of another type, swaps the rows at once and the dialog keeps one set of field tables. Every stroke instance
//! keeps all the values of every type in its parameters, so switching the type back shows what it had.

use craft::imaging::layer_style::{ChoiceOption, EffectField, EffectKind, EffectSpec, FieldKind, FieldUnit, StyleParams, StyleValue};
use photocraft_doc::Effect;
use photocraft_doc::effects::{FxPaint, Gradient, GradientInterpolation, GradientStyle, StrokeFx};
use serde_json::{Value, json};

use super::gradient_field;

/// The command parameter holding the Fill Type.
pub(super) const KEY: &str = "fillType";
/// A solid colour (the `color` parameter).
pub(super) const COLOR: &str = "color";
/// A gradient: `stops`, `opacityStops`, `reverse`, `dither`, `style`, `align`, `angle`, `scale`, `method`, `smoothness`,
/// `offset`.
pub(super) const GRADIENT: &str = "gradient";
/// A pattern: `pattern`, `patternScale`, `link`.
pub(super) const PATTERN: &str = "pattern";

/// The Fill Types in the select's order; the first is the one a stroke without a Fill Type shows.
const TYPES: [&str; 3] = [COLOR, GRADIENT, PATTERN];

/// The Stroke page's rows above Fill Type, whatever the type.
const STRUCTURE: [&str; 5] = ["size", "position", "blend", "opacity", "overprint"];

/// The gradient's parameters a loaded stroke of another Fill Type does not send ([`entry`]). `dither` is a gradient's
/// too, but is not listed: a stroke keeps it whatever its type.
const GRADIENT_ONLY: [&str; 11] = [
    gradient_field::KEY,
    gradient_field::OPACITY_KEY,
    gradient_field::MIDPOINTS_KEY,
    "reverse",
    "style",
    "align",
    "angle",
    "scale",
    "method",
    "smoothness",
    "offset",
];

/// The Fill Type a stroke's parameters name: Color for a missing or unknown one.
pub(super) fn fill_type(params: &StyleParams) -> &'static str {
    match params.get(KEY) {
        Some(StyleValue::Text(fill)) if fill.as_str() == GRADIENT => GRADIENT,
        Some(StyleValue::Text(fill)) if fill.as_str() == PATTERN => PATTERN,
        _ => COLOR,
    }
}

fn row(key: &'static str, label: &str, kind: FieldKind) -> EffectField {
    EffectField { key: key.into(), label: label.to_string().into(), kind }
}

fn choice(options: &[(&'static str, &str)]) -> FieldKind {
    let options: Vec<ChoiceOption> = options.iter().map(|(value, label)| ChoiceOption { value: (*value).into(), label: label.to_string().into() }).collect();
    FieldKind::Choice(options.into())
}

/// The rows of a `fill` stroke under Fill Type, in the reference application's order.
fn fill_rows(fill: &str) -> Vec<EffectField> {
    match fill {
        GRADIENT => vec![
            row(gradient_field::KEY, tl!("Gradient"), FieldKind::Gradient),
            row("reverse", tl!("Reverse"), FieldKind::Check),
            row("dither", tl!("Dither"), FieldKind::Check),
            row(
                "style",
                tl!("Style"),
                choice(&[
                    ("linear", tl!("Linear")),
                    ("radial", tl!("Radial")),
                    ("angle", tl!("Angle")),
                    ("reflected", tl!("Reflected")),
                    ("diamond", tl!("Diamond")),
                    // The stroke's own style: the gradient runs across the stroke's width from the layer's edge.
                    ("shapeburst", tl!("Shape Burst")),
                ]),
            ),
            row("align", tl!("Align with Layer"), FieldKind::Check),
            row("angle", tl!("Angle"), FieldKind::Angle),
            row("scale", tl!("Scale"), FieldKind::Slider { min: 10.0, max: 150.0, unit: FieldUnit::Percent }),
            row("method", tl!("Method"), FieldKind::GradientMethod),
        ],
        PATTERN => vec![
            row("pattern", tl!("Pattern"), FieldKind::Pattern),
            // The pattern's own key: the gradient's Scale (10..150 %) is another value with another range.
            row("patternScale", tl!("Scale"), FieldKind::Slider { min: 1.0, max: 1000.0, unit: FieldUnit::Percent }),
            row("link", tl!("Link with Layer"), FieldKind::Check),
        ],
        _ => vec![row("color", tl!("Color"), FieldKind::Color)],
    }
}

/// `spec`, the Stroke page, with Size to Overprint, Fill Type, then the rows of every type, each shown only while
/// Fill Type holds its type (a stroke without one shows Color's, the select's first option). The defaults stay as
/// they are.
pub(super) fn configure(mut spec: EffectSpec) -> EffectSpec {
    spec.fields.retain(|f| STRUCTURE.contains(&&*f.key));
    let types = choice(&[(COLOR, tl!("Color")), (GRADIENT, tl!("Gradient")), (PATTERN, tl!("Pattern"))]);
    spec.fields.push(row(KEY, tl!("Fill Type"), types));
    let mut rules = Vec::new();
    for fill in TYPES {
        for field in fill_rows(fill) {
            rules.push((field.key.clone(), fill));
            spec.fields.push(field);
        }
    }
    rules.into_iter().fold(spec, |spec, (field, fill)| spec.show_when(field, KEY, vec![StyleValue::Text(fill.to_owned())]))
}

/// The Stroke page as the dialog has it, for the colour picker's lookup of a row.
pub(super) fn spec() -> EffectSpec {
    configure(EffectSpec::photoshop(EffectKind::Stroke))
}

/// The page's factory values of the Gradient and Pattern rows, added to the engine's stroke defaults in `values`: the
/// black to white Linear gradient with the reference application's Classic method, Align with Layer on and Dither
/// off; no pattern named (the engine takes the Patterns panel's selected pattern, else the first library pattern) at
/// 100 %, linked.
pub(super) fn defaults(values: &mut Value) {
    gradient_values(values, &Gradient::default(), None);
    values["method"] = json!("classic");
    values["dither"] = json!(false);
    values["pattern"] = json!("");
    values["patternScale"] = json!(100);
    values["link"] = json!(true);
}

/// The Fill Type of stroke parameters `saved` that name none, over the factory values in `values` (Color): a stroke
/// default saved before Fill Type existed, which the command made a gradient stroke from by its `stops` or its
/// `from`/`to` ends, stays a gradient, as the command took it: its `stops` as they are whatever its `method`, or else
/// its ends as its stops, straight without a `method`. Parameters that name the Gradient Fill Type with `from`/`to` ends
/// get them as their stops too, so the page shows the gradient the command builds: the ends alone, or laid over the
/// first and last of their `stops` (as the command lays them). Parameters that name another Fill Type lose their ends,
/// which would override the page's stops if the stroke is switched to Gradient; other parameters are left as they are.
pub(super) fn legacy_fill_type(values: &mut Value, saved: &Value) {
    let Some(saved) = saved.as_object() else { return };
    let (stops, from, to) = (saved.get(gradient_field::KEY), saved.get("from"), saved.get("to"));
    if stops.is_none() && from.is_none() && to.is_none() {
        return;
    }
    let explicit = match saved.get(KEY) {
        Some(fill) if fill.as_str() != Some(GRADIENT) => return drop_ends(values),
        Some(_) => true,
        None => {
            values[KEY] = json!(GRADIENT);
            // The command baked a `method` only between `from`/`to` ends and ignored it with `stops`.
            if stops.is_some() || !saved.contains_key("method") {
                values["method"] = json!("custom");
            }
            false
        }
    };
    if stops.is_none() {
        // The command's own ends when one is missing: black to white.
        let from = from.cloned().unwrap_or_else(|| json!("#000000"));
        let to = to.cloned().unwrap_or_else(|| json!("#ffffff"));
        values[gradient_field::KEY] = json!([[0.0, from], [1.0, to]]);
    } else if explicit && let Some(list) = values.get_mut(gradient_field::KEY).and_then(Value::as_array_mut) {
        // An explicit Gradient Fill Type edits in place: the command sets the first and last stop (by location) to
        // the ends. Without a Fill Type the command builds from the stops alone and ignores the ends.
        list.sort_by(|a, b| {
            let at = |s: &Value| s.get(0).and_then(Value::as_f64).unwrap_or(0.0);
            at(a).total_cmp(&at(b))
        });
        let last = list.len().saturating_sub(1);
        // With the Custom method the command builds a new stroke on the factory gradient and drops an end that only
        // repeats that gradient's own (as the page shows it): the saved stops keep their colour there.
        let custom = saved.get("method").and_then(Value::as_str) == Some("custom");
        let factory = Gradient::default();
        let factory_ends = [factory.stops.first(), factory.stops.last()].map(|stop| stop.map(|s| s.1));
        for ((end, i), factory_end) in [(from, 0), (to, last)].into_iter().zip(factory_ends) {
            if custom && end.is_some_and(|end| repeats(end, factory_end)) {
                continue;
            }
            if let Some(end) = end
                && let Some(slot) = list.get_mut(i).and_then(Value::as_array_mut).and_then(|s| s.get_mut(1))
            {
                *slot = end.clone();
            }
        }
    }
    drop_ends(values);
}

/// `values` without a From/To pair: the page edits the stop list, which the pair would override in the command.
fn drop_ends(values: &mut Value) {
    if let Some(o) = values.as_object_mut() {
        o.remove("from");
        o.remove("to");
    }
}

/// Whether the `from`/`to` value `end` is a hex colour that shows as `factory` does (8-bit), the command's rule for an
/// end it leaves out.
fn repeats(end: &Value, factory: Option<photocraft_doc::Color>) -> bool {
    let shown = |c: photocraft_doc::Color| {
        let [r, g, b, _] = c.to_rgba8();
        [r, g, b]
    };
    let parsed = end.as_str().and_then(crate::color_picker_ui::parse_hex).map(|[r, g, b]| photocraft_doc::Color::rgb(r, g, b));
    parsed.zip(factory).is_some_and(|(end, factory)| shown(end) == shown(factory))
}

/// Reset to Default of a stroke to the default `values` of the Gradient Fill Type: each gradient row they leave out
/// takes its `factory` value, as a new stroke from the same default does, instead of keeping the loaded gradient's.
pub(super) fn reset_gradient_rows(values: &mut Value, factory: &Value) {
    if values.get(KEY).and_then(Value::as_str) != Some(GRADIENT) {
        return;
    }
    let Some(o) = values.as_object_mut() else { return };
    for key in GRADIENT_ONLY.into_iter().chain(["dither"]) {
        if !o.contains_key(key)
            && let Some(value) = factory.get(key)
        {
            o.insert(key.into(), value.clone());
        }
    }
    // The factory values leave Smoothness out, and a loaded stroke keeps its recorded one for a missing key.
    o.entry("smoothness").or_insert_with(|| json!(photocraft_engine::layer_style::DEFAULT_SMOOTHNESS));
}

/// The page values of stroke `s`'s Fill Type and of its type's rows, over the factory values in `values`.
pub(super) fn paint_values(values: &mut Value, s: &StrokeFx) {
    values["dither"] = json!(s.fill.dither);
    values["link"] = json!(s.fill.link);
    let fill = match &s.paint {
        FxPaint::Color(c) => {
            values["color"] = json!(super::hex(c));
            COLOR
        }
        FxPaint::Gradient(g) => {
            gradient_values(values, g, s.fill.interpolation.as_ref());
            GRADIENT
        }
        FxPaint::Pattern { name, id, scale } => {
            values["pattern"] = json!(if id.is_empty() { name } else { id });
            values["patternScale"] = json!((scale * 100.0).round());
            PATTERN
        }
    };
    values[KEY] = json!(fill);
}

/// The style parameter of a gradient style.
fn style_key(style: GradientStyle) -> &'static str {
    match style {
        GradientStyle::Linear => "linear",
        GradientStyle::Radial => "radial",
        GradientStyle::Angle => "angle",
        GradientStyle::Reflected => "reflected",
        GradientStyle::Diamond => "diamond",
        GradientStyle::ShapeBurst => "shapeburst",
    }
}

/// The page values of gradient `g` with its recorded Method `source`, as a Gradient Overlay's page shows them: the
/// editable stops of the record when there is one.
fn gradient_values(values: &mut Value, g: &Gradient, source: Option<&GradientInterpolation>) {
    let stops = source.map_or(&g.stops, |src| &src.stops);
    let opacity = source.filter(|src| !src.opacity_stops.is_empty()).map_or(&g.opacity_stops, |src| &src.opacity_stops);
    // The recorded colour midpoints belong to the source stops (#14911); a baked curve has none.
    let shown = gradient_field::with_midpoints(gradient_field::stops_of_doc(stops, opacity), source.map_or(&[][..], |src| &src.midpoints[..]));
    let (stops, opacity) = gradient_field::stops_to_json(&shown);
    values[gradient_field::KEY] = stops;
    values[gradient_field::OPACITY_KEY] = opacity;
    values[gradient_field::MIDPOINTS_KEY] = gradient_field::midpoints_to_json(&shown);
    match source {
        Some(src) => {
            values["method"] = json!(src.method);
            values["smoothness"] = json!(src.smoothness);
        }
        None => {
            // No recorded method (a curve baked on import or by a command): an unchanged OK must not rebuild it.
            values["method"] = json!("custom");
            if let Some(o) = values.as_object_mut() {
                o.remove("smoothness");
            }
        }
    }
    values["reverse"] = json!(g.reverse);
    values["style"] = json!(style_key(g.style));
    values["angle"] = json!(g.angle);
    values["scale"] = json!((g.scale * 100.0).round());
    values["align"] = json!(g.align);
    // No row shows it, but a style preset is built from the values alone: Save New Style keeps a loaded offset.
    values["offset"] = json!([g.offset.0, g.offset.1]);
}

/// The `layer.layerStyle.replace` entry of a stroke instance with the command parameters `params`, loaded from the
/// snapshot `fx` (none for an instance added in the dialog, which the engine builds from the page's whole set).
///
/// A loaded stroke sends only what the page changed, so an imported gradient's exact stops, a baked curve, an opacity
/// the page rounds or a pattern the session lacks stay as they are. The Fill Type always goes; once it changed, every
/// value of the new type's rows goes too, as for a new instance. The gradient's values go only with a Gradient Fill
/// Type.
pub(super) fn entry(fx: Option<&Value>, mut params: Value) -> Value {
    let Some(fx) = fx else {
        // After the defaults, which hold midpoints of their own.
        let mut params = super::with_defaults("stroke", &params);
        super::drop_custom_midpoints(&mut params);
        return json!({"kind": "stroke", "params": params});
    };
    // Before the unchanged values go: an unchanged Custom is one of them.
    super::drop_custom_midpoints(&mut params);
    if let Ok(original) = serde_json::from_value::<Effect>(fx.clone()) {
        drop_unchanged(&mut params, &super::values_of(&original, 0.0));
    }
    json!({"kind": "stroke", "fx": fx, "params": params})
}

/// `params` without the values that equal the `shown` values the stroke was loaded with ([`entry`]), and without the
/// gradient's values when the stroke's Fill Type is not Gradient.
fn drop_unchanged(params: &mut Value, shown: &Value) {
    let Some(edits) = params.as_object_mut() else { return };
    let switched = edits.get(KEY).is_some_and(|fill| shown.get(KEY) != Some(fill));
    if edits.get(KEY).and_then(Value::as_str).is_some_and(|fill| fill != GRADIENT) {
        // The draft keeps the gradient rows' values while the type is another, so switching back shows them; the
        // command does not get them. An imported curve's stops can be more than a command takes, which would refuse
        // the whole apply.
        for key in GRADIENT_ONLY {
            edits.remove(key);
        }
    }
    let mut keep_stops = false;
    if !switched && let (Some(edited), Some(opened)) = (gradient_field::stops_from_json(&Value::Object(edits.clone())), gradient_field::stops_from_json(shown))
    {
        // The page's stops went through its colour type: compare them as the page holds them.
        // A stroke with no recorded method shows Custom with its stops; the engine rebuilds a gradient given only a
        // new Method from its first and last colours, so a changed Method keeps the shown stops (within the
        // command's limit).
        let method_changed = shown.get("smoothness").is_none() && edits.get("method").is_some_and(|m| shown.get("method") != Some(m));
        let fits = edits.get(gradient_field::KEY).and_then(Value::as_array).is_some_and(|a| a.len() <= photocraft_engine::layer_style::MAX_STOPS);
        keep_stops = method_changed && fits;
        if gradient_field::same(&edited, &opened) && !keep_stops {
            edits.remove(gradient_field::KEY);
        }
        if gradient_field::same_opacity(&edited, &opened) {
            edits.remove(gradient_field::OPACITY_KEY);
        }
    }
    let unchanged: Vec<String> = edits
        .iter()
        .filter(|(key, value)| {
            key.as_str() != KEY
                && !(keep_stops && key.as_str() == gradient_field::KEY)
                && shown.get(key.as_str()) == Some(*value)
                && (!switched || STRUCTURE.contains(&key.as_str()))
        })
        .map(|(key, _)| key.clone())
        .collect();
    for key in unchanged {
        edits.remove(&key);
    }
}
