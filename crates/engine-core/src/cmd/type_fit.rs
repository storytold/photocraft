//! `fitWidth` and `fitBox` of `type.create` and `type.setStyle`: text as large as fits a width or its box (#27732).

use photocraft_color::SampleType;
use photocraft_doc::{Document, LayerId, TextLayer, text::TextShape};
use photocraft_text::{FitSize, FitTo};
use serde_json::{Value, json};

use super::{TYPE_SIZE_MAX_PT, TYPE_SIZE_MIN_PT, style_range, type_size_in_range};

/// `minSize` when it is left out, unless `maxSize` is smaller.
const DEFAULT_MIN_PT: f64 = 1.0;

/// What a command asks for. The limits are in the points the caller counts in.
#[derive(Debug)]
pub(super) struct Fit {
    to: FitTo,
    min: f64,
    max: f64,
    as_shown: bool,
}

/// The size a fit set, in the points the caller counts in.
pub(super) struct Fitted {
    to: FitTo,
    size: f64,
    fits: bool,
}

/// The fit `p` asks for, if any.
pub(super) fn parse(p: &Value) -> Result<Option<Fit>, String> {
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let boxed = match given("fitBox") {
        None => false,
        Some(v) => v.as_bool().ok_or("fitBox must be true or false")?,
    };
    let to = match given("fitWidth") {
        Some(_) if boxed => return Err("give fitWidth (point text) or fitBox (paragraph text), not both".into()),
        Some(v) => match v.as_f64() {
            Some(w) if (1.0..=f64::from(f32::MAX)).contains(&w) => FitTo::Width(w as f32),
            _ => return Err("fitWidth must be at least 1 px".into()),
        },
        None if boxed => FitTo::Box,
        None if given("maxSize").is_some() || given("minSize").is_some() => {
            return Err("maxSize and minSize are the limits of fitWidth or fitBox; give one of them, or size".into());
        }
        None => return Ok(None),
    };
    if given("size").is_some() {
        return Err("size cannot go with fitWidth or fitBox, which choose the size; limit it with maxSize and minSize".into());
    }
    let limit = |key: &str, default: f64| match given(key) {
        None => Ok(default),
        Some(v) => {
            v.as_f64().filter(|size| type_size_in_range(*size)).ok_or_else(|| format!("{key} must be between {TYPE_SIZE_MIN_PT} and {TYPE_SIZE_MAX_PT} pt"))
        }
    };
    let max = limit("maxSize", TYPE_SIZE_MAX_PT)?;
    let min = limit("minSize", DEFAULT_MIN_PT.min(max))?;
    if min > max {
        return Err(format!("minSize ({min} pt) is larger than maxSize ({max} pt)"));
    }
    Ok(Some(Fit { to, min, max, as_shown: p.get("metricsAsShown").and_then(Value::as_bool) == Some(true) }))
}

/// Whether a command with the parameters `p` chose its size by a fit.
pub(crate) fn is_asked(p: &Value) -> bool {
    parse(p).is_ok_and(|fit| fit.is_some())
}

impl Fit {
    /// Sets all of `t`'s text in the size chosen. Refused for text of the wrong kind.
    pub(super) fn apply(&self, t: &mut TextLayer, dpi: f32, sample: SampleType) -> Result<Fitted, String> {
        match (self.to, &t.shape) {
            (FitTo::Width(_), TextShape::Point) => {}
            (FitTo::Width(_), TextShape::Box { .. }) => {
                return Err("fitWidth is for point text: the lines of paragraph text wrap at its box; use fitBox for text as large as fits the box".into());
            }
            (FitTo::Box, TextShape::Box { .. }) if t.dynamic.is_some() => {
                return Err("Dynamic Text already sizes its lines to the box; turn it off to use fitBox".into());
            }
            (FitTo::Box, TextShape::Box { .. }) => {}
            (FitTo::Box, TextShape::Point) => return Err("fitBox is for paragraph text, which has a box; use fitWidth for point text".into()),
            (_, TextShape::Path { .. } | TextShape::Area { .. }) => return Err("text on or in a path cannot be fitted".into()),
        }
        let scale = if self.as_shown { f64::from(t.shown_scale()) } else { 1.0 };
        let (min, max) = (self.min / scale, self.max / scale);
        if min > TYPE_SIZE_MAX_PT || max < TYPE_SIZE_MIN_PT {
            return Err(format!(
                "no size from {} to {} pt as shown is possible on this layer: its transform shows {TYPE_SIZE_MIN_PT} to {TYPE_SIZE_MAX_PT} pt at {} %",
                self.min,
                self.max,
                (scale * 1e4).round() / 1e2
            ));
        }
        let stored = |size: f64| size.clamp(TYPE_SIZE_MIN_PT, TYPE_SIZE_MAX_PT) as f32;
        let FitSize { size_pt, fits } =
            photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).largest_size(t, dpi, sample, self.to, [stored(min), stored(max)]);
        style_range(t, 0, t.text.len(), &|style| style.size_pt = size_pt);
        // Without the binary noise of the stored `f32`.
        let size = (f64::from(size_pt) * scale * 1e3).round() / 1e3;
        Ok(Fitted { to: self.to, size, fits })
    }
}

impl Fitted {
    /// Adds `fit` to `out`, the command's result about layer `id`, and a warning when the text does not fit.
    pub(super) fn report(&self, doc: &Document, id: LayerId, out: &mut Value) {
        let Some(layer) = doc.layer(id) else { return };
        out["fit"] = json!({"size": self.size, "fits": self.fits});
        let problem = match self.to {
            FitTo::Width(allowed) => {
                let width = layer.surface().map_or(0, |s| s.content_bounds().width());
                out["fit"]["width"] = json!(width);
                format!("is {width} px wide and fitWidth is {allowed}")
            }
            FitTo::Box => "does not fit its box without breaking a word".into(),
        };
        if !self.fits {
            super::cut_text::push_warning(out, format!("type layer {:?} (layer {}): at minSize, {} pt, the text {problem}", layer.name, id.0, self.size));
        }
    }
}
