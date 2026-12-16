//! Type › Match Font… (#17510): ranks the fonts that look like the text inside a box of the
//! canvas, and applies the one chosen.
//!
//! `type.matchFont` without `font` runs the search of `photocraft_text::match_font` (#17511) on
//! the visible composite inside `box` and returns the ranked list; nothing changes. With `font` (a
//! listed row's "Family Style" name) it applies that face to every selected type layer, all
//! characters, as one "Set Character Style" state, and returns the family and style that become
//! the Type tool's default font (the desktop app sets its options bar from them). With no type
//! layer selected the document is left alone and only that default is returned.
//!
//! The desktop dialog runs the same search on a thread of its own while the box moves and
//! previews a row without touching the document; only OK sends the command, with `font`.

use photocraft_doc::Document;
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};
use photocraft_text::match_font::{FontMatch, MatchScript, recognize_fonts};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

pub const COMMAND: &str = "type.matchFont";
/// The history state OK adds, as the reference application names it.
pub const HISTORY_LABEL: &str = "Set Character Style";
/// The box's default share of the document's width and height, centred (measured: 80 % × 75 %).
pub const DEFAULT_WIDTH_SHARE: f64 = 0.8;
pub const DEFAULT_HEIGHT_SHARE: f64 = 0.75;
/// The narrowest and lowest the box gets: a side dragged past the opposite one stops here.
pub const MIN_BOX_SIDE: f64 = 6.0;
/// A box side longer than this is refused (no document is that large).
const MAX_BOX_SIDE: f64 = (1u32 << 20) as f64;
/// The longest `font` name accepted, in characters.
const MAX_FONT_CHARS: usize = 512;

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: COMMAND.into(), msg: msg.into() }
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

/// The box the dialog opens with on a `width` × `height` document: centred, 80 % of the width
/// and 75 % of the height, as `[x, y, w, h]` in document pixels.
pub fn default_box(width: u32, height: u32) -> [f64; 4] {
    let (w, h) = (f64::from(width), f64::from(height));
    let (bw, bh) = (w * DEFAULT_WIDTH_SHARE, h * DEFAULT_HEIGHT_SHARE);
    [(w - bw) / 2.0, (h - bh) / 2.0, bw, bh]
}

/// The whole pixels a box `[x, y, w, h]` covers.
pub fn box_rect(b: [f64; 4]) -> Rect {
    let [x, y, w, h] = b;
    Rect::new(x.floor() as i32, y.floor() as i32, (x + w).ceil() as i32, (y + h).ceil() as i32)
}

/// The `box` param: four finite numbers, a positive width and height, no side past
/// [`MAX_BOX_SIDE`]. `None` when it is left out.
fn box_param(p: &Value) -> Result<Option<[f64; 4]>> {
    let Some(v) = p.get("box") else { return Ok(None) };
    let a = v.as_array().filter(|a| a.len() == 4).ok_or_else(|| bad("`box` must be [x, y, w, h] in document pixels"))?;
    let mut out = [0.0; 4];
    for (slot, n) in out.iter_mut().zip(a) {
        *slot = n.as_f64().filter(|n| n.is_finite()).ok_or_else(|| bad("`box` values must be finite numbers"))?;
    }
    let [x, y, w, h] = out;
    if w <= 0.0 || h <= 0.0 {
        return Err(bad("`box` needs a width and height above 0"));
    }
    if [x.abs(), y.abs(), w, h, (x + w).abs(), (y + h).abs()].iter().any(|v| *v > MAX_BOX_SIDE) {
        return Err(bad(format!("`box` reaches past {MAX_BOX_SIDE} px")));
    }
    Ok(Some(out))
}

/// The `script` param, the dialog's Type Option.
fn script_param(p: &Value) -> Result<MatchScript> {
    match p.get("script") {
        None => Ok(MatchScript::Roman),
        Some(v) => match v.as_str() {
            Some("roman") => Ok(MatchScript::Roman),
            Some("japanese") => Ok(MatchScript::Japanese),
            _ => Err(bad("`script` must be \"roman\" or \"japanese\"")),
        },
    }
}

pub fn script_name(script: MatchScript) -> &'static str {
    match script {
        MatchScript::Roman => "roman",
        MatchScript::Japanese => "japanese",
    }
}

/// The `font` param: a row's name, trimmed, without control characters.
fn font_param(p: &Value) -> Result<Option<String>> {
    let Some(v) = p.get("font") else { return Ok(None) };
    let name = v.as_str().ok_or_else(|| bad("`font` must be a result's name, \"Family Style\""))?.trim();
    if name.is_empty() {
        return Err(bad("`font` is empty"));
    }
    if name.chars().count() > MAX_FONT_CHARS || name.chars().any(char::is_control) {
        return Err(bad("`font` is not a font name"));
    }
    Ok(Some(name.to_owned()))
}

/// A row's name as the list shows it: "Family Style", or the family alone for a face without a
/// style name.
pub fn row_name(m: &FontMatch) -> String {
    if m.style.trim().is_empty() { m.family.clone() } else { format!("{} {}", m.family, m.style) }
}

/// The installed family and style a row's name stands for: the longest installed family the name
/// starts with, and the rest as one of that family's faces or named instances. `None` when no
/// installed face has that name.
pub fn resolve_face(name: &str) -> Option<(String, String)> {
    let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    let mut best: Option<(String, String)> = None;
    for family in eng.fonts.families() {
        let style =
            if name == family { Some(String::new()) } else { name.strip_prefix(family.as_str()).and_then(|rest| rest.strip_prefix(' ')).map(str::to_owned) };
        if let Some(style) = style
            && best.as_ref().is_none_or(|(f, _)| family.len() > f.len())
        {
            best = Some((family, style));
        }
    }
    let (family, style) = best?;
    if style.is_empty() {
        return Some((family, style));
    }
    let known =
        eng.fonts.faces(&family).iter().any(|f| f.style.eq_ignore_ascii_case(&style) || f.instances.iter().any(|i| i.name.eq_ignore_ascii_case(&style)));
    known.then_some((family, style))
}

/// What the search reads for `area` of `doc`: the visible composite (hidden layers left out) of
/// the part of the box on the canvas, in the document's own format. Only the box is composited.
/// The dialog hands this to its background search.
pub fn sample(doc: &Document, area: Rect) -> Surface {
    let format = doc.pixel_format();
    let inside = area.intersect(&doc.bounds());
    if inside.is_empty() { Surface::new(format) } else { photocraft_compose::composite_to_surface(doc, inside, format, None) }
}

/// The ranked fonts for `area` of the active document's visible composite.
fn search(s: &Session, area: Rect, script: MatchScript) -> Result<Vec<FontMatch>> {
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let canvas = doc.bounds();
    let composite = sample(&doc, area);
    let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    recognize_fonts(&mut eng, &composite, canvas, area, script, &Interrupt::NONE).map_err(|e| EngineError::Other(e.to_string()))
}

fn match_font(s: &mut Session, p: &Value) -> Result<Value> {
    let given_box = box_param(p)?;
    let script = script_param(p)?;
    let font = font_param(p)?;
    let (width, height) = {
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        (doc.size.width, doc.size.height)
    };
    let b = given_box.unwrap_or_else(|| default_box(width, height));
    if let Some(name) = font {
        return apply(s, &name);
    }
    let found = search(s, box_rect(b), script)?;
    let favorites = super::font_library_cmds::favorite_fonts(s);
    let results: Vec<Value> = found
        .iter()
        .map(|m| {
            json!({
                "name": row_name(m),
                "family": m.family,
                "style": m.style,
                "postscriptName": m.postscript_name,
                "favorite": favorites.contains(&m.family),
            })
        })
        .collect();
    Ok(json!({"box": b, "script": script_name(script), "found": !results.is_empty(), "results": results}))
}

/// OK: the face named `name` on every selected type layer, as one state.
fn apply(s: &mut Session, name: &str) -> Result<Value> {
    let (family, style) = resolve_face(name).ok_or_else(|| bad(format!("no installed font is named \"{name}\"")))?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let layers: Vec<u64> = st
        .selected_layers()
        .iter()
        .filter(|id| st.doc.layer(**id).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Text(_))))
        .map(|id| id.0)
        .collect();
    if !layers.is_empty() {
        let props = if style.is_empty() { json!({"font": family}) } else { json!({"font": family, "fontStyle": style}) };
        super::type_cmds::with_text_targets(s, &json!({"layers": layers}), HISTORY_LABEL, |t, (a, b)| {
            super::type_cmds::style_range(t, a, b, &|st| {
                super::type_cmds::apply_char_props(st, &props);
            });
            Ok(())
        })?;
    }
    Ok(json!({"applied": {"name": name, "family": family, "style": style, "layers": layers}}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: COMMAND,
        label: "Match Font…",
        menu: &["Type"],
        shortcut: None,
        params: r##"{"box":[x,y,w,h]? (document px; default centred, 80 % of the width by 75 % of the height),"script":"roman|japanese"="roman" (the Type Option),"font":str? (a result's "name", "Family Style": apply it instead of searching)} → without "font": {"box","script","found":bool,"results":[{"name","family","style","postscriptName","favorite"}]} (at most 10, best first; nothing changes); with "font": {"applied":{"name","family","style","layers":[id,…]}} (every selected type layer gets the font as one "Set Character Style" state; family and style are the Type tool's new default font)"##,
        enabled: has_doc,
        run: match_font,
        journal: true,
    }]
}
