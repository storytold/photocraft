//! `doc.readLayer` and `doc.readSelection`: read pixels out of any open document without
//! switching to it.
//!
//! An external tool (a panel that edits a layer elsewhere and puts the result back) needs a
//! layer's pixels and the selection's coverage. The control channel had no way to say "this
//! layer of document 2": `app.save` writes only the active document, and `layer.exportAs`
//! takes an ambient path that automation refuses. The tool had to build a temporary document,
//! activate it, save it and close it again, one request at a time, and the person watched
//! documents appear and vanish between frames.
//!
//! Both methods answer from the document's state alone: nothing becomes active, nothing is
//! recorded in history, and the PNG goes out through the automation write root like
//! `ui.screenshot` and `app.save`.

use photocraft_geom::Rect;

use super::params::{err, input_object, ok, uint_field};
use super::{ControlRequest, PhotocraftApp, Reply, Value, json};

/// A domain handler for `dispatch`: `Some` when it owns the request's method.
pub(super) fn pixel_methods(app: &mut PhotocraftApp, _ctx: &egui::Context, req: &ControlRequest) -> Option<Reply> {
    Some(match req.method.as_str() {
        "doc.readLayer" => read(app, &req.params, Read::Layer),
        "doc.readSelection" => read(app, &req.params, Read::Selection),
        _ => return None,
    })
}

#[derive(Clone, Copy)]
enum Read {
    Layer,
    Selection,
}

/// `{index?, layer?, x?, y?, width?, height?, path}` after validation.
struct Request {
    index: Option<usize>,
    layer: Option<u64>,
    area: Option<Rect>,
    path: String,
}

fn parse(p: &Value, read: Read) -> std::result::Result<Request, String> {
    let fields: &[&str] = match read {
        Read::Layer => &["index", "layer", "x", "y", "width", "height", "path"],
        Read::Selection => &["index", "x", "y", "width", "height", "path"],
    };
    let p = input_object(p, None, fields)?;
    let index = uint_field(&p, "index")?.map(|i| usize::try_from(i).map_err(|_| "index is too large".to_string())).transpose()?;
    let layer = uint_field(&p, "layer")?;
    let path = match p.get("path") {
        Some(Value::String(path)) if !path.is_empty() => path.clone(),
        Some(_) => return Err("`path` must be a non-empty string".into()),
        None => return Err("missing `path`".into()),
    };
    // A rectangle is all of x, y, width and height, or none of them (the whole canvas).
    let corner = |key: &str| -> std::result::Result<Option<i64>, String> {
        match p.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.as_i64().map(Some).ok_or_else(|| format!("{key} must be an integer")),
        }
    };
    let (x, y, w, h) = (corner("x")?, corner("y")?, corner("width")?, corner("height")?);
    let area = match (x, y, w, h) {
        (None, None, None, None) => None,
        (Some(x), Some(y), Some(w), Some(h)) => {
            let fits = |v: i64| i32::try_from(v).is_ok();
            if w <= 0 || h <= 0 || !fits(x) || !fits(y) || !fits(w) || !fits(h) || !fits(x + w) || !fits(y + h) {
                return Err("x, y, width and height must name a non-empty rectangle of 32-bit coordinates".into());
            }
            Some(Rect::from_xywh(x as i32, y as i32, w as u32, h as u32))
        }
        _ => return Err("a rectangle needs all of x, y, width and height".into()),
    };
    Ok(Request { index, layer, area, path })
}

fn read(app: &mut PhotocraftApp, p: &Value, kind: Read) -> Reply {
    let request = match parse(p, kind) {
        Ok(request) => request,
        Err(e) => return err(e),
    };
    let Some(i) = request.index.or_else(|| app.session.active_index()) else { return err("no document open") };
    let Some(state) = app.session.documents().get(i) else { return err(format!("no document at index {i}")) };
    let doc = &state.doc;
    let area = request.area.unwrap_or_else(|| doc.bounds());
    let read = match kind {
        Read::Layer => {
            let Some(id) = request.layer.map(photocraft_doc::LayerId).or(state.active_layer) else {
                return err("the document has no active layer; pass `layer`");
            };
            photocraft_engine::pixel_read::layer_png(doc, id, area)
        }
        Read::Selection => photocraft_engine::pixel_read::selection_png(doc, area),
    };
    let read = match read {
        Ok(read) => read,
        Err(e) => return err(e),
    };
    let written = match app.services.automation_write.as_mut() {
        Some(write) => write(&request.path, &read.png),
        None => Err("automation write authority is not configured".into()),
    };
    match written {
        Ok(()) => ok(json!({
            "path": request.path,
            "bytes": read.png.len(),
            "x": read.rect.x0,
            "y": read.rect.y0,
            "width": read.rect.width(),
            "height": read.rect.height(),
        })),
        Err(e) => err(e),
    }
}

#[cfg(test)]
mod tests;
