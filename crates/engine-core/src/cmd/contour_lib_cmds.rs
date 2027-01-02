//! The user contour library of the Layer Style dialog (`layer.layerStyle.contours.*`).
//!
//! Photoshop's Contour Editor "New…" saves the edited curve under a name, and the contour picker
//! lists those contours after its standard ones (picker menu: Load, Save and Replace Contours).
//! The library is [`PresetState::contours`](crate::presets::PresetState); like the other preset
//! sets it lives in the preferences document and changes the preferences, not a document's
//! history. A user contour is applied to an effect as a `contour` curve object (see
//! [`contour_param`]); `.shc` files go through `craft_psd::shc` (see [`contours_from_shc`]).

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use photocraft_doc::Contour;
use photocraft_doc::adjust::CurvePoint;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::layer_style::{builtin_contour, contour_from_param, contour_param, contour_to_shc_all, contours_from_shc};
use crate::presets::{always, bad, str_param};
use crate::{Result, Session};

/// Most user contours kept (further ones are refused / dropped on load).
pub const MAX_USER_CONTOURS: usize = 1000;
/// Longest contour name kept, in characters.
pub const MAX_NAME: usize = 255;

fn name_of(c: &Contour) -> &str {
    match c {
        Contour::Linear => "Linear",
        Contour::Custom { name, .. } => name,
    }
}

fn clip(s: &str) -> String {
    s.chars().take(MAX_NAME).collect()
}

/// `c` as a named custom contour (Linear becomes the identity curve), so it can be stored.
fn named(c: Contour, name: &str) -> Contour {
    match c {
        Contour::Linear => Contour::Custom {
            name: name.to_string(),
            points: vec![CurvePoint { input: 0.0, output: 0.0 }, CurvePoint { input: 1.0, output: 1.0 }],
            corners: Vec::new(),
        },
        Contour::Custom { points, corners, .. } => Contour::Custom { name: name.to_string(), points, corners },
    }
}

/// `base`, or `base 2`, `base 3`… so a name is neither a standard contour's nor a user contour's
/// (a name alone selects a standard contour, so a user contour may not shadow one).
fn unique(lib: &[Contour], base: &str) -> String {
    // One pass over the library, not one per suffix tried.
    let used: std::collections::HashSet<&str> = lib.iter().map(name_of).collect();
    let taken = |n: &str| builtin_contour(n).is_some() || used.contains(n);
    if !taken(base) {
        return base.to_string();
    }
    // The base is shortened so that the suffix still fits `MAX_NAME`: a longer name is cut on reload, which would move the
    // suffix to the other contour.
    let numbered = |i: usize| {
        let suffix = format!(" {i}");
        let head: String = base.chars().take(MAX_NAME.saturating_sub(suffix.chars().count())).collect();
        format!("{head}{suffix}")
    };
    (2..).map(numbered).find(|n| !taken(n)).unwrap_or_else(|| base.to_string())
}

/// Adds `c` under `name` (made unique); the stored name.
fn add(lib: &mut Vec<Contour>, c: Contour, name: &str) -> String {
    let n = unique(lib, &clip(name));
    lib.push(named(c, &n));
    n
}

/// The library as saved with the preferences.
pub fn to_json(lib: &[Contour]) -> Value {
    Value::Array(lib.iter().map(contour_param).collect())
}

/// Restores a saved library, skipping entries that aren't usable contours; never refuses.
pub fn from_json(v: &Value) -> Vec<Contour> {
    let mut lib = Vec::new();
    for e in v.as_array().into_iter().flatten().take(MAX_USER_CONTOURS) {
        // Entries are curve objects; a bare name would only name a standard contour.
        if let Some(c) = e.is_object().then(|| contour_from_param(e)).flatten() {
            add(&mut lib, c.clone(), name_of(&c));
        }
    }
    lib
}

/// The Preset Manager's Contours list: the standard contours in the pickers' order, then the
/// user contours.
pub(crate) fn manager_names(s: &Session) -> Vec<String> {
    crate::layer_style::CONTOURS.iter().map(|(n, _)| n.to_string()).chain(s.presets().contours.iter().map(|c| name_of(c).to_string())).collect()
}

/// The user contour at row `row` of [`manager_names`]; the standard contours are not the user's to change.
fn user_row(s: &Session, row: usize, cmd: &str) -> Result<usize> {
    let standard = crate::layer_style::CONTOURS.len();
    if row < standard {
        return Err(bad(cmd, "the standard contours can't be renamed, deleted or moved"));
    }
    let at = row - standard;
    if at < s.presets().contours.len() { Ok(at) } else { Err(bad(cmd, format!("no preset {row}"))) }
}

/// Preset Manager: renames the user contour at row `row`; the name is made unique as a new contour's is.
pub(crate) fn manager_rename(s: &mut Session, row: usize, name: &str, cmd: &str) -> Result<()> {
    let at = user_row(s, row, cmd)?;
    let lib = &mut s.presets_mut().contours;
    let others: Vec<Contour> = lib.iter().enumerate().filter(|(i, _)| *i != at).map(|(_, c)| c.clone()).collect();
    let name = unique(&others, &clip(name));
    lib[at] = named(lib[at].clone(), &name);
    presets_changed(s);
    Ok(())
}

/// Preset Manager: deletes the user contour at row `row`.
pub(crate) fn manager_delete(s: &mut Session, row: usize, cmd: &str) -> Result<()> {
    let at = user_row(s, row, cmd)?;
    s.presets_mut().contours.remove(at);
    presets_changed(s);
    Ok(())
}

/// Preset Manager: moves the user contour at row `row` to row `to`, kept after the standard contours.
pub(crate) fn manager_move(s: &mut Session, row: usize, to: usize, cmd: &str) -> Result<()> {
    let at = user_row(s, row, cmd)?;
    let to = to.saturating_sub(crate::layer_style::CONTOURS.len());
    crate::move_item(&mut s.presets_mut().contours, at, to);
    presets_changed(s);
    Ok(())
}

/// The user contours as they were when last loaded or saved (#26029), in a session slot. `None`: not loaded or saved
/// in this session, so the library a session starts with, empty, is what a change is measured against.
#[derive(Default)]
struct LoadedContours(Option<Vec<Contour>>);

/// Notes the user contours as they are now as loaded or saved: [`contours_changed`] is false until the next change.
pub fn mark_contours_loaded(s: &mut Session) {
    let now = s.presets().contours.clone();
    s.slot_or_default_mut::<LoadedContours>().0 = Some(now);
}

/// Whether the user contours differ from what they were when last loaded (the preferences at startup, a reset, a set or
/// a file) or saved: only then does replacing them ask to save them first. An append onto contours that already
/// differed leaves them changed, since the contours they held still are in no file.
pub fn contours_changed(s: &Session) -> bool {
    match &s.slot_or_default::<LoadedContours>().0 {
        Some(loaded) => *loaded != s.presets().contours,
        None => !s.presets().contours.is_empty(),
    }
}

/// The id `layer.layerStyle.contours.loadSet` takes for [`contour_set`].
pub const CONTOUR_SET: &str = "contours";

/// The named contour set the Preset Manager offers (#26029): curves of our own design and names, none of them a
/// standard contour's.
pub fn contour_set() -> Vec<Contour> {
    const SET: [(&str, &[[f64; 2]]); 6] = [
        ("Soft Shoulder", &[[0.0, 0.0], [0.5, 0.85], [1.0, 1.0]]),
        ("Late Rise", &[[0.0, 0.0], [0.6, 0.1], [1.0, 1.0]]),
        ("Plateau", &[[0.0, 0.0], [0.3, 1.0], [0.7, 1.0], [1.0, 0.0]]),
        ("Twin Peaks", &[[0.0, 0.0], [0.25, 1.0], [0.5, 0.2], [0.75, 1.0], [1.0, 0.0]]),
        ("Notch", &[[0.0, 1.0], [0.45, 1.0], [0.5, 0.0], [0.55, 1.0], [1.0, 1.0]]),
        ("Ripple", &[[0.0, 0.0], [0.2, 0.8], [0.4, 0.3], [0.6, 0.8], [0.8, 0.3], [1.0, 1.0]]),
    ];
    SET.iter().filter_map(|(name, points)| contour_from_param(&json!({"name": name, "points": points}))).collect()
}

/// The `mode` param of a reset or a set: `"replace"` or `"append"`, else `default` when it is left out (`None`: it is
/// required). `true` for replace.
fn replace_mode(p: &Value, cmd: &str, default: Option<bool>) -> Result<bool> {
    match p.get("mode") {
        None | Some(Value::Null) => default.ok_or_else(|| bad(cmd, "missing `mode` (\"append\" or \"replace\")")),
        Some(Value::String(m)) if m == "replace" => Ok(true),
        Some(Value::String(m)) if m == "append" => Ok(false),
        Some(other) => Err(bad(cmd, format!("`mode` is \"append\" or \"replace\", not {other}"))),
    }
}

/// Puts `set` into the library: in place of the user contours, or after them; each name is made unique as a new
/// contour's is, and the library stops at [`MAX_USER_CONTOURS`]. The stored names.
fn take_in(s: &mut Session, set: Vec<Contour>, replace: bool) -> Vec<String> {
    let unsaved = contours_changed(s);
    let mut lib = if replace { Vec::new() } else { s.presets().contours.clone() };
    let mut names = Vec::new();
    for c in set {
        if lib.len() >= MAX_USER_CONTOURS {
            break;
        }
        let n = name_of(&c).to_string();
        names.push(add(&mut lib, c, &n));
    }
    s.presets_mut().contours = lib;
    if replace || !unsaved {
        mark_contours_loaded(s);
    }
    presets_changed(s);
    names
}

/// `layer.layerStyle.contours.reset`: the default contours. Replace leaves only the standard contours (they are always
/// listed); append adds copies of the standard contours after the user contours.
fn reset(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.layerStyle.contours.reset";
    let replace = replace_mode(p, CMD, Some(true))?;
    let set = if replace { Vec::new() } else { crate::layer_style::CONTOURS.iter().filter_map(|(name, _)| builtin_contour(name)).collect() };
    let added = take_in(s, set, replace);
    Ok(json!({"added": added, "count": s.presets().contours.len()}))
}

/// `layer.layerStyle.contours.loadSet`: the named set ([`contour_set`]) in place of the user contours, or after them.
fn load_set(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.layerStyle.contours.loadSet";
    match str_param(p, "set") {
        Some(CONTOUR_SET) => {}
        Some(other) => return Err(bad(CMD, format!("no contour set \"{other}\" (sets: \"{CONTOUR_SET}\")"))),
        None => return Err(bad(CMD, "missing `set`")),
    }
    let replace = replace_mode(p, CMD, None)?;
    let added = take_in(s, contour_set(), replace);
    Ok(json!({"added": added, "count": s.presets().contours.len()}))
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let lib = &s.presets().contours;
    Ok(json!({
        "count": lib.len(),
        "contours": lib.iter().map(|c| json!({"name": name_of(c), "contour": contour_param(c)})).collect::<Vec<_>>(),
        "changed": contours_changed(s),
    }))
}

fn new(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.layerStyle.contours.new";
    let c = contour_from_param(p.get("contour").ok_or_else(|| bad(CMD, "missing `contour` (a standard contour's name or a curve object)"))?)
        .ok_or_else(|| bad(CMD, "`contour` is not a usable contour (unknown name, or a curve with fewer than 2 or more than 64 points)"))?;
    if s.presets().contours.len() >= MAX_USER_CONTOURS {
        return Err(bad(CMD, format!("the contour library is full ({MAX_USER_CONTOURS} contours)")));
    }
    let name = match p.get("name") {
        None | Some(Value::Null) => format!("Contour {}", s.presets().contours.len() + 1),
        Some(Value::String(n)) if !n.trim().is_empty() => n.trim().to_string(),
        Some(_) => return Err(bad(CMD, "`name` must be a non-empty string")),
    };
    let name = add(&mut s.presets_mut().contours, c, &name);
    presets_changed(s);
    let contour = s.presets().contours.last().map(contour_param).unwrap_or(Value::Null);
    Ok(json!({"name": name, "contour": contour, "count": s.presets().contours.len()}))
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.layerStyle.contours.delete";
    let name = str_param(p, "name").ok_or_else(|| bad(CMD, "missing `name`"))?;
    let at = s
        .presets()
        .contours
        .iter()
        .position(|c| name_of(c) == name)
        .ok_or_else(|| bad(CMD, format!("no user contour \"{name}\" (see layer.layerStyle.contours.list)")))?;
    s.presets_mut().contours.remove(at);
    presets_changed(s);
    Ok(json!({"deleted": name, "count": s.presets().contours.len()}))
}

fn load(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.layerStyle.contours.load";
    let replace = match str_param(p, "mode") {
        None | Some("append") => false,
        Some("replace") => true,
        Some(m) => return Err(bad(CMD, format!("unknown mode `{m}` (append|replace)"))),
    };
    let (bytes, _) = crate::preset_import_cmds::file_bytes(p, CMD, ".shc file")?;
    let found = contours_from_shc(&bytes)?;
    let loaded: Vec<Contour> = found.iter().filter_map(contour_from_param).collect();
    if loaded.is_empty() {
        return Err(bad(CMD, "the file holds no usable contours"));
    }
    let unsaved = contours_changed(s);
    let mut lib = if replace { Vec::new() } else { s.presets().contours.clone() };
    let mut names = Vec::new();
    for c in loaded {
        if lib.len() >= MAX_USER_CONTOURS {
            break;
        }
        let n = name_of(&c).to_string();
        names.push(add(&mut lib, c, &n));
    }
    s.presets_mut().contours = lib;
    if replace || !unsaved {
        mark_contours_loaded(s);
    }
    presets_changed(s);
    Ok(json!({"loaded": names, "count": s.presets().contours.len(), "skipped": found.len() - names.len()}))
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.layerStyle.contours.save";
    let whole = matches!(p.get("names"), None | Some(Value::Null));
    let written = match p.get("written") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(CMD, "`written` must be true or false")),
    };
    if written {
        // The caller wrote the bytes of an earlier save to `path` itself: only now is the whole library saved.
        let path = str_param(p, "path").ok_or_else(|| bad(CMD, "`written` needs the `path` of the file the caller wrote"))?;
        if !whole {
            return Err(bad(CMD, "`written` records the whole library as saved: leave out `names`"));
        }
        mark_contours_loaded(s);
        return Ok(json!({"count": s.presets().contours.len(), "path": path}));
    }
    let lib: Vec<&Contour> = match p.get("names") {
        None | Some(Value::Null) => s.presets().contours.iter().collect(),
        Some(Value::Array(a)) => {
            let mut v = Vec::new();
            for n in a {
                let n = n.as_str().ok_or_else(|| bad(CMD, "`names` must be strings"))?;
                v.push(s.presets().contours.iter().find(|c| name_of(c) == n).ok_or_else(|| bad(CMD, format!("no user contour \"{n}\"")))?);
            }
            v
        }
        Some(_) => return Err(bad(CMD, "`names` must be a list of contour names")),
    };
    if lib.is_empty() {
        return Err(bad(CMD, "there are no user contours to save"));
    }
    let bytes = contour_to_shc_all(&lib)?;
    let mut out = json!({"count": lib.len(), "bytes": bytes.len()});
    match str_param(p, "path") {
        Some(path) => {
            crate::file_cmds::write_file(path, &bytes)?;
            if whole {
                mark_contours_loaded(s);
            }
            out["path"] = json!(path);
        }
        None => out["data"] = json!(photocraft_paint::tile::b64_encode(&bytes)),
    }
    Ok(out)
}

/// Contour library command specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "layer.layerStyle.contours.list",
            label: "List User Contours",
            menu: &[],
            shortcut: None,
            params: "{} → {count, contours:[{name, contour: curve object usable as any `contour` param}], changed (the user contours differ from when they were last loaded or saved: a reset, a set or a file in place of them, or appended to unchanged ones, and a save to a `path` of the whole library, count as that; returned bytes do not)}",
            enabled: always,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: "layer.layerStyle.contours.new",
            label: "New Contour…",
            menu: &[],
            shortcut: None,
            params: r##"{"contour":name|{"name":str,"points":[[in 0..1,out 0..1],…],"corners":[bool,…]},"name":str?="Contour N"} → {name (made unique, never a standard contour's name), contour, count} (Contour Editor › New…)"##,
            enabled: always,
            run: new,
            journal: true,
        },
        CommandSpec {
            id: "layer.layerStyle.contours.delete",
            label: "Delete Contour",
            menu: &[],
            shortcut: None,
            params: r##"{"name":str} → {deleted, count}"##,
            enabled: always,
            run: delete,
            journal: true,
        },
        CommandSpec {
            id: "layer.layerStyle.contours.load",
            label: "Load Contours…",
            menu: &[],
            shortcut: None,
            params: r##"{"path":".shc file"?,"data":base64 bytes?,"mode":"append"|"replace"="append"} → {loaded, count, skipped} (picker menu: Load Contours… / Replace Contours…)"##,
            enabled: always,
            run: load,
            journal: true,
        },
        CommandSpec {
            id: "layer.layerStyle.contours.save",
            label: "Save Contours…",
            menu: &[],
            shortcut: None,
            params: r##"{"path":".shc file"?,"names":[str]?=all,"written":bool?=false} → {count, bytes, path | data (base64 when no path)} (only a file of every contour, written to `path` or, with `written` and its `path`, by the caller from the returned bytes, counts as saved for `changed` of layer.layerStyle.contours.list; `written` writes nothing and takes no `names`)"##,
            enabled: always,
            run: save,
            journal: false,
        },
        CommandSpec {
            id: "layer.layerStyle.contours.reset",
            label: "Reset Contours",
            menu: &[],
            shortcut: None,
            params: r##"{"mode":"replace|append"="replace"} → {added, count} (replace leaves only the standard contours; append adds copies of the standard contours after the user contours, a taken name gets " 2", " 3"…)"##,
            enabled: always,
            run: reset,
            journal: true,
        },
        CommandSpec {
            id: "layer.layerStyle.contours.loadSet",
            label: "Load Contour Set",
            menu: &[],
            shortcut: None,
            params: r##"{"set":"contours","mode":"replace|append"} → {added, count} (the named contour set in place of the user contours, or after them; a taken name gets " 2", " 3"…)"##,
            enabled: always,
            run: load_set,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(name: &str) -> Value {
        json!({"name": name, "points": [[0.0, 0.0], [0.3, 0.9], [1.0, 1.0]], "corners": [false, true, false]})
    }

    #[test]
    fn new_save_load_round_trips_and_names_stay_unique() {
        let mut s = crate::session();
        let r = new(&mut s, &json!({"contour": curve("x"), "name": "Ramp"})).unwrap();
        assert_eq!(r["name"], "Ramp");
        // A standard contour's name can't be shadowed; repeats get a suffix.
        assert_eq!(new(&mut s, &json!({"contour": curve("x"), "name": "Cone"})).unwrap()["name"], "Cone 2");
        assert_eq!(new(&mut s, &json!({"contour": "Ring", "name": "Ramp"})).unwrap()["name"], "Ramp 2");
        let saved = save(&mut s, &json!({})).unwrap();
        let data = saved["data"].clone();
        assert_eq!(saved["count"], 3);
        // Replace swaps the library for the file's contours; the curve and its corner survive.
        delete(&mut s, &json!({"name": "Ramp"})).unwrap();
        let r = load(&mut s, &json!({"data": data, "mode": "replace"})).unwrap();
        assert_eq!(r["count"], 3);
        let c = contour_from_param(&list(&mut s, &json!({})).unwrap()["contours"][0]["contour"]).unwrap();
        assert!(c.is_corner(1));
        // Appending the same file again keeps every name unique.
        let r = load(&mut s, &json!({"data": data})).unwrap();
        assert_eq!(r["count"], 6);
        let names: std::collections::HashSet<_> = s.presets().contours.iter().map(|c| name_of(c).to_string()).collect();
        assert_eq!(names.len(), 6);
    }

    #[test]
    fn library_persists_with_the_presets() {
        let mut s = crate::session();
        new(&mut s, &json!({"contour": curve("x"), "name": "Mine"})).unwrap();
        let saved = s.presets().to_json(&s);
        let mut t = crate::session();
        t.load_presets_json(saved);
        assert_eq!(t.presets().contours.len(), 1);
        assert_eq!(name_of(&t.presets().contours[0]), "Mine");
        assert_eq!(t.presets().contours, s.presets().contours);
    }

    #[test]
    fn bad_params_are_errors_not_panics() {
        let mut s = crate::session();
        for p in
            [json!({}), json!({"contour": 5}), json!({"contour": "Nope"}), json!({"contour": {"points": [[0, 0]]}}), json!({"contour": curve("x"), "name": 3})]
        {
            assert!(new(&mut s, &p).is_err(), "{p}");
        }
        assert!(delete(&mut s, &json!({"name": "ghost"})).is_err());
        assert!(delete(&mut s, &json!({})).is_err());
        assert!(save(&mut s, &json!({})).is_err(), "empty library");
        new(&mut s, &json!({"contour": curve("x"), "name": "Existing"})).unwrap();
        let before = s.presets().contours.clone();
        for p in [
            json!({}),
            json!({"data": 3}),
            json!({"data": "!!"}),
            json!({"data": "AAAA"}),
            json!({"data": "AAAA", "mode": "replace"}),
            json!({"data": "AAAA", "mode": "x"}),
            json!({"path": "/nonexistent/x.shc"}),
        ] {
            assert!(load(&mut s, &p).is_err(), "{p}");
            assert_eq!(s.presets().contours, before, "{p}");
        }
        assert_eq!(s.presets().contours, before);
        let big = from_json(&json!([{"points": [[0, 0]]}, "Ring", 7, {"name": "Cone", "points": [[0, 0], [1, 1]]}]));
        assert_eq!(big.len(), 1);
        assert_eq!(name_of(&big[0]), "Cone 2");
    }
    #[test]
    fn malformed_persisted_library_keeps_existing_contours() {
        let mut s = crate::session();
        new(&mut s, &json!({"contour": curve("x"), "name": "Existing"})).unwrap();
        let before = s.presets().contours.clone();
        for value in [json!(null), json!(3), json!("bad"), json!({})] {
            s.load_presets_json(json!({"contours": value}));
            assert_eq!(s.presets().contours, before);
        }
        s.load_presets_json(json!({"contours": []}));
        assert!(s.presets().contours.is_empty());
    }
}
