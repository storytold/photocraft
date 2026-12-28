//! Named custom paper sizes for Print. They persist with the other presets in the preferences
//! document; the Print dialog lists them in its Paper menu after the built-in papers. `file.print`
//! itself still takes a built-in paper name or `[width, height]` in points, so a recorded print
//! replays the same paper on a machine without the preset.

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::presets::{always, bad, req_str};
use crate::{Result, Session};

const MAX_PRESETS: usize = 256;

/// The largest paper side a preset may have, in points (200 in), as the Print dialog's custom rows allow.
pub const MAX_SIDE: f64 = 14_400.0;

/// One saved paper: its unrotated (portrait) size in points, as `file.print` takes a custom paper.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct PaperPreset {
    pub name: String,
    pub width: f64,
    pub height: f64,
}

impl PaperPreset {
    /// The `paper` value `file.print` takes for this preset.
    pub fn paper(&self) -> Value {
        json!([self.width, self.height])
    }
}

/// Whether two preset names are the same preset, so the Paper menu never lists two entries that read alike: equal as
/// [`name_key`] makes them. That is lower case plus the search folding's own mappings, not the full Unicode case
/// folding table: `Étiquette` and `étiquette`, `ΟΣ` and `ος`, `İnvoice` and `Invoice`, full-width `Ａ4` and `A4`, `١`
/// and `1`, and names that differ only by an invisible character such as a zero-width joiner all match. Accents still
/// count: `é` is not `e`.
pub fn same_name(a: &str, b: &str) -> bool {
    name_key(a) == name_key(b)
}

/// What a name reads as, for comparing names: craft-i18n's search folding with accents kept (`Folder::key`), without
/// the default-ignorable characters that folding keeps (the Khmer inherent vowels, the Hangul fillers).
pub(crate) fn name_key(name: &str) -> String {
    let key: String = craft_i18n::Folder::new("und").keep_accents().key(name).chars().filter(|c| !default_ignorable(*c)).collect();
    key.trim().to_string()
}

fn checked_name(name: &str) -> std::result::Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > crate::brush_preset_cmds::MAX_NAME {
        return Err("Preset names must contain 1–255 characters after trimming".into());
    }
    // A name of only invisible characters would show as a blank entry in the Paper menu. The blank Braille pattern
    // draws as a space too.
    if name_key(name).chars().all(|c| c.is_whitespace() || c == '\u{2800}') {
        return Err("Preset names must contain a visible character".into());
    }
    // A built-in paper (its key, an alias or the label the Paper menu shows) and the dialog's Custom entry keep their
    // own names, so the Paper menu never lists two papers under one name. Names that read alike count, as in
    // [`same_name`]: full-width `Ａ4` is `A4`.
    if crate::print_cmds::is_built_in_paper_name(name) || same_name(name, "custom") {
        return Err(format!("`{name}` is the name of a built-in paper"));
    }
    Ok(name.into())
}

/// Unicode's Default_Ignorable_Code_Point characters (DerivedCoreProperties.txt, Unicode 16), which draw nothing.
fn default_ignorable(c: char) -> bool {
    matches!(c as u32,
        0x00AD | 0x034F | 0x061C | 0x115F..=0x1160 | 0x17B4..=0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F
        | 0x202A..=0x202E | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFF8
        | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

fn checked_side(key: &str, v: f64) -> std::result::Result<f64, String> {
    let min = crate::print_cmds::MIN_PAPER_SIDE;
    if !v.is_finite() || v <= min || v > MAX_SIDE {
        return Err(format!("`{key}` must be more than {min} and at most {MAX_SIDE} points"));
    }
    Ok(v)
}

fn checked(preset: &PaperPreset) -> std::result::Result<PaperPreset, String> {
    Ok(PaperPreset { name: checked_name(&preset.name)?, width: checked_side("width", preset.width)?, height: checked_side("height", preset.height)? })
}

/// Read entries independently so a damaged preset cannot discard other presets or preferences.
pub(crate) fn load(value: Value) -> Vec<PaperPreset> {
    let Some(entries) = value.as_array() else { return Vec::new() };
    let mut presets: Vec<PaperPreset> = Vec::new();
    let mut names = std::collections::HashSet::new();
    for entry in entries {
        if presets.len() >= MAX_PRESETS {
            break;
        }
        let Ok(preset) = serde_json::from_value::<PaperPreset>(entry.clone()) else { continue };
        let Ok(preset) = checked(&preset) else { continue };
        if names.insert(name_key(&preset.name)) {
            presets.push(preset);
        }
    }
    presets
}

fn index_of(s: &Session, name: &str, cmd: &str) -> Result<usize> {
    s.presets().paper_presets.iter().position(|pr| same_name(&pr.name, name.trim())).ok_or_else(|| bad(cmd, "No such paper preset"))
}

fn side(p: &Value, key: &str, cmd: &str) -> Result<f64> {
    let v = p.get(key).and_then(Value::as_f64).ok_or_else(|| bad(cmd, format!("`{key}` must be a number of points")))?;
    checked_side(key, v).map_err(|e| bad(cmd, e))
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "file.print.paperPresets.save";
    let name = checked_name(req_str(p, "name", CMD)?).map_err(|e| bad(CMD, e))?;
    let (width, height) = (side(p, "width", CMD)?, side(p, "height", CMD)?);
    if s.presets().paper_presets.len() >= MAX_PRESETS && s.presets().paper_presets.iter().all(|pr| !same_name(&pr.name, &name)) {
        return Err(bad(CMD, format!("At most {MAX_PRESETS} paper presets can be saved")));
    }
    let preset = PaperPreset { name: name.clone(), width, height };
    if let Some(existing) = s.presets_mut().paper_presets.iter_mut().find(|pr| same_name(&pr.name, &name)) {
        *existing = preset.clone();
    } else {
        s.presets_mut().paper_presets.push(preset.clone());
    }
    presets_changed(s);
    Ok(json!({"preset": preset, "paper": preset.paper()}))
}

fn get(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "file.print.paperPresets.get";
    let index = index_of(s, req_str(p, "name", CMD)?, CMD)?;
    let preset = &s.presets().paper_presets[index];
    Ok(json!({"preset": preset, "paper": preset.paper()}))
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "file.print.paperPresets.delete";
    let index = index_of(s, req_str(p, "name", CMD)?, CMD)?;
    let removed = s.presets_mut().paper_presets.remove(index);
    presets_changed(s);
    Ok(json!({"deleted": removed.name}))
}

/// Renames in place, so the preset keeps its place in the Paper menu. Another preset's name (ignoring
/// case) is refused; a change of case of the preset's own name is allowed.
fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "file.print.paperPresets.rename";
    let index = index_of(s, req_str(p, "name", CMD)?, CMD)?;
    let new_name = checked_name(req_str(p, "newName", CMD)?).map_err(|e| bad(CMD, e))?;
    if s.presets().paper_presets.iter().enumerate().any(|(at, pr)| at != index && same_name(&pr.name, &new_name)) {
        return Err(bad(CMD, "Another paper preset has that name"));
    }
    s.presets_mut().paper_presets[index].name = new_name;
    presets_changed(s);
    Ok(json!({"preset": s.presets().paper_presets[index]}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "file.print.paperPresets.list",
            label: "List Paper Presets",
            menu: &[],
            shortcut: None,
            params: "{} -> {presets: [{name, width, height}]} (points, portrait)",
            enabled: always,
            run: |s, _| Ok(json!({"presets": s.presets().paper_presets})),
            journal: false,
        },
        CommandSpec {
            id: "file.print.paperPresets.get",
            label: "Get Paper Preset",
            menu: &[],
            shortcut: None,
            params: r#"{"name":str} -> {preset, paper: [w,h] pt} (paper is file.print's "paper" for it)"#,
            enabled: always,
            run: get,
            journal: false,
        },
        CommandSpec {
            id: "file.print.paperPresets.save",
            label: "Save Paper Preset",
            menu: &[],
            shortcut: None,
            params: r#"{"name":str (not a built-in paper's),"width":pt,"height":pt (portrait; each more than 36 and at most 14400)} -> {preset, paper} (a saved name is replaced)"#,
            enabled: always,
            run: save,
            journal: false,
        },
        CommandSpec {
            id: "file.print.paperPresets.delete",
            label: "Delete Paper Preset",
            menu: &[],
            shortcut: None,
            params: r#"{"name":str}"#,
            enabled: always,
            run: delete,
            journal: false,
        },
        CommandSpec {
            id: "file.print.paperPresets.rename",
            label: "Rename Paper Preset",
            menu: &[],
            shortcut: None,
            params: r#"{"name":str,"newName":str} (the preset keeps its place in the list; another preset's name is refused)"#,
            enabled: always,
            run: rename,
            journal: false,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::SavedPrefsExt;

    #[test]
    fn presets_round_trip_through_the_preferences_document() {
        let mut s = crate::session();
        s.execute("file.print.paperPresets.save", json!({"name": "  Square card  ", "width": 400, "height": 400})).unwrap();
        let again = s.execute("file.print.paperPresets.save", json!({"name": "square CARD", "width": 432.5, "height": 500})).unwrap();
        assert_eq!(again["paper"], json!([432.5, 500.0]), "the preset answers with the paper file.print takes");
        assert_eq!(s.presets().paper_presets.len(), 1, "saving the same name replaces it");

        let mut restored = crate::session();
        restored.load_prefs_json(&s.prefs_to_json()).unwrap();
        let listed = restored.execute("file.print.paperPresets.list", json!({})).unwrap();
        assert_eq!(listed["presets"], json!([{"name": "square CARD", "width": 432.5, "height": 500.0}]));
        let got = restored.execute("file.print.paperPresets.get", json!({"name": "Square Card"})).unwrap();
        assert_eq!(got["paper"], json!([432.5, 500.0]));

        restored.execute("file.print.paperPresets.delete", json!({"name": "square card"})).unwrap();
        let mut after = crate::session();
        after.load_prefs_json(&restored.prefs_to_json()).unwrap();
        assert!(after.presets().paper_presets.is_empty(), "a deleted preset stays deleted after a relaunch");

        // Restoring a settings file written before paper presets existed leaves none, rather than keeping the session's.
        let mut older: Value = serde_json::from_str(&s.prefs_to_json()).unwrap();
        fn drop_key(v: &mut Value, key: &str) {
            match v {
                Value::Object(m) => {
                    m.remove(key);
                    m.values_mut().for_each(|v| drop_key(v, key));
                }
                Value::Array(a) => a.iter_mut().for_each(|v| drop_key(v, key)),
                _ => {}
            }
        }
        drop_key(&mut older, "paper_presets");
        assert!(!s.presets().paper_presets.is_empty());
        s.load_prefs_json(&older.to_string()).unwrap();
        assert!(s.presets().paper_presets.is_empty(), "a file without paper presets restores none");
    }

    #[test]
    fn renaming_keeps_the_position_and_refuses_another_presets_name() {
        let mut s = crate::session();
        for name in ["one", "two", "three"] {
            s.execute("file.print.paperPresets.save", json!({"name": name, "width": 300, "height": 400})).unwrap();
        }
        let names = |s: &Session| s.presets().paper_presets.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        s.execute("file.print.paperPresets.rename", json!({"name": "two", "newName": "second"})).unwrap();
        assert_eq!(names(&s), ["one", "second", "three"]);
        assert!(s.execute("file.print.paperPresets.rename", json!({"name": "second", "newName": "THREE"})).is_err());
        assert!(s.execute("file.print.paperPresets.rename", json!({"name": "second", "newName": "A4"})).is_err());
        assert_eq!(names(&s), ["one", "second", "three"], "a refused rename changes nothing");
        s.execute("file.print.paperPresets.rename", json!({"name": "second", "newName": "Second"})).unwrap();
        assert_eq!(names(&s), ["one", "Second", "three"], "a change of case of its own name is allowed");

        // Case is ignored beyond ASCII too: another spelling finds, replaces and blocks the same preset.
        s.execute("file.print.paperPresets.save", json!({"name": "Étiquette", "width": 300, "height": 400})).unwrap();
        assert!(s.execute("file.print.paperPresets.get", json!({"name": "étiquette"})).is_ok());
        s.execute("file.print.paperPresets.save", json!({"name": "ÉTIQUETTE", "width": 320, "height": 400})).unwrap();
        assert_eq!(names(&s), ["one", "Second", "three", "ÉTIQUETTE"], "saving another spelling replaces the preset");
        assert!(s.execute("file.print.paperPresets.rename", json!({"name": "one", "newName": "étiquette"})).is_err());
        // Case folding, not lowercasing: `Σ` and the final `ς` are one letter.
        s.execute("file.print.paperPresets.save", json!({"name": "ΟΣ", "width": 300, "height": 400})).unwrap();
        assert!(s.execute("file.print.paperPresets.get", json!({"name": "ος"})).is_ok());
        assert!(s.execute("file.print.paperPresets.get", json!({"name": "Etiquette"})).is_err(), "accents still count");
        assert!(s.execute("file.print.paperPresets.get", json!({"name": "ｔｈｒｅｅ"})).is_ok(), "full-width letters read as the same name");
    }

    #[test]
    fn bad_presets_are_refused_and_a_damaged_entry_is_dropped() {
        let mut s = crate::session();
        let save = |s: &mut Session, p: Value| s.execute("file.print.paperPresets.save", p);
        assert!(save(&mut s, json!({"name": "  ", "width": 300, "height": 400})).is_err());
        assert!(save(&mut s, json!({"name": "a4", "width": 300, "height": 400})).is_err(), "a built-in paper's name");
        assert!(save(&mut s, json!({"name": "はがき", "width": 300, "height": 400})).is_err(), "a built-in paper's alias");
        assert!(save(&mut s, json!({"name": "はか\u{3099}き", "width": 300, "height": 400})).is_err(), "the alias decomposed");
        assert!(save(&mut s, json!({"name": "4 × 6 in", "width": 300, "height": 400})).is_err(), "a built-in paper's menu label");
        assert!(save(&mut s, json!({"name": "JIS B5 (182 × 257 mm)", "width": 300, "height": 400})).is_err(), "a built-in paper's menu label");
        assert!(save(&mut s, json!({"name": "Custom", "width": 300, "height": 400})).is_err());
        assert!(save(&mut s, json!({"name": "Ａ4", "width": 300, "height": 400})).is_err(), "a built-in paper's name in full-width letters");
        assert!(save(&mut s, json!({"name": "ＣＵＳＴＯＭ", "width": 300, "height": 400})).is_err());
        assert!(save(&mut s, json!({"name": "Cus\u{200D}tom", "width": 300, "height": 400})).is_err(), "Custom with an invisible character");
        assert!(save(&mut s, json!({"name": "\u{200D}\u{200B}", "width": 300, "height": 400})).is_err(), "only invisible characters");
        assert!(save(&mut s, json!({"name": "\u{200D} \u{200B}", "width": 300, "height": 400})).is_err(), "only invisible characters and a space");
        assert!(save(&mut s, json!({"name": "\u{3164}\u{2800}", "width": 300, "height": 400})).is_err(), "only characters that draw as blanks");
        assert!(save(&mut s, json!({"name": "\u{17B4}\u{17B5}", "width": 300, "height": 400})).is_err(), "only default-ignorable characters");
        assert!(save(&mut s, json!({"name": "Cus\u{17B4}tom", "width": 300, "height": 400})).is_err(), "Custom with a retained ignorable");
        assert!(save(&mut s, json!({"name": "A\u{3164}4", "width": 300, "height": 400})).is_err(), "a built-in name with a Hangul filler");
        save(&mut s, json!({"name": "\u{17B4}Card", "width": 300, "height": 400})).expect("a name with visible text is free");
        save(&mut s, json!({"name": "Card", "width": 310, "height": 400})).unwrap();
        assert_eq!(s.presets().paper_presets.len(), 1, "names that read alike are one preset");
        s.execute("file.print.paperPresets.delete", json!({"name": "\u{17B4}Card"})).unwrap();

        let mut damaged = vec![json!("not an object"); MAX_PRESETS];
        damaged.push(json!({"name": "after the damaged ones", "width": 300.0, "height": 400.0}));
        assert_eq!(load(Value::Array(damaged)).len(), 1, "rejected entries do not use up the cap");
        assert!(save(&mut s, json!({"name": "4 × 6 İn", "width": 300, "height": 400})).is_err(), "a menu label that reads alike");
        assert!(save(&mut s, json!({"name": "x", "width": 36, "height": 400})).is_err(), "smaller than file.print prints");
        assert!(save(&mut s, json!({"name": "x", "width": 300, "height": 20_000})).is_err());
        assert!(save(&mut s, json!({"name": "x", "width": "300", "height": 400})).is_err());
        assert!(save(&mut s, json!({"name": "x", "width": 300})).is_err());
        assert!(s.presets().paper_presets.is_empty());
        save(&mut s, json!({"name": "4 × 6 in card", "width": 300, "height": 400})).expect("a name that only contains a paper's label is free");
        s.execute("file.print.paperPresets.delete", json!({"name": "4 × 6 in card"})).unwrap();
        assert!(s.execute("file.print.paperPresets.delete", json!({"name": "missing"})).is_err());

        let loaded = load(json!([
            {"name": "ok", "width": 300.0, "height": 400.0},
            {"name": "OK", "width": 310.0, "height": 400.0},
            {"name": "tiny", "width": 1.0, "height": 400.0},
            {"name": "letter", "width": 300.0, "height": 400.0},
            {"name": "Ｌｅｔｔｅｒ", "width": 300.0, "height": 400.0},
            {"name": "\u{200B}", "width": 300.0, "height": 400.0},
            "not an object"
        ]));
        assert_eq!(loaded, [PaperPreset { name: "ok".into(), width: 300.0, height: 400.0 }]);
    }

    /// A preset's paper is what `file.print` lays the page out on.
    #[test]
    fn a_saved_preset_prints_at_its_size() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
        let paper = s.execute("file.print.paperPresets.save", json!({"name": "Card", "width": 252, "height": 360})).unwrap()["paper"].clone();
        let r = s.execute("file.print", json!({"paper": paper, "orientation": "landscape", "dryRun": true})).unwrap();
        assert_eq!(r["paper"], json!([360.0, 252.0]), "landscape turns the wider side across");
    }
}
