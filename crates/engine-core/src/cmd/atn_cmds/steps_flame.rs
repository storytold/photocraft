//! The reference application's scripted Render filters record one event (`decoRenderFlame`
//! for Flame) whose `decoScriptParameters` text holds every dialog value, for example
//! `({mFlameType:2, lines:10, …, flameColor:[1, 0.43137254901961, 0.10980392156863]})` (#30317).
//!
//! The text is read here as plain data, never run: numbers, `true`/`false` and lists only, with
//! length, depth and count limits. Anything else (another value kind, text after the closing
//! bracket) leaves the step unsupported. The recorded descriptor is kept with the step, so the
//! script path in `decoScriptFile` (never opened) and the key order are written back as imported.
//! [`deco_script`] and [`Script`] do not know about Flame, so other scripted events can reuse them.

use super::descriptors::trimmed;
use super::events::pixel_target;
use super::fields::{Mapped, step};
use super::{D, Descriptor, Map, UnicodeString, Value, json};

const CMD: &str = "filter.render.flame";
/// The key an imported Flame step keeps its recorded descriptor under (base64).
pub const SOURCE: &str = "__atnFlame";

/// Longest parameter text read, in UTF-16 units (the measured default text has about 300).
pub(super) const MAX_SCRIPT_UNITS: usize = 4096;
/// Deepest list nesting below the outer object (`flameColor` needs one level).
const MAX_DEPTH: usize = 4;
/// Most keys in the text and most items in one list.
const MAX_ITEMS: usize = 64;
/// Longest key or number.
const MAX_TOKEN: usize = 64;
/// Longest recorded script path kept.
const MAX_PATH_BYTES: usize = 4096;
/// Largest recorded descriptor kept with a step.
pub(super) const MAX_DESCRIPTOR_BYTES: usize = 16 * 1024;

const DECO_KEYS: [&str; 5] = ["Usng", "Opct", "Md  ", "decoScriptFile", "decoScriptParameters"];

/// Each descriptor key exactly once, and no other key.
fn exact_keys(d: &Descriptor, keys: &[&str]) -> bool {
    d.items.len() == keys.len() && keys.iter().all(|k| d.items.iter().filter(|(id, _)| id.is(k)).count() == 1)
}

fn enumerated(v: Option<&D>, ty: &str, value: &str) -> bool {
    matches!(v, Some(D::Enumerated { type_id, value: v }) if trimmed(type_id) == ty && trimmed(v) == value)
}

/// The parameter text of a scripted Render step, when the descriptor holds the measured fixed
/// values (`Usng` pattern, 100 % opacity, Normal mode), a script path and nothing else.
pub(super) fn deco_script(d: &Descriptor) -> Option<String> {
    if !exact_keys(d, &DECO_KEYS)
        || !enumerated(d.get("Usng"), "FlCn", "Ptrn")
        || !enumerated(d.get("Md  "), "BlnM", "normal")
        || !matches!(d.get("Opct"), Some(D::UnitFloat { unit, value }) if unit == b"#Prc" && *value == 100.0)
    {
        return None;
    }
    match d.get("decoScriptFile")? {
        D::Path(b) if b.len() <= MAX_PATH_BYTES => {}
        D::Text(t) if t.0.len() <= MAX_PATH_BYTES => {}
        _ => return None,
    }
    let D::Text(t) = d.get("decoScriptParameters")? else { return None };
    if t.0.len() > MAX_SCRIPT_UNITS + 1 {
        return None;
    }
    let units = t.0.strip_suffix(&[0]).unwrap_or(&t.0);
    if units.contains(&0) {
        return None;
    }
    String::from_utf16(units).ok()
}

/// `d` with another parameter text, keeping every other item, the item order and the text's
/// trailing NUL as recorded.
fn with_script(d: &Descriptor, text: &str) -> Descriptor {
    let mut out = d.clone();
    for (key, value) in &mut out.items {
        if key.is("decoScriptParameters") {
            let nul = matches!(value, D::Text(old) if old.0.last() == Some(&0));
            let mut units: Vec<u16> = text.encode_utf16().collect();
            if nul {
                units.push(0);
            }
            *value = D::Text(UnicodeString(units));
        }
    }
    out
}

// ------------------------------------------------------------------ the parameter text

/// A value in the parameter text.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Item {
    Number(f64),
    Bool(bool),
    List(Vec<Item>),
}

/// One `key:value` of the text; `span` is the value's byte range in [`Script::text`].
#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub(super) key: String,
    pub(super) value: Item,
    span: (usize, usize),
}

/// A parsed `({key:value, …})` text.
#[derive(Clone, Debug)]
pub(super) struct Script {
    text: String,
    pub(super) entries: Vec<Entry>,
}

struct Cursor<'a> {
    b: &'a [u8],
    i: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn ws(&mut self) {
        while self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        (self.peek()? == c).then(|| self.i += 1)
    }

    fn token(&mut self, ok: impl Fn(u8) -> bool) -> Option<&str> {
        let start = self.i;
        while self.peek().is_some_and(&ok) {
            self.i += 1;
        }
        let token = self.b.get(start..self.i)?;
        if token.is_empty() || token.len() > MAX_TOKEN {
            return None;
        }
        std::str::from_utf8(token).ok()
    }

    fn value(&mut self, depth: usize) -> Option<Item> {
        match self.peek()? {
            b'[' => {
                if depth >= MAX_DEPTH {
                    return None;
                }
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.eat(b']').is_some() {
                    return Some(Item::List(items));
                }
                loop {
                    if items.len() >= MAX_ITEMS {
                        return None;
                    }
                    self.ws();
                    items.push(self.value(depth + 1)?);
                    self.ws();
                    if self.eat(b']').is_some() {
                        return Some(Item::List(items));
                    }
                    self.eat(b',')?;
                }
            }
            b't' | b'f' => match self.token(|c| c.is_ascii_lowercase())? {
                "true" => Some(Item::Bool(true)),
                "false" => Some(Item::Bool(false)),
                _ => None,
            },
            b'-' | b'0'..=b'9' => {
                let token = self.token(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.' | b'e' | b'E'))?;
                let digits = token.strip_prefix('-').unwrap_or(token);
                if !digits.starts_with(|c: char| c.is_ascii_digit()) {
                    return None;
                }
                token.parse::<f64>().ok().filter(|n| n.is_finite()).map(Item::Number)
            }
            _ => None,
        }
    }
}

/// Parse a parameter text. `None` for anything but `({key:value, …})` with numbers, booleans and
/// lists of them, for a text over [`MAX_SCRIPT_UNITS`], for lists deeper than the limit, and for
/// anything before the opening or after the closing bracket.
pub(super) fn parse(text: &str) -> Option<Script> {
    if !text.is_ascii() || text.len() > MAX_SCRIPT_UNITS {
        return None;
    }
    let mut c = Cursor { b: text.as_bytes(), i: 0 };
    c.eat(b'(')?;
    c.ws();
    c.eat(b'{')?;
    let mut entries = Vec::new();
    c.ws();
    if c.eat(b'}').is_none() {
        loop {
            if entries.len() >= MAX_ITEMS {
                return None;
            }
            c.ws();
            let key = c.token(|ch| ch.is_ascii_alphanumeric() || ch == b'_')?.to_string();
            if key.starts_with(|ch: char| ch.is_ascii_digit()) {
                return None;
            }
            c.ws();
            c.eat(b':')?;
            c.ws();
            let start = c.i;
            let value = c.value(0)?;
            entries.push(Entry { key, value, span: (start, c.i) });
            c.ws();
            if c.eat(b'}').is_some() {
                break;
            }
            c.eat(b',')?;
        }
    }
    c.ws();
    c.eat(b')')?;
    (c.i == text.len()).then(|| Script { text: text.to_string(), entries })
}

impl Script {
    pub(super) fn get(&self, key: &str) -> Option<&Item> {
        self.entries.iter().find(|e| e.key == key).map(|e| &e.value)
    }

    /// Each of `keys` exactly once, and no other key.
    pub(super) fn has_exactly(&self, keys: &[&str]) -> bool {
        self.entries.len() == keys.len() && keys.iter().all(|k| self.entries.iter().filter(|e| e.key == *k).count() == 1)
    }

    /// The text with the values of the given entries (by index) replaced, everything else as read.
    pub(super) fn replaced(&self, values: &[(usize, String)]) -> Option<String> {
        let mut out = String::with_capacity(self.text.len());
        let mut at = 0;
        for (i, e) in self.entries.iter().enumerate() {
            let Some((_, new)) = values.iter().find(|(j, _)| *j == i) else { continue };
            out.push_str(self.text.get(at..e.span.0)?);
            out.push_str(new);
            at = e.span.1;
        }
        out.push_str(self.text.get(at..)?);
        Some(out)
    }
}

// ------------------------------------------------------------------ Flame

/// `mFlameType` from 0, in the reference application's order, by PhotoCraft id (its own list
/// has another order, so a position there must never be used).
const FLAME_TYPES: &[&str] = &[
    "oneFlameAlongPath",
    "multipleFlamesAlongPath",
    "multipleFlamesOneDirection",
    "multipleFlamesPathDirections",
    "multipleFlamesVariousAngle",
    "candleLight",
];
const QUALITY: &[&str] = &["draft", "low", "medium", "high", "fine"];
const STYLES: &[&str] = &["normal", "violent", "flat"];
const SHAPES: &[&str] = &["parallel", "toCenter", "spread", "oval", "pointed"];

#[derive(Clone, Copy)]
enum Kind {
    /// A number in a closed range.
    Num(f64, f64),
    /// An index from 0 into PhotoCraft ids.
    Choice(&'static [&'static str]),
    Bool,
    /// `[r, g, b]` from 0 to 1 ↔ `#rrggbb`.
    Color,
    /// A value PhotoCraft has no setting for: only this one plays the same (`arrange`, #30279).
    Fixed(f64),
}

/// Text key, PhotoCraft param (empty for [`Kind::Fixed`]), kind.
const FIELDS: &[(&str, &str, Kind)] = &[
    ("mFlameType", "flameType", Kind::Choice(FLAME_TYPES)),
    ("lines", "flameLines", Kind::Num(1.0, 100.0)),
    ("quality", "quality", Kind::Choice(QUALITY)),
    ("randShape", "randomizeShapes", Kind::Bool),
    ("arrange", "", Kind::Fixed(1.0)),
    ("fLength1", "length", Kind::Num(1.0, 1000.0)),
    ("width", "width", Kind::Num(1.0, 1000.0)),
    ("interval", "interval", Kind::Num(1.0, 1000.0)),
    ("adjustInterval", "adjustIntervalForLoops", Kind::Bool),
    ("angle", "angle", Kind::Num(-180.0, 180.0)),
    ("shape", "flameShape", Kind::Choice(SHAPES)),
    ("turbulent", "turbulent", Kind::Num(0.0, 100.0)),
    ("customFlameColor", "useCustomColor", Kind::Bool),
    ("jag", "jag", Kind::Num(0.0, 100.0)),
    ("opacity", "opacity", Kind::Num(0.0, 100.0)),
    ("alignment", "flameBottomAlignment", Kind::Num(0.0, 100.0)),
    ("style", "flameStyle", Kind::Choice(STYLES)),
    ("randHeight", "randomizeLength", Kind::Bool),
    ("flameColor", "color", Kind::Color),
];

/// A colour component as the reference application writes it: 14 decimals, trailing zeros cut.
fn component_text(c: f64) -> String {
    let s = format!("{c:.14}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The 8-bit level a recorded component stands for, when writing that level gives it back.
fn level(c: f64) -> Option<u8> {
    if !(0.0..=1.0).contains(&c) {
        return None;
    }
    let n = (c * 255.0).round();
    let back: f64 = component_text(n / 255.0).parse().ok()?;
    (back == c).then_some(n as u8)
}

fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9.0e15 { json!(n as i64) } else { json!(n) }
}

fn param_of(kind: Kind, item: &Item) -> Option<Option<Value>> {
    Some(match (kind, item) {
        (Kind::Num(lo, hi), Item::Number(n)) if (lo..=hi).contains(n) => Some(number(*n)),
        (Kind::Choice(ids), Item::Number(n)) if n.fract() == 0.0 && *n >= 0.0 => Some(json!(ids.get(*n as usize)?)),
        (Kind::Bool, Item::Bool(b)) => Some(json!(b)),
        (Kind::Color, Item::List(c)) => match c.as_slice() {
            [Item::Number(r), Item::Number(g), Item::Number(b)] => Some(json!(format!("#{:02x}{:02x}{:02x}", level(*r)?, level(*g)?, level(*b)?))),
            _ => return None,
        },
        (Kind::Fixed(v), Item::Number(n)) if *n == v => None,
        _ => return None,
    })
}

/// The `filter.render.flame` params of a parameter text: every key once, each of its kind and in range.
fn flame_params(script: &Script) -> Option<Map<String, Value>> {
    let keys: Vec<&str> = FIELDS.iter().map(|f| f.0).collect();
    if !script.has_exactly(&keys) {
        return None;
    }
    let mut m = Map::new();
    for (key, param, kind) in FIELDS {
        if let Some(v) = param_of(*kind, script.get(key)?)? {
            m.insert((*param).to_string(), v);
        }
    }
    Some(m)
}

fn hex_levels(v: &Value) -> Option<[u8; 3]> {
    let h = v.as_str()?.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let c = |i: usize| h.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok());
    Some([c(0)?, c(2)?, c(4)?])
}

fn choice_index(ids: &[&str], v: &Value) -> Option<usize> {
    // Steps recorded before #30294 name the fifth type `multipleFlamesVariousLength`.
    let s = crate::render_cmds::current_flame_type(v.as_str()?);
    ids.iter().position(|id| *id == s)
}

/// The text of a native param value, or `None` when the text can't hold it.
fn value_text(kind: Kind, v: &Value) -> Option<String> {
    match kind {
        Kind::Num(lo, hi) => {
            let n = v.as_f64().filter(|n| (lo..=hi).contains(n))?;
            Some(if n.fract() == 0.0 { format!("{}", n as i64) } else { format!("{n}") })
        }
        Kind::Choice(ids) => Some(choice_index(ids, v)?.to_string()),
        Kind::Bool => Some(v.as_bool()?.to_string()),
        Kind::Color => {
            let [r, g, b] = hex_levels(v)?.map(|c| component_text(f64::from(c) / 255.0));
            Some(format!("[{r}, {g}, {b}]"))
        }
        Kind::Fixed(_) => None,
    }
}

fn same(kind: Kind, a: &Value, b: &Value) -> bool {
    match kind {
        Kind::Num(..) => a.as_f64().is_some() && a.as_f64() == b.as_f64(),
        Kind::Choice(ids) => choice_index(ids, a).is_some() && choice_index(ids, a) == choice_index(ids, b),
        Kind::Color => hex_levels(a).is_some() && hex_levels(a) == hex_levels(b),
        _ => a == b,
    }
}

/// Flame steps the event can't write exactly (no recorded descriptor, or a setting its text can't
/// hold) are saved as PhotoCraft's own event, as before the event was read, not refused.
pub(super) fn refused_stays_native(id: &str) -> bool {
    id == CMD
}

/// A recorded Flame step imports as `filter.render.flame` with the recorded descriptor kept.
pub(super) fn from(d: &Descriptor) -> Mapped {
    let mapped = || {
        let bytes = d.to_bytes();
        if bytes.len() > MAX_DESCRIPTOR_BYTES {
            return None;
        }
        let mut p = flame_params(&parse(&deco_script(d)?)?)?;
        p.insert(SOURCE.into(), json!(photocraft_paint::tile::b64_encode(&bytes)));
        Some(Value::Object(p))
    };
    mapped().map_or(Mapped::Unsupported { harmless: false }, |p| step(CMD, p))
}

/// The settings the text has no key for, given the value the command runs the same as leaving
/// them out (the settings dialog sends them): seed 0, arrangement 1 (the seed 0 it maps to), no new layer, an
/// empty path. The text holds arrangement 1 only, so any other arrangement is not written here.
fn is_default_extra(key: &str, v: &Value) -> bool {
    match key {
        "seed" => v.as_f64() == Some(0.0),
        "arrangement" => v.as_f64() == Some(1.0),
        "newLayer" => v.as_bool() == Some(false),
        "path" => v.as_str() == Some(""),
        _ => false,
    }
}

/// Write an imported Flame step back: the recorded descriptor, with only the values changed
/// since the import rewritten in its text. A step without a recorded descriptor, or with a
/// setting the text can't hold (a layer, a path, a seed other than 0, an arrangement other than
/// 1, a new layer…), is not written here. A seed of 0, an arrangement of 1, no new layer and an empty
/// path, as the settings dialog sends them, are the same as leaving them out.
pub(super) fn to(_: &str, p: &Value) -> Option<Descriptor> {
    let o = p.as_object()?;
    if !pixel_target(p) || o.iter().any(|(k, v)| k != SOURCE && k != "target" && !FIELDS.iter().any(|f| !f.1.is_empty() && f.1 == k) && !is_default_extra(k, v))
    {
        return None;
    }
    let b64 = o.get(SOURCE)?.as_str().filter(|s| s.len() <= MAX_DESCRIPTOR_BYTES * 2)?;
    let d = Descriptor::from_bytes(&photocraft_paint::tile::b64_decode(b64)?).ok()?;
    let script = parse(&deco_script(&d)?)?;
    let recorded = flame_params(&script)?;
    let mut edits = Vec::new();
    for (i, e) in script.entries.iter().enumerate() {
        let (_, param, kind) = FIELDS.iter().find(|f| f.0 == e.key)?;
        if param.is_empty() {
            continue;
        }
        let now = o.get(*param)?;
        if !same(*kind, recorded.get(*param)?, now) {
            edits.push((i, value_text(*kind, now)?));
        }
    }
    let out = if edits.is_empty() {
        d
    } else {
        let text = script.replaced(&edits)?;
        let written = flame_params(&parse(&text)?)?;
        let exact = FIELDS.iter().filter(|f| !f.1.is_empty()).all(|(_, param, kind)| match (written.get(*param), o.get(*param)) {
            (Some(a), Some(b)) => same(*kind, a, b),
            _ => false,
        });
        if !exact {
            return None;
        }
        with_script(&d, &text)
    };
    // The import refuses a descriptor past the limit, so one over it (a rewrite that grew, or a
    // descriptor a caller stored that the import never admitted) is not written as Flame.
    (out.to_bytes().len() <= MAX_DESCRIPTOR_BYTES).then_some(out)
}
