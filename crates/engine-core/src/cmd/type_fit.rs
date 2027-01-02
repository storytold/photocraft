//! `fitWidth` and `fitBox` of `type.create` and `type.setStyle`: text as large as fits a width or its box (#27732).

use photocraft_color::PixelFormat;
use photocraft_doc::{Document, LayerId, TextLayer, text::TextShape};
use photocraft_text::{FitSize, FitTo, Misfit};
use serde_json::{Value, json};

use super::{TYPE_SIZE_MAX_PT, TYPE_SIZE_MIN_PT, style_range, type_size_in_range};

/// `minSize` when it is left out, unless `maxSize` is smaller.
const DEFAULT_MIN_PT: f64 = 1.0;

/// The keys of a fit.
const KEYS: [&str; 4] = ["fitWidth", "fitBox", "maxSize", "minSize"];

/// What a command asks for. The limits are in the points the caller counts in; `None` when left out.
#[derive(Debug)]
pub(super) struct Fit {
    to: FitTo,
    min: Option<f64>,
    max: Option<f64>,
    as_shown: bool,
}

/// The size a fit set, in the points the caller counts in.
pub(super) struct Fitted {
    to: FitTo,
    size: f64,
    misfit: Option<Misfit>,
    /// The size set is `minSize`.
    at_min: bool,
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
    let as_shown = p.get("metricsAsShown").and_then(Value::as_bool) == Some(true);
    // Sizes as shown are checked against the range the layer's transform shows, when the fit is applied.
    let limit = |key: &str| match given(key) {
        None => Ok(None),
        Some(v) => v.as_f64().filter(|size| if as_shown { size.is_finite() && *size > 0.0 } else { type_size_in_range(*size) }).map(Some).ok_or_else(|| {
            if as_shown { format!("{key} must be a size above 0 pt") } else { format!("{key} must be between {TYPE_SIZE_MIN_PT} and {TYPE_SIZE_MAX_PT} pt") }
        }),
    };
    let (max, min) = (limit("maxSize")?, limit("minSize")?);
    if let (Some(min), Some(max)) = (min, max)
        && min > max
    {
        return Err(format!("minSize ({min} pt) is larger than maxSize ({max} pt)"));
    }
    Ok(Some(Fit { to, min, max, as_shown }))
}

/// Whether a command with the parameters `p` chose its size by a fit.
pub(crate) fn is_asked(p: &Value) -> bool {
    parse(p).is_ok_and(|fit| fit.is_some())
}

/// Refuses the keys of a fit where no fit is made: `type.createSelection` sets its glyphs in the size it is given.
pub fn refuse_fit(p: &Value) -> Result<(), String> {
    match KEYS.into_iter().find(|key| p.get(*key).is_some_and(|v| !v.is_null())) {
        Some(key) => Err(format!("{key} is for type.create and type.setStyle, which choose a size by a fit; a Type Mask selection takes its size from size")),
        None => Ok(()),
    }
}

impl Fit {
    /// Sets all of `t`'s text in the size chosen. Refused, changing nothing, for text of the wrong kind, for text with
    /// nothing to fit and for limits the layer cannot hold.
    pub(super) fn apply(&self, t: &mut TextLayer, dpi: f32, format: PixelFormat) -> Result<Fitted, String> {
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
        if t.text.trim().is_empty() {
            return Err("there is no text to fit: the layer's text is empty or only spaces; give it text first, or a size".into());
        }
        let scale = if self.as_shown { f64::from(t.shown_scale()) } else { 1.0 };
        let percent = (scale * 1e4).round() / 1e2;
        // A limit given is in the points the caller counts in: as shown, it has to be a size the layer can hold.
        let stored = |key: &str, given: Option<f64>| match given.map(|size| size / scale) {
            Some(size) if !type_size_in_range(size) => Err(format!(
                "{key} must be between {} and {} pt as shown on this layer, whose transform shows its type at {percent} %",
                TYPE_SIZE_MIN_PT * scale,
                TYPE_SIZE_MAX_PT * scale
            )),
            size => Ok(size),
        };
        let max = stored("maxSize", self.max)?.unwrap_or(TYPE_SIZE_MAX_PT);
        let min = match stored("minSize", self.min)? {
            Some(min) => min,
            // Given in the same points as maxSize, `parse` has refused a minSize above it.
            None => (DEFAULT_MIN_PT / scale).clamp(TYPE_SIZE_MIN_PT, TYPE_SIZE_MAX_PT).min(max),
        };
        let (min, max) = (min as f32, max as f32);
        let FitSize { size_pt, misfit } = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).largest_size(t, dpi, format, self.to, [min, max]);
        style_range(t, 0, t.text.len(), &|style| style.size_pt = size_pt);
        // Without the binary noise of the stored `f32`.
        let size = (f64::from(size_pt) * scale * 1e3).round() / 1e3;
        Ok(Fitted { to: self.to, size, misfit, at_min: size_pt == min })
    }
}

impl Fitted {
    /// Adds `fit` to `out`, the command's result about layer `id`, and a warning when the text does not fit.
    pub(super) fn report(&self, doc: &Document, id: LayerId, out: &mut Value) {
        let Some(layer) = doc.layer(id) else { return };
        out["fit"] = json!({"size": self.size, "fits": self.misfit.is_none()});
        if let FitTo::Width(_) = self.to {
            out["fit"]["width"] = json!(layer.surface().map_or(0, |s| s.content_bounds().width()));
        }
        let Some(misfit) = self.misfit else { return };
        let problem = match (misfit, self.to) {
            (Misfit::TooWide, FitTo::Width(allowed)) => format!("is {} px wide and fitWidth is {allowed}", out["fit"]["width"]),
            (Misfit::TooWide, FitTo::Box) | (Misfit::LinesOutside, _) => "has lines outside its box".into(),
            (Misfit::LinesCut, _) => "does not all fit its box: the box cuts off lines".into(),
            (Misfit::BrokenWord, _) => "fits its box only with a word broken across lines".into(),
            (Misfit::TooLargeToDraw, _) => "is too large to draw".into(),
            (Misfit::LettersOutside, _) => "has letters outside its box".into(),
        };
        let at = if self.at_min {
            format!("at minSize, {} pt", self.size)
        } else if misfit == Misfit::LettersOutside {
            format!("at {} pt, the largest size at which its lines fit the box", self.size)
        } else {
            format!("at {} pt", self.size)
        };
        super::cut_text::push_warning(out, format!("type layer {:?} (layer {}): {at}, the text {problem}", layer.name, id.0));
    }
}
