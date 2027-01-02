//! Type › Match Font… (#17510): ranks the installed fonts by the text inside a box of the visible
//! composite (the recognition is `photocraft_text::match_font`, #17511) and applies a chosen face to
//! the selected type layers.
//!
//! One command does both, as the dialog does: without `font` it searches the box and lists the
//! ranked faces; with `font` (a listed row's "Family Style" name) it gives every selected type layer
//! that face as one "Set Character Style" state and reports the face, which the desktop app also
//! makes the Type tool's default font. With no type layer selected the document is left alone.

use std::sync::Mutex;

use photocraft_doc::text::CharStyle;
use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};
use photocraft_text::TextEngine;
use photocraft_text::match_font::{FontMatch, MatchScript, recognize_fonts};
use serde_json::{Map, Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

pub const COMMAND: &str = "type.matchFont";
/// The History name of an applied face, as in the reference application.
pub const APPLY_LABEL: &str = "Set Character Style";
/// The longest `font` name accepted, in characters.
const MAX_NAME_CHARS: usize = 512;
/// The farthest a box edge may lie from the canvas origin, in pixels (no document is that large).
const MAX_BOX_REACH: f64 = (1u32 << 20) as f64;
/// The default box's share of the document's width and height, centred (measured: 80 % × 75 %).
const DEFAULT_SHARE: (f64, f64) = (0.8, 0.75);

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: COMMAND.into(), msg: msg.into() }
}

/// The box a new Match Font opens with: centred, 80 % of the document's width and 75 % of its
/// height, as `[x, y, width, height]` in document pixels.
pub fn default_box(width: u32, height: u32) -> [f64; 4] {
    let (w, h) = (f64::from(width), f64::from(height));
    let (bw, bh) = (w * DEFAULT_SHARE.0, h * DEFAULT_SHARE.1);
    [(w - bw) / 2.0, (h - bh) / 2.0, bw, bh]
}

/// The pixels `[x, y, width, height]` covers: every pixel the box touches.
pub fn box_rect([x, y, w, h]: [f64; 4]) -> Rect {
    let clamp = |v: f64| v.clamp(-MAX_BOX_REACH, MAX_BOX_REACH) as i32;
    Rect::new(clamp(x.floor()), clamp(y.floor()), clamp((x + w).ceil()), clamp((y + h).ceil()))
}

/// The `box` param: four finite numbers, a positive width and height, inside the reach of any
/// document. `None` when absent.
pub fn parse_box(p: &Value) -> Result<Option<[f64; 4]>> {
    let Some(v) = p.get("box") else { return Ok(None) };
    let list = v.as_array().filter(|a| a.len() == 4).ok_or_else(|| bad("`box` must be [x, y, width, height]"))?;
    let mut out = [0.0; 4];
    for (slot, n) in out.iter_mut().zip(list) {
        *slot = n.as_f64().filter(|n| n.is_finite()).ok_or_else(|| bad("`box` must hold four finite numbers"))?;
    }
    let [x, y, w, h] = out;
    if w <= 0.0 || h <= 0.0 {
        return Err(bad("`box` needs a positive width and height"));
    }
    if [x, y, x + w, y + h].iter().any(|v| v.abs() > MAX_BOX_REACH) {
        return Err(bad(format!("`box` must stay within {MAX_BOX_REACH} pixels of the canvas")));
    }
    Ok(Some(out))
}

/// The Type Option a `script` name stands for.
pub fn script_of(name: &str) -> Option<MatchScript> {
    match name {
        "roman" => Some(MatchScript::Roman),
        "japanese" => Some(MatchScript::Japanese),
        _ => None,
    }
}

/// The `script` name of a Type Option.
pub fn script_name(script: MatchScript) -> &'static str {
    match script {
        MatchScript::Roman => "roman",
        MatchScript::Japanese => "japanese",
    }
}

fn parse_script(p: &Value) -> Result<MatchScript> {
    match p.get("script") {
        None => Ok(MatchScript::default()),
        Some(v) => v.as_str().and_then(script_of).ok_or_else(|| bad("`script` must be \"roman\" or \"japanese\"")),
    }
}

/// A result row's name: "Family Style".
pub fn row_name(family: &str, style: &str) -> String {
    if style.is_empty() { family.to_string() } else { format!("{family} {style}") }
}

/// The visible composite of `doc` inside `area`, over white, as the search reads it. Hidden layers
/// are left out, as on screen.
pub fn search_composite(doc: &Document, area: Rect) -> Surface {
    let area = area.intersect(&doc.bounds());
    if area.is_empty() {
        return Surface::new(photocraft_color::PixelFormat::RGBA8);
    }
    photocraft_compose::composite_to_surface(doc, area, photocraft_color::PixelFormat::RGBA8, Some([1.0; 3]))
}

/// The ranked faces of `engine` for `area` of the active document, best first (none when the box holds no text).
fn search(s: &Session, engine: &Mutex<TextEngine>, area: [f64; 4], script: MatchScript) -> Result<Vec<FontMatch>> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let rect = box_rect(area);
    // Composited before the text engine is locked: drawing type layers may need it.
    let composite = search_composite(doc, rect);
    let mut engine = engine.lock().unwrap_or_else(|e| e.into_inner());
    recognize_fonts(&mut engine, &composite, doc.bounds(), rect, script, &Interrupt::NONE).map_err(|e| EngineError::Other(e.to_string()))
}

/// One result row as the command lists it; `favorite` reads the same favourites as
/// `type.font.favorite` (by family).
pub fn row_json(m: &FontMatch, favorites: &[String]) -> Value {
    json!({
        "name": row_name(&m.family, &m.style),
        "family": m.family,
        "style": m.style,
        "postscriptName": m.postscript_name,
        "favorite": favorites.contains(&m.family),
    })
}

/// An installed face a row name stands for: the character keys that give a layer that face.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub family: String,
    /// The row's style: the face's style name, or a variable face's named instance.
    pub style: String,
    /// `type.setStyle`'s character keys for the face.
    pub props: Value,
}

/// The installed face (or named instance of a variable face) whose row name is `name`.
pub fn resolve_face(engine: &mut TextEngine, name: &str) -> Option<Face> {
    let families = engine.fonts.families();
    // Longer family names first, so "Inter Display Bold" is not read as "Inter" + "Display Bold".
    let mut owners: Vec<&String> =
        families.iter().filter(|f| name == f.as_str() || name.strip_prefix(f.as_str()).is_some_and(|rest| rest.starts_with(' '))).collect();
    owners.sort_by_key(|f| std::cmp::Reverse(f.len()));
    for family in owners {
        for face in engine.fonts.faces(family) {
            if face.instances.is_empty() {
                if row_name(&face.family, &face.style) == name {
                    return Some(Face { family: face.family.clone(), style: face.style.clone(), props: json!({"font": face.family, "fontStyle": face.style}) });
                }
                continue;
            }
            for (i, instance) in face.instances.iter().enumerate() {
                if row_name(&face.family, &instance.name) == name {
                    let axes: Map<String, Value> = instance.coordinates.iter().map(|(tag, v)| (String::from_utf8_lossy(tag).into_owned(), json!(v))).collect();
                    // The instance's own PostScript name selects it: the variable face's style and
                    // name can belong to another face of the family too (a static Regular), which
                    // would draw every instance at that face's weight.
                    let mut props = json!({"font": face.family, "fontStyle": instance.name, "variations": axes});
                    // An italic face's instances are italic even when their names do not say so
                    // ("Light" of a variable Italic face).
                    if face.italic {
                        props["italic"] = json!(true);
                    }
                    if let Some(Some(ps)) = face.instance_postscript_names.get(i) {
                        props["postscriptName"] = json!(ps);
                    }
                    return Some(Face { family: face.family.clone(), style: instance.name.clone(), props });
                }
            }
        }
    }
    None
}

/// The selected type layers of the active document (none when no type layer is selected).
pub fn selected_type_layers(s: &Session) -> Vec<LayerId> {
    let Some(st) = s.active() else { return Vec::new() };
    let mut out = Vec::new();
    for id in st.selected_layers() {
        if matches!(st.doc.layer(*id).map(|l| &l.content), Some(LayerContent::Text(_))) && !out.contains(id) {
            out.push(*id);
        }
    }
    out
}

/// Gives every selected type layer the character keys `props` over its whole text, as one
/// "Set Character Style" state. Returns the layers changed; none (and no state) without a
/// selected type layer.
pub fn apply_props(s: &mut Session, props: &Value) -> Result<Vec<LayerId>> {
    let layers = selected_type_layers(s);
    if layers.is_empty() {
        return Ok(layers);
    }
    let targets = json!({"layers": layers.iter().map(|id| id.0).collect::<Vec<_>>()});
    crate::type_cmds::with_text_targets(s, &targets, APPLY_LABEL, |t, (a, b)| {
        crate::type_cmds::style_range(t, a, b, &|st: &mut CharStyle| {
            crate::type_cmds::apply_char_props(st, props);
        });
        Ok(())
    })
}

/// The `font` param: a row name without control characters.
fn font_param(p: &Value) -> Result<Option<String>> {
    let Some(v) = p.get("font") else { return Ok(None) };
    let name = v.as_str().ok_or_else(|| bad("`font` must be a result's name"))?.trim();
    if name.is_empty() {
        return Err(bad("`font` is empty"));
    }
    if name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(bad("`font` is not a font name"));
    }
    Ok(Some(name.to_string()))
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    run_in(s, photocraft_text::shared(), p)
}

/// The command, searching and looking up names among the faces of `engine`: a test takes a few, as a search of all
/// takes seconds.
pub(crate) fn run_in(s: &mut Session, engine: &Mutex<TextEngine>, p: &Value) -> Result<Value> {
    if !p.is_null() && !p.is_object() {
        return Err(bad("params must be an object"));
    }
    let area = parse_box(p)?;
    let script = parse_script(p)?;
    if let Some(name) = font_param(p)? {
        if s.active().is_none() {
            return Err(EngineError::NoDocument);
        }
        let face = {
            let mut engine = engine.lock().unwrap_or_else(|e| e.into_inner());
            resolve_face(&mut engine, &name)
        };
        let face = face.ok_or_else(|| bad(format!("no installed font is named \"{name}\"")))?;
        let layers = apply_props(s, &face.props)?;
        return Ok(json!({
            "applied": {"name": row_name(&face.family, &face.style), "family": face.family, "style": face.style},
            "layers": layers.iter().map(|id| id.0).collect::<Vec<_>>(),
        }));
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let area = area.unwrap_or_else(|| default_box(st.doc.size.width, st.doc.size.height));
    let found = search(s, engine, area, script)?;
    let favorites = crate::font_library_cmds::favorite_fonts(s);
    let results: Vec<Value> = found.iter().map(|m| row_json(m, &favorites)).collect();
    Ok(json!({"box": area, "script": script_name(script), "found": !results.is_empty(), "results": results}))
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: COMMAND,
        label: "Match Font…",
        menu: &["Type"],
        shortcut: None,
        params: r#"{"box":[x,y,width,height]? (document px; default centred, 80 % × 75 % of the canvas),"script":"roman|japanese"="roman" (Type Option),"font":str? (a result's "Family Style" name: apply it instead of searching)} → without font: box, script, found, results:[{name, family, style, postscriptName, favorite}] (best first, at most 10; none when the box holds no text); with font: applied:{name, family, style}, layers (the selected type layers, one "Set Character Style" state; none and no state without one)"#,
        enabled: has_doc,
        run,
        journal: true,
    }]
}
