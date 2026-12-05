//! The Layers panel row menu's Copy Shape Attributes and Paste Shape Attributes (#18487), as
//! measured in the reference application:
//! - Copy takes one shape layer's fill and its whole stroke (on or off, width, alignment, caps,
//!   joins, dashes, colour, opacity); a layer without a stroke copies "no stroke". It adds no
//!   history step and is offered only while one layer is selected.
//! - Paste puts them on every selected shape layer in one history step, named as the reference
//!   names it. Each target keeps its path, live shape, Align Edges and layer opacity; pasting "no
//!   stroke" removes the target's stroke.
//!
//! A selection with other layers than shape layers in it was not measured: Paste is off there.

use photocraft_doc::{Fill, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::vector_cmds::{layer_id, refresh_shape};
use crate::{EngineError, Result, Session};

pub const COPY: &str = "layer.copyShapeAttributes";
pub const PASTE: &str = "layer.pasteShapeAttributes";

/// The history step a paste makes, the reference application's name for it.
const PASTE_STEP: &str = "Set Shape Layer Fill";

fn is_shape(s: &Session, id: LayerId) -> bool {
    s.active().and_then(|d| d.doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Shape(_)))
}

fn copy_enabled(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.selected_layers().len() > 1 {
        return Err("more than one layer is selected".into());
    }
    let id = d.active_layer.ok_or("no active layer")?;
    if is_shape(s, id) { Ok(()) } else { Err("the active layer is not a shape layer".into()) }
}

/// The layers a paste changes: `layer`, or every selected layer.
fn paste_targets(s: &Session, p: &Value) -> Result<Vec<LayerId>> {
    if p.get("layer").is_some_and(|v| !v.is_null()) {
        return Ok(vec![layer_id(s, p)?]);
    }
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let ids = d.selected_layers().to_vec();
    if ids.is_empty() { Err(EngineError::Other("no layer selected".into())) } else { Ok(ids) }
}

fn paste_enabled(s: &Session) -> std::result::Result<(), String> {
    if s.shape_attributes_clipboard.is_none() {
        return Err("no shape attributes have been copied".into());
    }
    let ids = paste_targets(s, &json!({})).map_err(|e| e.to_string())?;
    if ids.iter().all(|id| is_shape(s, *id)) { Ok(()) } else { Err("a selected layer is not a shape layer".into()) }
}

fn copy(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_id(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let l = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let LayerContent::Shape(shape) = &l.content else {
        return Err(EngineError::Other(format!("layer {} is {} {} layer, not a shape layer", id.0, l.content.article(), l.content.kind_name())));
    };
    s.shape_attributes_clipboard = Some((shape.fill.clone(), shape.stroke.clone()));
    Ok(Value::Null)
}

fn paste(s: &mut Session, p: &Value) -> Result<Value> {
    let (fill, stroke) = s.shape_attributes_clipboard.clone().ok_or_else(|| EngineError::Other("no shape attributes have been copied".into()))?;
    let ids = paste_targets(s, p)?;
    {
        let d = s.active().ok_or(EngineError::NoDocument)?;
        for &id in &ids {
            let l = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            if !matches!(l.content, LayerContent::Shape(_)) {
                return Err(EngineError::Other(format!("layer {} is {} {} layer, not a shape layer", id.0, l.content.article(), l.content.kind_name())));
            }
            let locks = d.doc.effective_locks(id);
            if locks.all || locks.pixels {
                return Err(EngineError::Other(format!("shape layer {} is locked", id.0)));
            }
        }
    }
    s.edit(PASTE_STEP, |doc, _| {
        for &id in &ids {
            let path = doc.path_of(id).ok_or(EngineError::NoLayer(id))?;
            let l = doc.layer_at_mut(&path).ok_or(EngineError::NoLayer(id))?;
            // Taken out while the document renders it, then put back.
            let LayerContent::Shape(mut shape) = std::mem::replace(&mut l.content, LayerContent::Fill(Fill::Solid(photocraft_color::Color::BLACK))) else {
                return Err(EngineError::NoLayer(id));
            };
            shape.fill = fill.clone();
            shape.stroke = stroke.clone();
            refresh_shape(doc, &mut shape);
            doc.layer_at_mut(&path).ok_or(EngineError::NoLayer(id))?.content = LayerContent::Shape(shape);
        }
        Ok(())
    })?;
    Ok(json!({ "layers": ids.iter().map(|id| id.0).collect::<Vec<_>>() }))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: COPY,
            label: "Copy Shape Attributes",
            menu: &[],
            shortcut: None,
            params: r#"{"layer":id?} (no layer: the active shape layer) copies its fill and stroke for Paste Shape Attributes"#,
            enabled: copy_enabled,
            run: copy,
            journal: true,
        },
        CommandSpec {
            id: PASTE,
            label: "Paste Shape Attributes",
            menu: &[],
            shortcut: None,
            params: r#"{"layer":id?} (no layer: every selected layer, all shape layers) → {"layers": [id…]}; puts the copied fill and stroke on them in one step"#,
            enabled: paste_enabled,
            run: paste,
            journal: true,
        },
    ]
}
