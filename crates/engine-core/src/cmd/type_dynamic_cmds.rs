//! Dynamic Text on a type layer: the Block layout, which sizes every line to span the text box
//! (`photocraft_text` lays it out), its word and line spacing, and switching it off. The layer
//! keeps its text and its own type sizes throughout.

use photocraft_doc::text::{DynamicLayout, DynamicText, Orientation, TextShape};
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, layer_param};
use crate::type_extra_cmds::{active_text, point_to_box, with_text};
use crate::{EngineError, Result, Session};

/// The precondition of the Dynamic Text command `id` for a call that names its layer: it is judged on
/// that layer, whatever is active or selected. `None` for other calls.
pub(crate) fn enabled_for_layer(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    p.get("layer").filter(|v| !v.is_null())?;
    let t = || editable_text(s, layer_param(s, p).map_err(|e| e.to_string())?);
    Some(match id {
        "type.dynamicText.block" => t().and_then(has_block_shape),
        "type.dynamicText.off" => t().and_then(is_dynamic_text),
        "type.dynamicText.set" => t().and_then(is_block_text),
        _ => return None,
    })
}

/// One type layer is selected and it can be edited.
fn one_text(s: &Session) -> std::result::Result<&TextLayer, String> {
    active_text(s)?;
    let d = s.active().ok_or("no document open")?;
    let several = d.selected_layers().iter().filter(|id| d.doc.layer(**id).is_some_and(|l| matches!(l.content, LayerContent::Text(_)))).count() > 1;
    if several {
        return Err("select one type layer".into());
    }
    editable_text(s, d.active_layer.ok_or("no layer is selected")?)
}

/// Layer `id` is type and it can be edited.
fn editable_text(s: &Session, id: LayerId) -> std::result::Result<&TextLayer, String> {
    let d = s.active().ok_or("no document open")?;
    let Some(LayerContent::Text(t)) = d.doc.layer(id).map(|l| &l.content) else { return Err("the layer is not a type layer".into()) };
    if d.doc.effective_locks(id).all {
        return Err("the layer is locked".into());
    }
    Ok(t)
}

fn can_be_block(s: &Session) -> std::result::Result<(), String> {
    has_block_shape(one_text(s)?)
}

fn has_block_shape(t: &TextLayer) -> std::result::Result<(), String> {
    match t.shape {
        TextShape::Path { .. } => Err("release the type layer from its path first".into()),
        _ => Ok(()),
    }
}

fn is_dynamic(s: &Session) -> std::result::Result<(), String> {
    is_dynamic_text(one_text(s)?)
}

fn is_dynamic_text(t: &TextLayer) -> std::result::Result<(), String> {
    t.dynamic.map(|_| ()).ok_or_else(|| "the type layer is not Dynamic Text".into())
}

fn is_block(s: &Session) -> std::result::Result<(), String> {
    is_block_text(one_text(s)?)
}

fn is_block_text(t: &TextLayer) -> std::result::Result<(), String> {
    block_of(t).map(|_| ()).ok_or_else(|| "the type layer is not Dynamic Text in the Block layout".into())
}

fn block_of(t: &TextLayer) -> Option<DynamicText> {
    t.dynamic.filter(|d| d.layout == DynamicLayout::Block)
}

/// Makes `t` ordinary type again. Its saved type record has to say so as well: a layer without a
/// layout takes the one its record holds (`restore_dynamic_text`).
pub(crate) fn turn_off(t: &mut TextLayer, dpi: f32) {
    t.dynamic = None;
    if t.psd_raw.is_some() {
        t.psd_raw = photocraft_text::psd::build_tysh(t, dpi, None).map(std::sync::Arc::new);
    }
}

fn state(t: &TextLayer) -> Value {
    match t.dynamic {
        // Percent, as the command takes them, without the binary noise of the stored fraction.
        Some(d) if d.layout == DynamicLayout::Block => {
            let percent = |v: f32| (f64::from(v) * 1e4).round() / 1e2;
            json!({"dynamicText": "block", "wordSpacing": percent(d.word_spacing), "lineSpacing": percent(d.line_spacing)})
        }
        Some(d) => json!({"dynamicText": format!("{:?}", d.layout).to_lowercase()}),
        None => json!({"dynamicText": "off"}),
    }
}

/// The type layer a command names.
fn text_param<'a>(s: &'a Session, p: &Value) -> Result<&'a TextLayer> {
    let id = layer_param(s, p)?;
    match s.active().and_then(|d| d.doc.layer(id)).map(|l| &l.content) {
        Some(LayerContent::Text(t)) => Ok(t),
        Some(_) => Err(EngineError::Other("the layer is not a type layer".into())),
        None => Err(EngineError::NoLayer(id)),
    }
}

fn block(s: &mut Session, p: &Value) -> Result<Value> {
    let t = text_param(s, p)?;
    if block_of(t).is_some() && matches!(t.shape, TextShape::Box { .. } | TextShape::Area { .. }) {
        // Already laid out so: nothing to undo. (A file can hold a Block layer without a box.)
        return Ok(state(t));
    }
    with_text(s, p, "Convert to Dynamic Text Block", |t, dpi| {
        match t.shape {
            TextShape::Path { .. } => return Err(EngineError::Other("release the type layer from its path first".into())),
            TextShape::Point => {
                point_to_box(t, dpi, false);
            }
            TextShape::Box { .. } | TextShape::Area { .. } => {}
        }
        // A Block layer a file holds without a box (point text) keeps the spacing it came with.
        t.dynamic = Some(block_of(t).unwrap_or_else(|| DynamicText::new(DynamicLayout::Block)));
        Ok(state(t))
    })
}

fn off(s: &mut Session, p: &Value) -> Result<Value> {
    let t = text_param(s, p)?;
    if t.dynamic.is_none() {
        return Ok(state(t));
    }
    with_text(s, p, "Turn Off Dynamic Text", |t, dpi| {
        turn_off(t, dpi);
        Ok(state(t))
    })
}

/// `key` as a percentage in `range`, as the fraction the layer stores; `None` when it is absent.
fn percent(p: &Value, key: &str, range: [f32; 2]) -> Result<Option<f32>> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    let [min, max] = range.map(|v| f64::from(v) * 100.0);
    match v.as_f64() {
        Some(n) if (min..=max).contains(&n) => Ok(Some((n / 100.0) as f32)),
        _ => Err(EngineError::BadParams { cmd: "type.dynamicText.set".into(), msg: format!("{key} must be a number from {min} to {max} (percent)") }),
    }
}

/// The spacings `type.dynamicText.set` is given (as fractions) and the History label for them.
fn spacing_params(p: &Value) -> Result<(Option<f32>, Option<f32>, &'static str)> {
    let word = percent(p, "wordSpacing", [DynamicText::WORD_SPACING_MIN, DynamicText::WORD_SPACING_MAX])?;
    let line = percent(p, "lineSpacing", [DynamicText::LINE_SPACING_MIN, DynamicText::LINE_SPACING_MAX])?;
    let label = match (word, line) {
        (Some(_), None) => "Set Dynamic Text Word Spacing",
        (None, Some(_)) => "Set Dynamic Text Line Spacing",
        (Some(_), Some(_)) => "Set Dynamic Text Spacing",
        (None, None) => return Err(EngineError::BadParams { cmd: "type.dynamicText.set".into(), msg: "give wordSpacing or lineSpacing".into() }),
    };
    Ok((word, line, label))
}

/// The `check_params` hook: a spacing request that cannot run is refused before a floating selection drops.
pub(crate) fn check_params(_: &Session, id: &str, p: &Value) -> Result<()> {
    if id == "type.dynamicText.set" { spacing_params(p).map(|_| ()) } else { Ok(()) }
}

/// Changes the spacing of a Block layer. The lines keep their words and span the box; the box
/// becomes as tall (vertical type: as wide) as they need, and the result says `boxResized`. Type
/// in a shape keeps the shape and is fitted into it again.
fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let (word, line, label) = spacing_params(p)?;
    let t = text_param(s, p)?;
    let Some(now) = block_of(t) else { return Err(EngineError::Other("the type layer is not Dynamic Text in the Block layout".into())) };
    let next = DynamicText { word_spacing: word.unwrap_or(now.word_spacing), line_spacing: line.unwrap_or(now.line_spacing), ..now };
    let result = |t: &TextLayer, resized: bool| {
        let mut r = state(t);
        r["boxResized"] = json!(resized);
        r
    };
    if next == now {
        return Ok(result(t, false));
    }
    with_text(s, p, label, |t, dpi| {
        let boxed = matches!(t.shape, TextShape::Box { .. });
        let measure = || photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner).block_extent(t, next, dpi);
        let extent = boxed.then(measure).flatten().filter(|e| e.is_finite());
        let mut resized = false;
        if let (Some(extent), TextShape::Box { x, width, height, .. }) = (extent, &mut t.shape) {
            let extent = extent.max(1.0);
            let size = if t.orientation == Orientation::Vertical { *width } else { *height };
            resized = (size - extent).abs() > 0.01;
            if !resized {
                // The box fits already and stays as it is stored.
            } else if t.orientation == Orientation::Vertical {
                // The first column stays at the box's right edge.
                *x += *width - extent;
                *width = extent;
            } else {
                *height = extent;
            }
        }
        t.dynamic = Some(next);
        Ok(result(t, resized))
    })
}

pub fn specs() -> Vec<CommandSpec> {
    const LP: &str = r##"{"layer":id?}"##;
    let spec = |id, label, menu, params, enabled, run| CommandSpec { id, label, menu, shortcut: None, params, enabled, run, journal: true };
    vec![
        spec("type.dynamicText.block", "Block", &["Type", "Convert to Dynamic Text"], LP, can_be_block, block),
        spec("type.dynamicText.off", "Turn Off Dynamic Text", &[], LP, is_dynamic, off),
        spec(
            "type.dynamicText.set",
            "Dynamic Text Spacing",
            &[],
            r##"{"layer":id?,"wordSpacing":0..300? (percent; 100 is the font's own word space),"lineSpacing":0..200? (percent of the line above; 25 on a new conversion)} (Block layout only; a text box becomes as tall as the block needs, and boxResized in the result says so; type in a shape is fitted into the shape again)"##,
            is_block,
            set,
        ),
    ]
}
