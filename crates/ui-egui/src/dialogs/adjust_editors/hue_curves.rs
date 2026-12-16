//! The Hue Curves editor (#6241): the framework's curve graph over the hue circle, one curve at a time (Hue,
//! Saturation, Luminance). The graph's x axis is the pixel's hue, red at both ends, and its y axis the chosen curve's
//! value with neutral in the middle. An empty curve shows six neutral points at the primaries and secondaries, so a
//! moved point bends only the colours around it.

use craft::imaging::ui::curve::{Curve, CurveDomain, CurveGraph, CurveSampler, ToneRamp};
use craft::theme::Srgba;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::Text;
use craft::ui::form::Field;
use craft::ui::pickers::Select;
use craft::ui::style::DataColor;
use egui::Ui;
use photocraft_doc::Adjustment;
use photocraft_doc::adjust::{CurvePoint, HUE_CURVE_NEUTRAL};
use photocraft_engine::hue_curves_params::{self, CURVES, MAX_POINTS};
use serde_json::{Map, Value, json};

use super::{AdjustOut, AdjustValue, lifted};

/// The top level of both graph axes: one level per degree of hue.
const LEVELS: u32 = 360;

/// The picker's labels, in the order of [`CURVES`].
const LABELS: [&str; 3] = ["Hue", "Saturation", "Luminance"];

/// Samples of the bar that shows what each hue becomes: every 10°, as Hue/Saturation's.
const SAMPLES: usize = 37;

/// What the editor keeps between passes: the curve it shows and the point selected on it.
#[derive(Clone, Copy, Default)]
struct View {
    curve: usize,
    selected: Option<usize>,
}

/// Graph level of value `v` of curve `c`.
fn level(c: usize, v: f32) -> f32 {
    let (_, lo, hi) = CURVES.get(c).copied().unwrap_or(CURVES[0]);
    ((v - lo) / (hi - lo) * LEVELS as f32).clamp(0.0, LEVELS as f32)
}

/// Value of curve `c` at graph level `y`, without the noise of the conversion.
fn value(c: usize, y: f32) -> f32 {
    let (_, lo, hi) = CURVES.get(c).copied().unwrap_or(CURVES[0]);
    round(lo + y / LEVELS as f32 * (hi - lo))
}

fn neutral(c: usize) -> f32 {
    HUE_CURVE_NEUTRAL.get(c).copied().unwrap_or(0.0)
}

/// `x` to a thousandth, in f64 so 1.75 stays 1.75.
fn round(x: f32) -> f32 {
    ((f64::from(x) * 1000.0).round() / 1000.0) as f32
}

/// The points an empty curve `c` shows: neutral at every primary and secondary.
fn starting_points(c: usize) -> Vec<[f32; 2]> {
    (0..6).map(|i| [i as f32 * 60.0, level(c, neutral(c))]).collect()
}

fn curve_points(c: usize, graph: &[[f32; 2]]) -> Vec<CurvePoint> {
    graph.iter().map(|q| CurvePoint { input: q[0], output: value(c, q[1]) }).collect()
}

/// The three curves of the engine's params as graph curves.
pub(super) fn read(params: &Value) -> Vec<Curve> {
    let Ok(Adjustment::HueCurves { hue, saturation, luminance }) = hue_curves_params::from_params(params, None) else {
        return (0..CURVES.len()).map(|c| Curve::smooth(starting_points(c))).collect();
    };
    [hue, saturation, luminance]
        .iter()
        .enumerate()
        .map(|(c, curve)| {
            let points: Vec<[f32; 2]> = curve.iter().map(|p| [p.input, level(c, p.output)]).collect();
            Curve::smooth(if points.is_empty() { starting_points(c) } else { points })
        })
        .collect()
}

/// Writes the graph curves over the engine's params. The untouched points of an empty curve stay an empty curve. The
/// graph's right edge is the hue of its left edge, so a point there keeps just short of it and does not replace one at 0°.
pub(super) fn write(out: &mut Map<String, Value>, curves: &[Curve]) {
    for (c, ((key, _, _), curve)) in CURVES.into_iter().zip(curves).enumerate() {
        let points = curve.points().unwrap_or_default();
        let rows: Vec<[f32; 2]> =
            if points == starting_points(c) { Vec::new() } else { points.iter().map(|q| [round(q[0]).min(359.9), value(c, q[1])]).collect() };
        out.insert(key.into(), json!(rows));
    }
}

/// The output level at every hue level of curve `c`, as the adjustment evaluates it.
fn sampled(c: usize, graph: &[[f32; 2]]) -> Vec<f32> {
    let table = photocraft_compose::hue_curves::curve_table(&curve_points(c, graph), neutral(c));
    let last = table.len().saturating_sub(1);
    (0..=LEVELS as usize).map(|i| level(c, table.get(i * last / LEVELS as usize).copied().unwrap_or(neutral(c)))).collect()
}

/// What each hue becomes under `curves`, every 10° from red round to red.
fn adjusted_hues(curves: &[Curve]) -> Vec<DataColor> {
    let mut params = Map::new();
    write(&mut params, curves);
    let adjustment = hue_curves_params::from_params(&Value::Object(params), None).ok();
    (0..SAMPLES)
        .map(|i| {
            let [r, g, b] = photocraft_compose::adjust::hsl_to_rgb(i as f32 / (SAMPLES - 1) as f32, 1.0, 0.5);
            let hue = [r, g, b, 1.0];
            let shown = adjustment.as_ref().map_or(hue, |a| photocraft_compose::adjust::adjust_color(a, hue));
            DataColor::new(Srgba::from_array(shown).into())
        })
        .collect()
}

/// The selected point's hue and value with their units, or what the graph offers when none is selected.
fn readout(c: usize, point: Option<[f32; 2]>) -> String {
    let Some(q) = point else { return tl!("Click the graph to add a point; drag a point off it to remove it").to_owned() };
    let output = match c {
        0 => format!("{:+.0}°", value(c, q[1])),
        1 => format!("{:.0}%", value(c, q[1]) * 100.0),
        _ => format!("{:+.0}%", value(c, q[1])),
    };
    crate::i18n::fmt(tl!("Input: {input} Output: {output}"), &[("input", &format!("{:.0}°", q[0])), ("output", &output)])
}

pub(super) fn show(ui: &mut Ui, curves: &mut [Curve]) -> AdjustOut {
    let id = ui.make_persistent_id("hue-curves-view");
    let mut view = ui.data(|d| d.get_temp::<View>(id)).unwrap_or_default();
    let entries: Vec<Entry<usize>> = LABELS.iter().enumerate().map(|(i, label)| Entry::new(i, tl!(label))).collect();
    let label = tl!("Curve");
    let picked = Field::new(label).show(ui, |ui, _| Select::new(label, Bind::given(view.curve), &entries).show(ui).events.committed().copied()).inner.flatten();
    if let Some(curve) = picked.filter(|c| *c != view.curve) {
        view = View { curve, selected: None };
    }
    let c = view.curve.min(curves.len().saturating_sub(1));
    let all = curves.to_vec();
    let Some(curve) = curves.get_mut(c) else { return AdjustOut::default() };
    let mut graph = CurveGraph::new(LABELS.get(c).map_or("Hue", |l| tl!(l)), Bind::bound(&mut *curve))
        .domain(CurveDomain::Hue)
        .levels(LEVELS)
        .max_points(MAX_POINTS)
        .sampler(CurveSampler::new(move |points| sampled(c, points)));
    if let Some(at) = view.selected {
        graph = graph.selection(at);
    }
    let out = graph.show(ui);
    view.selected = out.selected;
    let point = out.selected.and_then(|i| curve.points().and_then(|points| points.get(i)).copied());
    ui.data_mut(|d| d.insert_temp(id, view));
    ToneRamp::new(&adjusted_hues(curves)).label(tl!("Hues after the adjustment")).show(ui);
    Text::new(readout(c, point)).show(ui);
    lifted(out.edit.events, |curve| {
        let mut curves = all.clone();
        if let Some(slot) = curves.get_mut(c) {
            *slot = curve;
        }
        AdjustValue::HueCurves { curves }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(params: &Map<String, Value>, key: &str) -> Vec<[f32; 2]> {
        serde_json::from_value(params[key].clone()).unwrap()
    }

    #[test]
    fn an_empty_curve_shows_neutral_points_and_stays_empty() {
        let curves = read(&json!({}));
        for (c, curve) in curves.iter().enumerate() {
            let points = curve.points().unwrap();
            assert!(points.len() >= 6 && points.iter().all(|q| value(c, q[1]) == neutral(c)), "{points:?}");
        }
        let mut out = Map::new();
        write(&mut out, &curves);
        assert!(CURVES.iter().all(|(key, _, _)| rows(&out, key).is_empty()), "{out:?}");
    }

    #[test]
    fn params_survive_the_editor() {
        let params =
            json!({"hue": [[0.0, 30.0], [120.0, -45.0], [250.5, 0.0]], "saturation": [[0.0, 1.0], [90.0, 0.25], [300.0, 1.75]], "luminance": [[60.0, -12.5]]});
        let mut out = Map::new();
        write(&mut out, &read(&params));
        for (key, _, _) in CURVES {
            assert_eq!(json!(rows(&out, key)), json!(serde_json::from_value::<Vec<[f32; 2]>>(params[key].clone()).unwrap()), "{key}");
        }
    }

    #[test]
    fn a_point_at_the_right_edge_does_not_replace_the_one_at_red() {
        let mut curves = read(&json!({"hue": [[0.0, 0.0], [300.0, 0.0]]}));
        curves[0] = Curve::smooth(vec![[0.0, level(0, 0.0)], [360.0, level(0, 40.0)]]);
        let mut out = Map::new();
        write(&mut out, &curves);
        let back = read(&Value::Object(out));
        assert_eq!(back[0].points().unwrap().len(), 2, "both points are kept");
    }

    /// The graph draws the curve the adjustment applies, across red too.
    #[test]
    fn the_graph_draws_the_curve_the_adjustment_applies() {
        let points = [[10.0, level(0, 60.0)], [350.0, level(0, 60.0)], [180.0, level(0, 0.0)]];
        let drawn = sampled(0, &points);
        assert_eq!(drawn.len(), LEVELS as usize + 1);
        assert!((drawn[0] - drawn[LEVELS as usize]).abs() < 0.1, "0° and 360° are one hue");
        assert!((value(0, drawn[0]) - 60.0).abs() < 1.0 && value(0, drawn[180]).abs() < 1.0);
    }
}
