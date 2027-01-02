//! Reports paragraph text its box is too small for in the results of the type commands (#28290).

use photocraft_doc::{Document, LayerContent, LayerId, text::TextShape};
use photocraft_text::TextLayout;
use serde_json::{Value, json};

/// Adds `textCut` and a warning that names the layer to `out`, a type command's result about
/// layer `id`, when the layer's box hides some of its text. Text that fits adds nothing.
/// `laid` is the layer's layout, when the caller has it.
pub(crate) fn report(doc: &Document, id: LayerId, laid: Option<&TextLayout>, out: &mut Value) {
    if let Some((cut, warning)) = cut(doc, id, laid) {
        out["textCut"] = cut;
        push_warning(out, warning);
    }
}

/// Adds only the warning, for a further layer of a command whose result describes another one.
pub(crate) fn warn(doc: &Document, id: LayerId, out: &mut Value) {
    if let Some((_, warning)) = cut(doc, id, None) {
        push_warning(out, warning);
    }
}

pub(super) fn push_warning(out: &mut Value, warning: String) {
    match out.get_mut("warnings").and_then(Value::as_array_mut) {
        Some(list) => list.push(json!(warning)),
        None => out["warnings"] = json!([warning]),
    }
}

fn cut(doc: &Document, id: LayerId, laid: Option<&TextLayout>) -> Option<(Value, String)> {
    let layer = doc.layer(id)?;
    let LayerContent::Text(t) = &layer.content else { return None };
    let TextShape::Box { width, height, .. } = t.shape else { return None };
    let dpi = doc.resolution_dpi;
    let cut = {
        let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        match laid {
            Some(laid) => engine.cut_text(t, dpi, laid),
            None => {
                let laid = engine.layout(t, dpi);
                engine.cut_text(t, dpi, &laid)
            }
        }
    }?;
    let (key, side, has) = if cut.vertical { ("widthNeeded", "width", width) } else { ("heightNeeded", "height", height) };
    let mut report = json!({"drawn": cut.drawn, "characters": cut.characters});
    report[key] = json!(cut.needed as u64);
    let warning = format!(
        "type layer {:?} (layer {}): {} of {} characters fit its text box; the box needs a {side} of {} px and has {has}",
        layer.name, id.0, cut.drawn, cut.characters, cut.needed
    );
    Some((report, warning))
}
