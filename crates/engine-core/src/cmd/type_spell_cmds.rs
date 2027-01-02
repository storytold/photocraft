//! Edit › Check Spelling… and glyph insertion (Window › Glyphs).
//!
//! `edit.checkSpelling` checks type layers against the bundled English dictionary
//! (`photocraft_text::spell`, SCOWL size 50) plus the user dictionary in the preferences
//! (`userDictionary`). Headless, it lists misspellings with suggestions and changes, changes all,
//! or adds words to the dictionary; the UI's dialog drives the same actions. Offsets are
//! character indices. An action records Check Spelling as one `{"allLayers"}` step with its
//! dialog on, and records none of the corrections. `list` can leave out words in all caps and in
//! URLs or e-mail addresses (`skipAllCaps`, `skipUrls`: the rules of spell check as you type,
//! #8204) and names the languages it has no dictionary for (`unchecked`).
//!
//! `type.insertText` inserts a string (a glyph) into a type layer at a character position or
//! over a range, optionally in a font and with character settings of its own.

use std::collections::HashSet;

use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_text::spell::{self, Language, misspellings_for_layer_with, unchecked_languages_within};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, layer_param};
use crate::type_cmds::{
    apply_char_props, check_char_metrics, check_kerning, check_text_unlocked, edit_text_renaming, follows_text, forget_typed_name, norm_text, refresh_at,
    replace_text, style_range,
};
use crate::{EngineError, Result, Session};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn byte_at(text: &str, ci: usize) -> usize {
    text.char_indices().nth(ci).map_or(text.len(), |(b, _)| b)
}

/// Maps ascending byte offsets to character offsets in a single forward pass. Calling
/// `char_at` per offset rescans the text prefix each time, which is quadratic when a layer
/// has many misspellings; this walks the text once for the whole batch. `offsets` must be
/// sorted ascending (misspelling start/end pairs are, since words are found left to right).
fn char_offsets(text: &str, offsets: &[usize]) -> Vec<usize> {
    // (byte offset, char index) for each char boundary, plus the end-of-text boundary.
    let mut boundaries = text.char_indices().map(|(b, _)| b);
    let mut char_index = 0usize;
    let mut current = boundaries.next();
    let mut result = Vec::with_capacity(offsets.len());
    for &target in offsets {
        let clamped = target.min(text.len());
        // Advance to the first boundary at or past `clamped`; byte offsets from char
        // boundaries land exactly on one, so the char index there is the answer.
        while let Some(b) = current {
            if b >= clamped {
                break;
            }
            char_index += 1;
            current = boundaries.next();
        }
        result.push(char_index);
    }
    result
}

/// Why Check Spelling passes a type layer in its scope without checking it (#14175).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Skip {
    /// The layer itself is hidden (a hidden group around it is not looked at: not measured).
    Hidden,
    /// Lock All is on for it.
    Locked,
}

impl Skip {
    fn reason(self) -> &'static str {
        match self {
            Skip::Hidden => "hidden",
            Skip::Locked => "locked",
        }
    }
}

/// The layers of a scope that are checked: those without a [`Skip`].
fn checkable(layers: Vec<(LayerId, Option<Skip>)>) -> Vec<LayerId> {
    layers.into_iter().filter(|(_, skip)| skip.is_none()).map(|(id, _)| id).collect()
}

/// Every type layer in checking order, with why it is passed when it is (#14175): from the type
/// layer `start` up the stack, then from the bottom up to just below it, as the reference does
/// (#14174). Without a type layer to start at, top to bottom (Layers panel order). With
/// `any_start` the order starts at `start` whatever its kind: the selected layers of Check All
/// Layers off run upward from the active layer even when it is not a type layer (#14184).
fn ordered_type_layers(doc: &Document, start: Option<LayerId>, any_start: bool) -> Vec<(LayerId, Option<Skip>)> {
    let mut layers: Vec<(LayerId, bool, Option<Skip>)> = doc
        .walk()
        .into_iter()
        .filter(|(_, _, l)| any_start || matches!(l.content, LayerContent::Text(_)))
        .map(|(p, _, l)| {
            let skip = if !l.visible {
                Some(Skip::Hidden)
            } else if doc.locks_at(&p).all {
                Some(Skip::Locked)
            } else {
                None
            };
            (l.id, matches!(l.content, LayerContent::Text(_)), skip)
        })
        .collect();
    match start.and_then(|id| layers.iter().position(|(l, _, _)| *l == id)) {
        Some(i) => layers.rotate_left(i),
        None => layers.reverse(),
    }
    layers.into_iter().filter(|(_, text, _)| *text).map(|(id, _, skip)| (id, skip)).collect()
}

fn text(doc: &Document, id: LayerId) -> Option<&str> {
    match &doc.layer(id)?.content {
        LayerContent::Text(t) => Some(&t.text),
        _ => None,
    }
}

/// The user dictionary plus `ignore` words, lowercased.
fn accepted(s: &Session, p: &Value) -> HashSet<String> {
    let mut set: HashSet<String> = s.prefs().user_dictionary.iter().map(|w| w.to_lowercase()).collect();
    if let Some(a) = p.get("ignore").and_then(Value::as_array) {
        set.extend(a.iter().filter_map(Value::as_str).map(str::to_lowercase));
    }
    set
}

fn layers_param(s: &Session, p: &Value) -> Result<Vec<LayerId>> {
    scope_layers(s, p).map(checkable)
}

/// The type layers of the check `p` asks for, in checking order, with the ones it passes (#14175).
fn scope_layers(s: &Session, p: &Value) -> Result<Vec<(LayerId, Option<Skip>)>> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if p.get("layer").is_some() {
        let active = layer_param(s, p)?;
        return Ok(ordered_type_layers(&st.doc, None, false).into_iter().filter(|(id, _)| *id == active).collect());
    }
    // The dialog passes the layer it was opened on (null without one), which stays the start when
    // the active layer changes.
    let start = match p.get("from") {
        None => st.active_layer,
        Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().map(LayerId).ok_or_else(|| bad("edit.checkSpelling", "`from` must be a layer id"))?),
    };
    if p.get("allLayers").and_then(Value::as_bool) == Some(false) {
        // Check All Layers off: the selected type layers, in the same start-at-active, upward,
        // wrap order (#14184). The dialog passes the selection it was opened with as `layers`.
        let selected = match p.get("layers") {
            None => st.selected_layers().to_vec(),
            Some(v) => v
                .as_array()
                .and_then(|ids| ids.iter().map(|id| id.as_u64().map(LayerId)).collect::<Option<Vec<_>>>())
                .ok_or_else(|| bad("edit.checkSpelling", "`layers` must be an array of layer ids"))?,
        };
        return Ok(ordered_type_layers(&st.doc, start, true).into_iter().filter(|(id, _)| selected.contains(id)).collect());
    }
    Ok(ordered_type_layers(&st.doc, start, false))
}

/// The Ignore All words of one layer (#14176): `{"word","layer"}` entries of `ignore`.
fn layer_ignored(p: &Value, layer: LayerId) -> Vec<String> {
    let entries = p.get("ignore").and_then(Value::as_array).into_iter().flatten();
    entries
        .filter(|entry| entry.get("layer").and_then(Value::as_u64) == Some(layer.0))
        .filter_map(|entry| entry.get("word").and_then(Value::as_str))
        .map(str::to_lowercase)
        .collect()
}

/// The character range `range` of a check of one `layer` (#14186): `[start, end]` within the text, or `None` without
/// one. Opened while editing type, Check Spelling checks from the caret to the end of the text, or the selection.
fn char_range(st: &crate::DocState, p: &Value) -> Result<Option<std::ops::Range<usize>>> {
    let cmd = "edit.checkSpelling";
    let Some(range) = p.get("range") else { return Ok(None) };
    let bounds = range.as_array().filter(|a| a.len() == 2).and_then(|a| Some((a[0].as_u64()? as usize, a[1].as_u64()? as usize)));
    let (start, end) = bounds.ok_or_else(|| bad(cmd, "`range` must be [start, end] in characters"))?;
    let Some(layer) = p.get("layer").and_then(Value::as_u64).map(LayerId) else { return Err(bad(cmd, "`range` needs the type layer id as `layer`")) };
    let len = text(&st.doc, layer).ok_or_else(|| bad(cmd, "`layer` is not a type layer"))?.chars().count();
    if start > end || end > len {
        return Err(bad(cmd, format!("`range` [{start}, {end}] is outside the layer's {len} characters")));
    }
    Ok(Some(start..end))
}

/// An optional boolean parameter: false when absent, an error when present and not a boolean.
fn bool_option(p: &Value, key: &str) -> Result<bool> {
    match p.get(key) {
        None => Ok(false),
        Some(v) => v.as_bool().ok_or_else(|| bad("edit.checkSpelling", format!("`{key}` must be a boolean"))),
    }
}

fn list(s: &Session, p: &Value) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let ok = accepted(s, p);
    let max = p.get("suggestions").and_then(Value::as_u64).unwrap_or(5) as usize;
    let within = char_range(st, p)?;
    // Spell check as you type (#8204) leaves out words in all caps, URLs and e-mail addresses.
    let rules = spell::Skip { all_caps: bool_option(p, "skipAllCaps")?, urls: bool_option(p, "skipUrls")? };
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    let mut unchecked: Vec<String> = Vec::new();
    for (id, skip) in scope_layers(s, p)? {
        if let Some(skip) = skip {
            // Where the run reaches it: after the misspellings listed so far.
            skipped.push(json!({ "layer": id.0, "reason": skip.reason(), "at": out.len() }));
            continue;
        }
        let Some(LayerContent::Text(layer)) = st.doc.layer(id).map(|layer| &layer.content) else { continue };
        let t = &layer.text;
        // The languages of the words the range check reports on, by the same overlap rule as below.
        let bytes = match &within {
            Some(r) => byte_at(t, r.start)..byte_at(t, r.end),
            None => 0..t.len(),
        };
        for tag in unchecked_languages_within(layer, rules, bytes) {
            if !unchecked.contains(&tag) {
                unchecked.push(tag);
            }
        }
        let own = layer_ignored(p, id);
        let found = if own.is_empty() {
            misspellings_for_layer_with(layer, &ok, max, rules)
        } else {
            let mut ok = ok.clone();
            ok.extend(own);
            misspellings_for_layer_with(layer, &ok, max, rules)
        };
        // Convert every start/end byte offset to a character offset in one pass over the
        // text, instead of rescanning the prefix with char_at twice per misspelling.
        let mut offsets = Vec::with_capacity(found.len() * 2);
        for m in &found {
            offsets.push(m.misspelling.start);
            offsets.push(m.misspelling.end);
        }
        let chars = char_offsets(t, &offsets);
        for (i, m) in found.iter().enumerate() {
            // A word that only partly lies in the range was not measured; it keeps being listed, as before (#14186).
            if within.as_ref().is_some_and(|r| chars[i * 2 + 1] <= r.start || chars[i * 2] >= r.end) {
                continue;
            }
            out.push(json!({
                "layer": id.0, "start": chars[i * 2], "end": chars[i * 2 + 1],
                "word": m.misspelling.word, "suggestions": m.suggestions,
                "language": m.language.tag(), "languageName": m.language.name()
            }));
        }
    }
    let mut result = json!({ "misspellings": out, "count": out.len() });
    // Only a scope with a hidden or locked type layer reports `skipped`.
    if !skipped.is_empty() {
        result["skipped"] = json!(skipped);
    }
    // Words in a language with no bundled dictionary are not checked: say which languages, so a
    // clean list is not taken for correct text.
    if !unchecked.is_empty() {
        result["unchecked"] = json!(unchecked);
    }
    Ok(result)
}

/// Replaces one occurrence (verified to still be `word` when given).
fn change(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.checkSpelling";
    let id = layer_param(s, p)?;
    let start = p.get("start").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`change` needs `start`"))? as usize;
    let end = p.get("end").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`change` needs `end`"))? as usize;
    let to = p.get("replace").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`change` needs `replace`"))?.to_string();
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let t = text(&doc, id).ok_or_else(|| bad(cmd, format!("layer {} is not a type layer", id.0)))?;
    check_text_unlocked(&doc, id)?;
    let (a, b) = (byte_at(t, start), byte_at(t, end.max(start)));
    if let Some(w) = p.get("word").and_then(Value::as_str)
        && &t[a..b] != w
    {
        return Err(bad(cmd, format!("the text at {start}..{end} is {:?}, not {w:?}", &t[a..b])));
    }
    let follows = follows_text(s, id);
    s.edit("Spell Check", |doc, _| {
        let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
        if let Some(l) = doc.layer_mut(id) {
            edit_text_renaming(l, follows, |t| {
                replace_text(t, a, b, &to);
                refresh_at(dpi, format, t);
            });
        }
        Ok(())
    })?;
    forget_typed_name(s, id, follows);
    Ok(json!({ "changed": 1, "layer": id.0, "start": start, "end": start + to.chars().count() }))
}

/// Replaces every whole-word, case-sensitive occurrence of `word` in the checked layers.
fn change_all(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.checkSpelling";
    let word = p.get("word").and_then(Value::as_str).filter(|w| !w.is_empty()).ok_or_else(|| bad(cmd, "`changeAll` needs `word`"))?.to_string();
    let to = p.get("replace").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`changeAll` needs `replace`"))?.to_string();
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let plan: Vec<(LayerId, Vec<(usize, usize)>)> = layers_param(s, p)?
        .into_iter()
        .filter_map(|id| {
            let t = text(&doc, id)?;
            let hits: Vec<(usize, usize)> = photocraft_text::spell::words(t).into_iter().filter(|(a, b)| t[*a..*b] == word).collect();
            (!hits.is_empty()).then_some((id, hits))
        })
        .collect();
    let count: usize = plan.iter().map(|(_, h)| h.len()).sum();
    if count > 0 {
        let follows: Vec<bool> = plan.iter().map(|(id, _)| follows_text(s, *id)).collect();
        s.edit("Spell Check", |doc, _| {
            let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
            for ((id, hits), follows) in plan.iter().zip(follows.iter().copied()) {
                if let Some(l) = doc.layer_mut(*id) {
                    edit_text_renaming(l, follows, |t| {
                        for (a, b) in hits.iter().rev() {
                            replace_text(t, *a, *b, &to);
                        }
                        refresh_at(dpi, format, t);
                    });
                }
            }
            Ok(())
        })?;
        for ((id, _), follows) in plan.iter().zip(follows) {
            forget_typed_name(s, *id, follows);
        }
    }
    Ok(json!({ "changed": count, "layers": plan.len() }))
}

fn add_word(s: &mut Session, p: &Value) -> Result<Value> {
    let word = p
        .get("word")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|w| !w.is_empty() && !w.contains(char::is_whitespace))
        .ok_or_else(|| bad("edit.checkSpelling", "`add` needs a single `word`"))?
        .to_string();
    let added = s.edit_prefs(|pr| {
        if pr.user_dictionary.iter().any(|w| w.eq_ignore_ascii_case(&word)) {
            false
        } else {
            pr.user_dictionary.push(word.clone());
            pr.user_dictionary.sort_by_key(|w| w.to_lowercase());
            true
        }
    });
    Ok(json!({ "added": added, "word": word, "userDictionary": s.prefs().user_dictionary }))
}

fn remove_word(s: &mut Session, p: &Value) -> Result<Value> {
    let word = p.get("word").and_then(Value::as_str).unwrap_or("").to_string();
    let removed = s.edit_prefs(|pr| {
        let n = pr.user_dictionary.len();
        pr.user_dictionary.retain(|w| !w.eq_ignore_ascii_case(&word));
        n != pr.user_dictionary.len()
    });
    Ok(json!({ "removed": removed, "userDictionary": s.prefs().user_dictionary }))
}

/// Whether an action records this call: only Check Spelling itself (no `action`), which the
/// dialog runs when it closes. Its corrections, dictionary edits and lookups are not recorded.
pub(crate) fn records(p: &Value) -> bool {
    p.get("action").is_none_or(Value::is_null)
}

/// The step a recorded Check Spelling becomes: `{"allLayers"}`, `false` when it checked one layer.
pub(crate) fn recorded_step(p: &Value) -> Value {
    let one_layer = p.get("allLayers").and_then(Value::as_bool) == Some(false) || p.get("layer").is_some();
    json!({ "allLayers": !one_layer })
}

fn check_spelling(s: &mut Session, p: &Value) -> Result<Value> {
    match p.get("action").and_then(Value::as_str).unwrap_or("list") {
        "list" | "check" => list(s, p),
        "change" => change(s, p),
        "changeAll" => change_all(s, p),
        "add" | "addToDictionary" => add_word(s, p),
        "removeFromDictionary" => remove_word(s, p),
        "suggest" => {
            let cmd = "edit.checkSpelling";
            let w = p.get("word").and_then(Value::as_str).unwrap_or("");
            let ok = accepted(s, p);
            // Untagged text is American English; a tag the caller names must have a dictionary, or the word would go
            // unchecked (#23877).
            let language = match p.get("language") {
                None | Some(Value::Null) => Language::English,
                Some(v) => {
                    let tag = v.as_str().ok_or_else(|| bad(cmd, "`language` must be a BCP-47 tag such as `en-US` or `de`"))?;
                    Language::from_tag(Some(tag))
                        .ok_or_else(|| bad(cmd, format!("no spelling dictionary for language {tag:?}; this build checks en-US (untagged text) and de")))?
                }
            };
            let dictionary = language.dictionary();
            let max = p.get("suggestions").and_then(Value::as_u64).unwrap_or(5) as usize;
            Ok(json!({ "word": w, "correct": dictionary.check(w, &ok), "suggestions": dictionary.suggest(w, max),
                    "language": language.tag(), "languageName": language.name() }))
        }
        other => Err(bad("edit.checkSpelling", format!("unknown action {other:?}"))),
    }
}

/// The `font` and `fontStyle` of a `type.insertText` call and the character keys of its `style`, as character properties.
/// `None` without any of them.
fn inserted_style(cmd: &str, p: &Value) -> Result<Option<Value>> {
    let mut props = match p.get("style") {
        None | Some(Value::Null) => serde_json::Map::new(),
        Some(Value::Object(style)) => style.clone(),
        Some(_) => return Err(bad(cmd, "`style` must be an object of character keys")),
    };
    for key in ["font", "fontStyle"] {
        match p.get(key) {
            None | Some(Value::Null) => {}
            Some(Value::String(name)) if !name.trim().is_empty() => {
                props.insert(key.into(), json!(name));
            }
            Some(_) => return Err(bad(cmd, format!("`{key}` must be a name"))),
        }
    }
    if props.is_empty() {
        return Ok(None);
    }
    let props = Value::Object(props);
    check_kerning(&props).map_err(|e| bad(cmd, e))?;
    check_char_metrics(&props).map_err(|e| bad(cmd, e))?;
    Ok(Some(props))
}

/// The `check_params` hook: a refused `font`, `fontStyle` or `style` is refused before a floating selection drops, so a
/// refused `type.insertText` leaves it floating and adds no History step. The command checks it again when it runs.
pub(crate) fn check_params(_: &Session, id: &str, p: &Value) -> Result<()> {
    if id == "type.insertText" { inserted_style(id, p).map(|_| ()) } else { Ok(()) }
}

fn insert_text(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "type.insertText";
    let style = inserted_style(cmd, p)?;
    let id = layer_param(s, p)?;
    let new = p.get("text").and_then(Value::as_str).filter(|t| !t.is_empty()).ok_or_else(|| bad(cmd, "missing `text`"))?.to_string();
    let new = norm_text(&new);
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let t = text(&doc, id).ok_or_else(|| bad(cmd, format!("layer {} is not a type layer", id.0)))?;
    check_text_unlocked(&doc, id)?;
    let n = t.chars().count();
    let (a, b) = match (p.get("range").and_then(Value::as_array), p.get("at").and_then(Value::as_u64)) {
        (Some(r), _) if r.len() == 2 => {
            let x = r[0].as_u64().unwrap_or(0) as usize;
            let y = r[1].as_u64().unwrap_or(x as u64) as usize;
            (x.min(y).min(n), x.max(y).min(n))
        }
        (_, Some(at)) => (at as usize, at as usize),
        _ => (n, n),
    };
    let (a, b) = (a.min(n), b.min(n));
    let (ba, bb) = (byte_at(t, a), byte_at(t, b));
    let label = p.get("label").and_then(Value::as_str).unwrap_or("Insert Glyph").to_string();
    let follows = follows_text(s, id);
    s.edit(&label, |doc, _| {
        let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
        if let Some(l) = doc.layer_mut(id) {
            edit_text_renaming(l, follows, |t| {
                replace_text(t, ba, bb, &new);
                if let Some(props) = &style {
                    style_range(t, ba, ba + new.len(), &|run| {
                        apply_char_props(run, props);
                    });
                }
                refresh_at(dpi, format, t);
            });
        }
        Ok(())
    })?;
    forget_typed_name(s, id, follows);
    let caret = a + new.chars().count();
    Ok(json!({ "layer": id.0, "caret": caret }))
}

fn has_text_layer(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    match d.active_layer.and_then(|id| d.doc.layer(id)).map(|l| &l.content) {
        Some(LayerContent::Text(_)) => Ok(()),
        _ => Err("the active layer is not a type layer".into()),
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "edit.checkSpelling",
            label: "Check Spelling…",
            menu: &["Edit"],
            shortcut: None,
            params: r#"{"action":"list|change|changeAll|addToDictionary|removeFromDictionary|suggest"="list","allLayers":bool=true (false: the selected type layers),"layers":[id]? (with allLayers false: these layers instead of the selected ones),"layer":id|name? (check one layer),"range":[start,end]? (with a layer id: only the words in these characters, as when opened while editing type: from the caret to the end, or the selection),"from":id|null? (all layers: start at this type layer, go up and wrap; default: the active layer; null, or a `from` that is not a type layer: top to bottom),"ignore":[word|{"word","layer"}]? (Ignore All for this check: a word in every layer, or in that layer only),"suggestions":n=5,"skipAllCaps":bool=false (words in all caps),"skipUrls":bool=false (URLs and e-mail addresses); change: "layer"? (default: the active layer),"start","end" (chars),"word"? (verified),"replace"; changeAll: "word","replace"; addToDictionary/removeFromDictionary/suggest: "word","language":str? (suggest only: a BCP-47 tag such as en-US or de; untagged text is en-US; a language with no bundled dictionary is refused)} → list: {"misspellings":[{"layer","start","end","word","suggestions","language","languageName"}],"count","skipped"?:[{"layer","reason":"hidden|locked","at"}] (only when the scope has them: type layers passed unchecked; "at": the misspellings listed before the run reaches it),"unchecked":[language tag]? (languages with no dictionary, whose words are not checked, absent when every word was checked)} (an action records only a call without "action", as {"allLayers"} with its dialog on)"#,
            // Any open document, also one without type layers, where it lists nothing.
            enabled: crate::commands::has_doc,
            journal: true,
            run: check_spelling,
        },
        CommandSpec {
            id: "type.insertText",
            label: "Insert Glyph",
            menu: &[],
            shortcut: None,
            params: r#"{"layer":id?,"text":str,"at":char? (default: end of text),"range":[startChar,endChar]? (replaced),"font":str?,"fontStyle":str?,"style":{…type.edit's character keys}? (these three of the inserted text; default: the style at that place),"label":str?} → {"layer","caret"}"#,
            enabled: has_text_layer,
            journal: true,
            run: insert_text,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions_cmds::ActionStep;
    use crate::actions_cmds::ActionsExt;

    #[test]
    fn char_offsets_matches_per_offset_counting() {
        // Multibyte text so byte offsets and char offsets differ. The batch result must
        // equal counting chars in each prefix individually, including the end-of-text offset.
        let text = "café naïve ☃ résumé";
        let targets: Vec<usize> = text.char_indices().map(|(b, _)| b).chain(std::iter::once(text.len())).collect();
        let got = char_offsets(text, &targets);
        let want: Vec<usize> = targets.iter().map(|&b| text[..b.min(text.len())].chars().count()).collect();
        assert_eq!(got, want);
    }

    fn session(text: &str) -> (Session, u64) {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 300, "height": 100, "background": "white"})).unwrap();
        let r = s.execute("type.create", json!({"x": 10, "y": 50, "text": text, "size": 12})).unwrap();
        (s, r["layer"].as_u64().unwrap())
    }

    fn text_of(s: &Session, id: u64) -> String {
        text(&s.active().unwrap().doc, LayerId(id)).unwrap().to_string()
    }

    #[test]
    fn missing_named_spelling_layer_is_an_error_for_list_and_change_all() {
        let (mut s, _) = session("Teh");
        for action in ["list", "changeAll"] {
            let result = s.execute("edit.checkSpelling", json!({"action": action, "layer": "Removed type", "word": "Teh", "replace": "The"}));
            assert!(result.is_err(), "{action} silently accepted a missing named layer: {result:?}");
        }
    }

    #[test]
    fn named_layer_list_and_change_all_resolve_a_nonactive_layer() {
        let (mut s, id) = session("Teh");
        let name = s.active().unwrap().doc.layer(LayerId(id)).unwrap().name.clone();
        s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
        let listed = s.execute("edit.checkSpelling", json!({"action": "list", "layer": name})).unwrap();
        assert_eq!(listed["count"], 1);
        let changed = s.execute("edit.checkSpelling", json!({"action": "changeAll", "layer": name, "word": "Teh", "replace": "The"})).unwrap();
        assert_eq!(changed["changed"], 1);
        assert_eq!(text_of(&s, id), "The");
    }

    #[test]
    fn all_locked_layer_rejects_insert_text_and_spelling_change_without_history() {
        // #4188: Lock All stopped type.edit (#3132) but not these two text edits.
        let (mut s, id) = session("Teh");
        // A second, unlocked type layer keeps Check Spelling enabled.
        s.execute("type.create", json!({"x": 10, "y": 90, "text": "zzz", "size": 12})).unwrap();
        s.execute("layer.setProps", json!({"layer": id, "locked": true})).unwrap();
        let history = s.active().unwrap().history.past_len();
        for (cmd, params) in [
            ("type.insertText", json!({"layer": id, "text": "b"})),
            ("edit.checkSpelling", json!({"action": "change", "layer": id, "start": 0, "end": 3, "word": "Teh", "replace": "The"})),
        ] {
            let result = s.execute(cmd, params);
            assert!(matches!(&result, Err(EngineError::Other(message)) if message.contains("locked")), "{cmd}: {result:?}");
            assert_eq!(text_of(&s, id), "Teh", "{cmd}");
            assert_eq!(s.active().unwrap().history.past_len(), history, "{cmd}");
        }
        s.execute("layer.setProps", json!({"layer": id, "locked": false})).unwrap();
        s.execute("type.insertText", json!({"layer": id, "text": "b"})).unwrap();
        assert_eq!(text_of(&s, id), "Tehb");
    }

    #[test]
    fn lists_changes_and_learns_words() {
        let (mut s, id) = session("Teh quick brwon fox, teh end. Photocraft");
        let r = s.execute("edit.checkSpelling", json!({})).unwrap();
        let words: Vec<&str> = r["misspellings"].as_array().unwrap().iter().map(|m| m["word"].as_str().unwrap()).collect();
        assert_eq!(words, vec!["Teh", "brwon", "teh", "Photocraft"]);
        let first = &r["misspellings"][0];
        assert_eq!((first["start"].as_u64(), first["end"].as_u64()), (Some(0), Some(3)));
        assert_eq!(first["suggestions"][0], "The");
        // Change one occurrence (verified), then all of another.
        s.execute("edit.checkSpelling", json!({"action": "change", "layer": id, "start": 0, "end": 3, "word": "Teh", "replace": "The"})).unwrap();
        assert!(s.execute("edit.checkSpelling", json!({"action": "change", "layer": id, "start": 0, "end": 3, "word": "Teh", "replace": "X"})).is_err());
        let r = s.execute("edit.checkSpelling", json!({"action": "changeAll", "word": "brwon", "replace": "brown"})).unwrap();
        assert_eq!(r["changed"], 1);
        assert_eq!(text_of(&s, id), "The quick brown fox, teh end. Photocraft");
        // One undo step per change.
        s.execute("edit.undo", json!({})).unwrap();
        assert!(text_of(&s, id).contains("brwon"));
        s.execute("edit.redo", json!({})).unwrap();
        // Ignore All and Add to Dictionary.
        let r = s.execute("edit.checkSpelling", json!({"ignore": ["teh"]})).unwrap();
        assert_eq!(r["count"], 1);
        s.execute("edit.checkSpelling", json!({"action": "addToDictionary", "word": "Photocraft"})).unwrap();
        assert_eq!(s.prefs().user_dictionary, vec!["Photocraft".to_string()]);
        let r = s.execute("edit.checkSpelling", json!({})).unwrap();
        assert_eq!(r["count"], 1);
        s.execute("edit.checkSpelling", json!({"action": "removeFromDictionary", "word": "photocraft"})).unwrap();
        assert!(s.prefs().user_dictionary.is_empty());
        assert!(s.execute("edit.checkSpelling", json!({"action": "bogus"})).is_err());
        let r = s.execute("edit.checkSpelling", json!({"action": "suggest", "word": "recieve"})).unwrap();
        assert_eq!(r["correct"], false);
    }

    #[test]
    fn change_without_layer_edits_the_active_type_layer() {
        let (mut s, id) = session("Teh end");
        let r = s.execute("edit.checkSpelling", json!({"action": "change", "start": 0, "end": 3, "word": "Teh", "replace": "The"})).unwrap();
        assert_eq!((r["layer"].as_u64(), r["end"].as_u64()), (Some(id), Some(3)));
        assert_eq!(text_of(&s, id), "The end");
    }

    #[test]
    fn recording_keeps_check_spelling_with_its_dialog_and_not_its_corrections() {
        let (mut s, id) = session("Teh brwon end");
        s.execute("actions.record", json!({"name": "Spell"})).unwrap();
        s.execute("edit.checkSpelling", json!({"action": "list", "allLayers": true})).unwrap();
        s.execute("edit.checkSpelling", json!({"action": "change", "layer": id, "start": 0, "end": 3, "word": "Teh", "replace": "The"})).unwrap();
        s.execute("edit.checkSpelling", json!({"action": "changeAll", "word": "brwon", "replace": "brown"})).unwrap();
        s.execute("edit.checkSpelling", json!({"action": "suggest", "word": "recieve"})).unwrap();
        s.execute("edit.checkSpelling", json!({"action": "addToDictionary", "word": "Photocraft"})).unwrap();
        s.execute("edit.checkSpelling", json!({"action": "removeFromDictionary", "word": "Photocraft"})).unwrap();
        // The dialog closing.
        s.execute("edit.checkSpelling", json!({"allLayers": true, "suggestions": 8})).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        assert_eq!(text_of(&s, id), "The brown end");
        let action = &s.actions().list.actions()[0];
        assert_eq!(action.steps, vec![ActionStep::new("edit.checkSpelling", json!({"allLayers": true}))]);
        assert_eq!(action.dialogs.iter().copied().collect::<Vec<_>>(), [0]);
    }

    #[test]
    fn recorded_check_of_one_layer_records_all_layers_off() {
        let (mut s, id) = session("Teh end");
        s.execute("actions.record", json!({"name": "One"})).unwrap();
        s.execute("edit.checkSpelling", json!({"allLayers": false})).unwrap();
        s.execute("edit.checkSpelling", json!({"layer": id})).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        let steps: Vec<&Value> = s.actions().list.actions()[0].steps.iter().map(|step| &step.params).collect();
        assert_eq!(steps, [&json!({"allLayers": false}), &json!({"allLayers": false})]);
        assert_eq!(s.actions().list.actions()[0].dialogs.len(), 2);
    }

    /// `"action": null` runs Check Spelling itself, so it is recorded as one.
    #[test]
    fn a_null_action_is_recorded_as_check_spelling() {
        let (mut s, _) = session("Teh end");
        s.execute("actions.record", json!({"name": "Null"})).unwrap();
        s.execute("edit.checkSpelling", json!({"action": null})).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        assert_eq!(s.actions().list.actions()[0].steps, [ActionStep::new("edit.checkSpelling", json!({"allLayers": true}))]);
    }

    #[test]
    fn played_check_spelling_without_its_dialog_changes_nothing() {
        let (mut s, id) = session("Teh end");
        s.execute("actions.record", json!({"name": "Spell"})).unwrap();
        s.execute("edit.checkSpelling", json!({"allLayers": true})).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        let history = s.active().unwrap().history.past_len();
        let r = s.execute("actions.play", json!({"action": "Spell"})).unwrap();
        assert!(r.get("failed").is_none(), "{r}");
        assert_eq!(r["ran"], 1);
        assert_eq!(text_of(&s, id), "Teh end");
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }

    #[test]
    fn enabled_only_with_a_document() {
        let mut s = crate::session();
        assert!(!s.is_enabled("edit.checkSpelling"));
        s.execute("file.new", json!({"width": 10, "height": 10})).unwrap();
        assert!(s.is_enabled("edit.checkSpelling"));
        assert!(!s.is_enabled("type.insertText"));
    }

    #[test]
    fn insert_glyph_at_caret_and_over_range() {
        let (mut s, id) = session("ab");
        s.execute("type.insertText", json!({"layer": id, "text": "→", "at": 1})).unwrap();
        assert_eq!(text_of(&s, id), "a→b");
        let r = s.execute("type.insertText", json!({"layer": id, "text": "€", "range": [0, 2]})).unwrap();
        assert_eq!((text_of(&s, id).as_str(), r["caret"].as_u64()), ("€b", Some(1)));
        s.execute("type.insertText", json!({"text": "!"})).unwrap();
        assert_eq!(text_of(&s, id), "€b!");
        assert!(s.execute("type.insertText", json!({"text": ""})).is_err());
    }

    #[test]
    fn insert_glyph_in_its_own_font_leaves_the_text_around_it() {
        let (mut s, id) = session("abc");
        let family_of = |s: &Session, id: u64| -> Vec<(usize, String)> {
            let t = match &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
                LayerContent::Text(t) => t.clone(),
                _ => panic!("not text"),
            };
            t.char_runs().into_iter().map(|r| (r.len, r.style.font_family)).collect()
        };
        let before = family_of(&s, id)[0].1.clone();
        let steps = s.active().unwrap().history.entries().len();
        s.execute("type.insertText", json!({"layer": id, "text": "→", "at": 1, "font": "Glyph Family"})).unwrap();
        let runs = family_of(&s, id);
        assert_eq!(text_of(&s, id), "a→bc");
        assert_eq!(runs.len(), 3, "{runs:?}");
        assert_eq!((runs[0].1.as_str(), runs[1].1.as_str(), runs[2].1.as_str()), (before.as_str(), "Glyph Family", before.as_str()));
        assert_eq!(runs[1].0, "→".len());
        assert_eq!(s.active().unwrap().history.entries().len(), steps + 1, "one history step");
        // A font that is not a name is refused before any edit.
        for p in [json!({"font": 3}), json!({"font": ""}), json!({"fontStyle": ["Bold"]})] {
            let mut p = p;
            p["text"] = json!("x");
            assert!(s.execute("type.insertText", p).is_err());
        }
        assert_eq!(text_of(&s, id), "a→bc");
    }

    #[test]
    fn a_refused_font_leaves_a_floating_selection_floating() {
        let (mut s, id) = session("ab");
        s.execute("layer.new.layer", json!({})).unwrap();
        // An empty layer's pixels cannot float (#27188); its mask can.
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
        s.execute("select.float", json!({"dx": 1, "target": "mask"})).unwrap();
        let states = s.active().unwrap().history.entries().len();
        for params in [json!({"layer": id, "text": "c", "font": " "}), json!({"layer": id, "text": "c", "fontStyle": 5})] {
            assert!(s.execute("type.insertText", params).is_err());
            assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
            assert_eq!(s.active().unwrap().history.entries().len(), states);
            assert_eq!(text_of(&s, id), "ab");
        }
    }

    #[test]
    fn an_inserted_glyph_takes_its_own_character_settings() {
        let (mut s, id) = session("ab");
        s.execute("type.insertText", json!({"layer": id, "text": "→", "at": 1, "style": {"size": 30, "baselineShift": 4, "underline": true}})).unwrap();
        let settings = |s: &Session| -> Vec<(bool, f32, f32)> {
            let st = s.active().unwrap();
            let Some(LayerContent::Text(t)) = st.doc.layer(LayerId(id)).map(|l| &l.content) else { panic!("not text") };
            t.char_runs().iter().map(|r| (r.style.underline, r.style.size_pt, r.style.baseline_shift_pt)).collect()
        };
        let runs = settings(&s);
        assert_eq!(runs.len(), 3, "the glyph is a run of its own: {runs:?}");
        assert_eq!(runs, [(false, 12.0, 0.0), (true, 30.0, 4.0), (false, 12.0, 0.0)]);
        for params in [json!({"layer": id, "text": "c", "style": {"size": 0}}), json!({"layer": id, "text": "c", "style": 30})] {
            assert!(s.execute("type.insertText", params).is_err());
            assert_eq!(text_of(&s, id), "a→b");
        }
    }
}

#[cfg(test)]
#[path = "type_spell_enabled_tests.rs"]
mod enabled_tests;

#[cfg(test)]
#[path = "type_spell_order_tests.rs"]
mod order_tests;

#[cfg(test)]
#[path = "type_spell_selected_tests.rs"]
mod selected_tests;

#[cfg(test)]
#[path = "type_spell_unsupported_language_tests.rs"]
mod unsupported_language_tests;

#[cfg(test)]
#[path = "type_spell_as_you_type_tests.rs"]
mod as_you_type_tests;

#[cfg(test)]
#[path = "type_spell_cmds/text_rename_tests.rs"]
mod text_rename_tests;
