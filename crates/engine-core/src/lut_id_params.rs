//! Color Lookup by library id. Agents cannot name files (the automation interface refuses the
//! `file` param), so `lut` also takes the id `lut.library` lists, `Pack/Name.cube`. The id is
//! resolved here, where the session and its LUT library are, before the command's own params are
//! read: the LUT's text is handed on as the `data` and `fileName` params, which Color Lookup
//! already embeds in the layer. The document therefore never depends on the library, and
//! [`adjust_cmds::lookup_from_params`](crate::adjust_cmds::lookup_from_params) stays free of
//! session access.
//!
//! An id is only ever compared with the library's listing ([`LutLibrary::read_by_id`]); it is never
//! turned into a path. Anything the listing does not hold (including `..`, absolute paths and
//! backslashes) is refused here as an unknown look.

use serde_json::Value;

use crate::{EngineError, LutLibraryExt, Result, Session};
use photocraft_doc::{Adjustment, LayerContent};

/// The commands whose Color Lookup `lut` param may be a library id.
fn is_lookup_command(s: &Session, id: &str, p: &Value) -> bool {
    match id {
        "image.adjustments.colorLookup" | "layer.newAdjustmentLayer.colorLookup" => true,
        // Other adjustment kinds have no `lut` param, so only a Color Lookup layer is looked at.
        "layer.setAdjustment" => crate::commands::layer_param(s, p).ok().is_some_and(|layer| {
            s.active().and_then(|st| st.doc.layer(layer)).is_some_and(|l| matches!(l.content, LayerContent::Adjustment(Adjustment::ColorLookup { .. })))
        }),
        _ => false,
    }
}

/// An id that is neither a built-in look nor in the library (or there is no library).
fn unknown(id: &str) -> EngineError {
    let builtins: Vec<&str> = craft_cms::lutfile::BUILTIN.iter().map(|b| b.0).collect();
    EngineError::BadParams {
        cmd: "colorLookup".into(),
        msg: format!("unknown look `{id}` (built-ins: {}; or a LUT library id such as Pack/Name.cube, see lut.library)", builtins.join(", ")),
    }
}

/// `p` for command `id`, with a library id in `lut` replaced by the LUT's embedded text. It runs
/// before the params are checked against the command's schema, whose `lut` lists only the built-in
/// looks. Built-in looks, `"none"`, and `data` given as well come back unchanged; an id the library
/// does not list (or any id without a library) is an unknown look, and an installed LUT that cannot
/// be read is an error.
pub(crate) fn resolve(s: &Session, id: &str, mut p: Value) -> Result<Value> {
    let Some(lut) = p.get("lut").and_then(Value::as_str).map(str::to_string) else { return Ok(p) };
    let builtin = lut.is_empty() || lut == "none" || craft_cms::lutfile::BUILTIN.iter().any(|b| b.0 == lut);
    if builtin || p.get("data").and_then(Value::as_str).is_some() || !is_lookup_command(s, id, &p) {
        return Ok(p);
    }
    let found = match s.lut_library() {
        Some(lib) => lib.read_by_id(&lut).map_err(|msg| EngineError::BadParams { cmd: "colorLookup".into(), msg })?,
        None => None,
    };
    let Some((file_name, bytes)) = found else { return Err(unknown(&lut)) };
    // Text in another encoding (UTF-16, a Latin-1 comment) goes on as its bytes, so Color Lookup
    // decodes and embeds the file exactly as it does one it loads itself.
    let (data, encoding) = match String::from_utf8(bytes) {
        Ok(text) => (text, "text"),
        Err(e) => (photocraft_paint::tile::b64_encode(e.as_bytes()), "base64"),
    };
    if let Some(obj) = p.as_object_mut() {
        obj.remove("lut");
        obj.insert("data".into(), Value::String(data));
        obj.insert("dataEncoding".into(), encoding.into());
        obj.insert("fileName".into(), Value::String(file_name));
    }
    Ok(p)
}

/// [`resolve`] for params a command was given, without copying them when `lut` is not a string
/// (every command but a Color Lookup one): `None` means nothing to resolve.
pub(crate) fn resolved(s: &Session, id: &str, p: &Value) -> Result<Option<Value>> {
    if !p.get("lut").is_some_and(Value::is_string) {
        return Ok(None);
    }
    resolve(s, id, p.clone()).map(Some)
}

/// `run` (the params a command runs with) with the table `resolve` read into `resolved` in place of
/// the library id. Params that named no library LUT come back unchanged.
pub(crate) fn carry(resolved: Option<&Value>, mut run: Value) -> Value {
    let Some(resolved) = resolved else { return run };
    if let (Some(data), Some(obj)) = (resolved.get("data").filter(|_| resolved.get("lut").is_none() && run.get("lut").is_some()), run.as_object_mut()) {
        obj.remove("lut");
        obj.insert("data".into(), data.clone());
        for key in ["dataEncoding", "fileName"] {
            if let Some(value) = resolved.get(key) {
                obj.insert(key.into(), value.clone());
            }
        }
    }
    run
}

#[cfg(test)]
mod tests;
