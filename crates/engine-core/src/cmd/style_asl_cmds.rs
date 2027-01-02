//! Styles panel › Import Styles… / Export Styles…: Photoshop layer style libraries (`.asl`).
//!
//! - `style.presets.importAsl` adds every style of an `.asl` file to the Styles library as one
//!   group (named after the file; a group of that name stays and the new one is numbered
//!   "<name> 2"), and the patterns embedded in the file to the pattern library so the styles'
//!   Pattern Overlays, pattern strokes and bevel textures render. A malformed file changes nothing.
//! - `style.presets.exportAsl` writes styles (all, one group or named ones) as an `.asl`, with the
//!   patterns their effects use.
//!
//! The container lives in `craft-psd` (`asl`), the mapping onto effects in `photocraft-io`
//! (`asl_map`).

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::presets::styles::StylePreset;
use crate::presets::{Group, find, unique_name};
use crate::{EngineError, Result, Session};
use photocraft_io::asl_map::{self, AslStyle};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

fn has_styles(s: &Session) -> std::result::Result<(), String> {
    if s.presets().styles.iter().any(|g| !g.items.is_empty()) { Ok(()) } else { Err("no styles".into()) }
}

const IMPORT: &str = "style.presets.importAsl";
const EXPORT: &str = "style.presets.exportAsl";

fn import(s: &mut Session, p: &Value) -> Result<Value> {
    let (bytes, stem) = crate::preset_import_cmds::file_bytes(p, IMPORT, ".asl file")?;
    let group = match p.get("group") {
        Some(v) => v.as_str().map(str::trim).filter(|g| !g.is_empty()).ok_or_else(|| bad(IMPORT, "`group` must be a non-empty string"))?.to_string(),
        None if !stem.trim().is_empty() => stem.trim().to_string(),
        None => "Imported Styles".to_string(),
    };
    let replace = match p.get("replace") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(IMPORT, "`replace` must be a boolean"))?,
    };
    // A file named like a built-in group ("Basics.asl") goes to "Basics 2": built-ins are never replaced.
    // A group of the same name that is not built in stays as it is and the file's styles come as
    // "<group> 2", "<group> 3"… at the end of the list, unless `replace` drops it (#30935; as for gradients and brushes).
    let builtin: Vec<String> = crate::presets::styles::builtin().into_iter().map(|g| g.name).collect();
    let group = {
        let taken = |n: &str| builtin.iter().any(|b| b == n) || (!replace && s.presets().styles.iter().any(|g| g.name == n));
        crate::presets::unique_name_by(&group, taken)
    };
    let imp = asl_map::read_asl(&bytes).map_err(|e| bad(IMPORT, e))?;
    if imp.styles.is_empty() {
        return Err(bad(IMPORT, "the file holds no styles"));
    }
    // Everything is checked: change the library.
    let pattern_ids: Vec<String> = imp.patterns.iter().map(|pat| pat.id.clone()).collect();
    s.patterns.upsert_all(imp.patterns);
    let styles = &mut s.presets_mut().styles;
    if replace {
        styles.retain(|g| g.name != group);
    }
    let gi = match styles.iter().position(|g| g.name == group) {
        Some(i) => i,
        None => {
            styles.push(Group::new(&group, Vec::new()));
            styles.len() - 1
        }
    };
    let mut names = Vec::with_capacity(imp.styles.len());
    for st in imp.styles {
        // Agents address styles by name: keep names unique across the library.
        let name = unique_name(styles, &st.name);
        names.push(name.clone());
        let preset = StylePreset {
            name,
            effects: st.effects,
            blend: st.blend,
            fill_opacity: st.fill_opacity,
            opacity: st.opacity,
            effects_scale: st.effects_scale,
            builtin_reset: false,
        };
        if let Some(g) = styles.get_mut(gi) {
            g.items.push(preset);
        }
    }
    presets_changed(s);
    Ok(json!({"group": group, "imported": names, "count": names.len(), "patterns": pattern_ids, "warnings": imp.warnings}))
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let group = match p.get("group") {
        None => None,
        Some(v) => Some(v.as_str().ok_or_else(|| bad(EXPORT, "`group` must be a string"))?),
    };
    let chosen: Vec<StylePreset> = match p.get("styles") {
        Some(v) => {
            let list = v.as_array().ok_or_else(|| bad(EXPORT, "`styles` must be a list of style names"))?;
            list.iter()
                .map(|n| {
                    let name = n.as_str().ok_or_else(|| bad(EXPORT, "`styles` must be a list of style names"))?;
                    let (gi, ii) =
                        find(&s.presets().styles, name, group).ok_or_else(|| bad(EXPORT, format!("no style \"{name}\" (see style.presets.list)")))?;
                    s.presets().styles.get(gi).and_then(|g| g.items.get(ii)).cloned().ok_or_else(|| bad(EXPORT, format!("no style \"{name}\"")))
                })
                .collect::<Result<_>>()?
        }
        None => match group {
            Some(g) => s.presets().styles.iter().find(|x| x.name == g).ok_or_else(|| bad(EXPORT, format!("no style group \"{g}\"")))?.items.clone(),
            None => s.presets().styles.iter().flat_map(|g| g.items.iter().cloned()).collect(),
        },
    };
    if chosen.is_empty() {
        return Err(bad(EXPORT, "no styles to export"));
    }
    // The patterns the styles use, from the open document or the library.
    let all_fx: Vec<photocraft_doc::Effect> = chosen.iter().flat_map(|st| st.effects.iter().cloned()).collect();
    let mut patterns: Vec<photocraft_doc::Pattern> = Vec::new();
    let mut warnings = Vec::new();
    for (name, id) in asl_map::referenced_patterns(&all_fx) {
        let key = if id.is_empty() { &name } else { &id };
        match crate::pattern_cmds::resolve(s, key).filter(|_| !key.is_empty()) {
            Some(pat) if !patterns.iter().any(|q| q.id == pat.id) => patterns.push(pat),
            Some(_) => {}
            None => warnings.push(format!("pattern \"{}\" was not found and is not included", if name.is_empty() { &id } else { &name })),
        }
    }
    let styles: Vec<AslStyle> = chosen
        .iter()
        .map(|st| AslStyle {
            name: st.name.clone(),
            effects: st.effects.clone(),
            blend: st.blend,
            opacity: st.opacity,
            fill_opacity: st.fill_opacity,
            effects_scale: st.effects_scale,
        })
        .collect();
    let bytes = asl_map::write_asl(&styles, &patterns).map_err(|e| bad(EXPORT, e))?;
    let mut out = json!({"count": styles.len(), "bytes": bytes.len(), "patterns": patterns.len(), "warnings": warnings});
    match p.get("path") {
        Some(v) => {
            let path = v.as_str().filter(|x| !x.trim().is_empty()).ok_or_else(|| bad(EXPORT, "`path` must be a non-empty string"))?;
            crate::file_cmds::write_file(path, &bytes)?;
            out["path"] = json!(path);
        }
        None => out["data"] = json!(photocraft_paint::tile::b64_encode(&bytes)),
    }
    Ok(out)
}

/// `.asl` command specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: IMPORT,
            label: "Import Styles…",
            menu: &[],
            shortcut: None,
            params: r##"{"path":".asl file"?,"data":base64 bytes?,"group":string?=file name (a built-in group's name becomes "<name> 2": built-ins are never replaced),"replace":bool=false (true: first delete the group of the same name; false: the styles come as a new group "<group> 2" beside it, and the existing group stays as it is)} → {group, imported, count, patterns (ids added to the pattern library), warnings}"##,
            enabled: always,
            run: import,
            journal: true,
        },
        CommandSpec {
            id: EXPORT,
            label: "Export Styles…",
            menu: &[],
            shortcut: None,
            params: r##"{"group":name? (only that group),"styles":[names]? (only these),"path":".asl file"? (else the bytes come back as base64 `data`)} → {count, bytes, patterns, warnings, path|data}"##,
            enabled: has_styles,
            run: export,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_paint::tile::{b64_decode, b64_encode};

    fn session() -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s
    }

    #[test]
    fn export_then_import_round_trips_a_group() {
        let mut s = session();
        let before = s.presets().styles.clone();
        let r = s.execute(EXPORT, json!({"group": "Text Effects"})).unwrap();
        let n = before.iter().find(|g| g.name == "Text Effects").unwrap().items.len();
        assert_eq!(r["count"], n);
        let data = r["data"].as_str().unwrap().to_string();
        let r = s.execute(IMPORT, json!({"data": data, "group": "Back"})).unwrap();
        assert_eq!(r["count"], n);
        let back = s.presets().styles.iter().find(|g| g.name == "Back").unwrap().items.clone();
        let orig = &before.iter().find(|g| g.name == "Text Effects").unwrap().items;
        for (a, b) in back.iter().zip(orig) {
            // Names stay unique across the library: "Gold" comes back as "Gold 2".
            assert!(a.name.starts_with(&b.name), "{} vs {}", a.name, b.name);
            assert_eq!(a.effects.len(), b.effects.len(), "{}", b.name);
            assert_eq!(a.fill_opacity, b.fill_opacity, "{}", b.name);
        }
        // The imported copy applies like the original.
        s.execute("style.presets.apply", json!({"preset": back[0].name})).unwrap();
        let fx = &s.active().unwrap().doc.layers.last().unwrap().effects.items;
        assert_eq!(fx.len(), orig[0].effects.len());
        // Re-import with `replace` replaces the group instead of adding another.
        let groups = s.presets().styles.len();
        s.execute(IMPORT, json!({"data": data, "group": "Back", "replace": true})).unwrap();
        assert_eq!(s.presets().styles.len(), groups);
    }

    #[test]
    fn a_file_named_like_a_built_in_group_keeps_that_group() {
        let mut s = session();
        let basics = s.presets().styles.iter().find(|g| g.name == "Basics").unwrap().items.clone();
        let data = s.execute(EXPORT, json!({"group": "Text Effects"})).unwrap()["data"].as_str().unwrap().to_string();
        for _ in 0..2 {
            let r = s.execute(IMPORT, json!({"data": data, "group": "Basics", "replace": true})).unwrap();
            assert_eq!(r["group"], "Basics 2");
        }
        assert_eq!(s.presets().styles.iter().find(|g| g.name == "Basics").unwrap().items, basics);
        // Re-importing with `replace` replaces the copy instead of adding another.
        assert_eq!(s.presets().styles.iter().filter(|g| g.name.starts_with("Basics")).count(), 2);
    }

    #[test]
    fn blending_options_survive_and_apply() {
        let mut s = session();
        let id = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.layerStyle.blendingOptions", json!({"layer": id.0, "opacity": 40, "blend": "multiply", "fillOpacity": 30})).unwrap();
        let l = s.active().unwrap().doc.layer(id).unwrap().clone();
        assert_eq!(l.blend, photocraft_color::BlendMode::Multiply);
        s.execute("style.presets.new", json!({"name": "Blended", "group": "Mine", "layer": id.0})).unwrap();
        let data = s.execute(EXPORT, json!({"styles": ["Blended"]})).unwrap()["data"].as_str().unwrap().to_string();
        s.execute(IMPORT, json!({"data": data, "group": "Again"})).unwrap();
        let st = s.presets().styles.iter().find(|g| g.name == "Again").unwrap().items[0].clone();
        assert_eq!(st.blend, Some(l.blend));
        assert!((st.opacity.unwrap() - l.opacity).abs() < 1e-4);
        assert!((st.fill_opacity.unwrap() - l.fill_opacity).abs() < 1e-4);
        // Applying it to a fresh layer sets the blending options.
        s.execute("layer.new.layer", json!({})).unwrap();
        let fresh = s.active().unwrap().active_layer.unwrap();
        s.execute("style.presets.apply", json!({"preset": st.name, "layer": fresh.0})).unwrap();
        let f = s.active().unwrap().doc.layer(fresh).unwrap();
        assert_eq!(f.blend, l.blend);
        assert!((f.opacity - l.opacity).abs() < 1e-4);
    }

    /// #9318 review: an ASL that replaces a library pattern by id marks its pixels changed, so the
    /// preset store writes the replacement (see `PatternLibrary::pixels_rev`).
    #[test]
    fn an_asl_pattern_replacement_bumps_pixels_rev() {
        let mut s = session();
        let mut pat = s.patterns.items[1].clone();
        pat.id = "asl-replaced-pattern".into();
        let asl = |p: &photocraft_doc::Pattern| {
            let style = AslStyle { name: "Pat".into(), effects: vec![], blend: None, opacity: None, fill_opacity: None, effects_scale: None };
            b64_encode(&asl_map::write_asl(&[style], std::slice::from_ref(p)).unwrap())
        };
        s.execute(IMPORT, json!({"data": asl(&pat), "group": "A"})).unwrap();
        let rev = s.patterns.pixels_rev;
        pat.surface = s.patterns.items[2].surface.clone();
        s.execute(IMPORT, json!({"data": asl(&pat), "group": "B"})).unwrap();
        assert!(s.patterns.pixels_rev > rev, "the same-id replacement is marked");
    }

    #[test]
    fn embedded_patterns_reach_the_library_and_the_document() {
        let mut s = session();
        let pat = s.patterns.items[0].clone();
        let fx = crate::layer_style::effect_from_params("patternOverlay", &json!({"pattern": pat.id})).unwrap();
        let (fx, _) = crate::pattern_cmds::resolve_effect(&s, fx).unwrap();
        let mut renamed = pat.clone();
        renamed.id = "asl-test-pattern".into();
        renamed.name = "Asl Test".into();
        let fx = match fx {
            photocraft_doc::Effect::PatternOverlay { common, scale, angle, link, phase, .. } => {
                photocraft_doc::Effect::PatternOverlay { common, name: renamed.name.clone(), id: renamed.id.clone(), scale, angle, link, phase }
            }
            other => other,
        };
        let style = AslStyle { name: "Pat".into(), effects: vec![fx], blend: None, opacity: None, fill_opacity: None, effects_scale: None };
        let bytes = asl_map::write_asl(&[style], std::slice::from_ref(&renamed)).unwrap();
        let r = s.execute(IMPORT, json!({"data": b64_encode(&bytes), "group": "Pats"})).unwrap();
        assert_eq!(r["patterns"], json!(["asl-test-pattern"]));
        assert!(s.patterns.items.iter().any(|p| p.id == "asl-test-pattern"));
        s.execute("style.presets.apply", json!({"preset": "Pat", "group": "Pats"})).unwrap();
        assert!(s.active().unwrap().doc.patterns.iter().any(|p| p.id == "asl-test-pattern"));
        // Export embeds it again.
        let r = s.execute(EXPORT, json!({"group": "Pats"})).unwrap();
        assert_eq!(r["patterns"], 1);
        let back = asl_map::read_asl(&b64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(back.patterns.len(), 1);
    }

    #[test]
    fn files_on_disk() {
        let mut s = session();
        let dir = std::env::temp_dir().join(format!("pc-asl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("My Styles.asl");
        let r = s.execute(EXPORT, json!({"group": "Basics", "path": path.to_string_lossy()})).unwrap();
        assert!(r.get("data").is_none());
        let r = s.execute(IMPORT, json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(r["group"], "My Styles");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn bad_params_fail_gracefully_and_change_nothing() {
        let mut s = session();
        let good = s.execute(EXPORT, json!({"group": "Basics"})).unwrap()["data"].as_str().unwrap().to_string();
        let raw = b64_decode(&good).unwrap();
        let styles = s.presets().styles.clone();
        let pats = s.patterns.items.len();
        let empty = b64_encode(&asl_map::write_asl(&[], &[]).unwrap());
        for p in [
            json!({}),
            json!({"path": ""}),
            json!({"path": "/nonexistent/styles.asl"}),
            json!({"data": 42}),
            json!({"data": "%%%not base64"}),
            json!({"data": ""}),
            json!({"data": b64_encode(b"8BPS\0\x01junk")}),
            json!({"data": b64_encode(&raw[..raw.len() / 2])}),
            json!({"data": empty}),
            json!({"data": good, "group": 5}),
            json!({"data": good, "group": "  "}),
            json!({"data": good, "replace": "yes"}),
        ] {
            assert!(s.execute(IMPORT, p.clone()).is_err(), "{p}");
        }
        assert_eq!(s.presets().styles, styles);
        assert_eq!(s.patterns.items.len(), pats);
        for p in [
            json!({"group": "No Such Group"}),
            json!({"group": 7}),
            json!({"styles": "Gold"}),
            json!({"styles": [3]}),
            json!({"styles": ["Nope"]}),
            json!({"styles": []}),
            json!({"path": 9}),
            json!({"path": " "}),
        ] {
            assert!(s.execute(EXPORT, p.clone()).is_err(), "{p}");
        }
        s.presets_mut().styles.clear();
        assert!(s.execute(EXPORT, json!({})).is_err());
    }

    #[test]
    fn asl_global_effects_scale_persists_exports_and_scales_on_apply() {
        use craft_psd::asl::{self, AslFile};
        use craft_psd::descriptor::{Descriptor, Id, UnicodeString, Value as D};
        use photocraft_geom::Rect;

        let pc = |v: f64| D::UnitFloat { unit: *b"#Prc", value: v };
        let px = |v: f64| D::UnitFloat { unit: *b"#Pxl", value: v };
        let en = |t: &str, v: &str| D::Enumerated { type_id: Id::new(t), value: Id::new(v) };
        let pat_ref = || {
            D::Descriptor(Descriptor::new("Ptrn").with("Nm  ", D::Text(UnicodeString::new_nul("Tex"))).with("Idnt", D::Text(UnicodeString::new_nul("tex-1"))))
        };
        let scale_300 = 300.0_f64 / 72.0 * 100.0; // 416.6666666666667
        let base_pat = {
            let mut pat = crate::session().patterns.items[0].clone();
            pat.id = "tex-1".into();
            pat.name = "Tex".into();
            pat
        };
        let make_asl = |name: &str, scale: Option<f64>| {
            let mut lefx = Descriptor::new("Lefx")
                .with("masterFXSwitch", D::Boolean(true))
                .with(
                    "ebbl",
                    D::Descriptor(
                        Descriptor::new("ebbl")
                            .with("enab", D::Boolean(true))
                            .with("blur", px(20.0))
                            .with("Sftn", px(4.0))
                            .with("useTexture", D::Boolean(true))
                            .with("Ptrn", pat_ref())
                            .with("Scl ", pc(100.0)),
                    ),
                )
                .with(
                    "DrSh",
                    D::Descriptor(
                        Descriptor::new("DrSh")
                            .with("enab", D::Boolean(true))
                            .with("Dstn", px(10.0))
                            .with("blur", px(12.0))
                            .with("Opct", pc(100.0))
                            .with("Md  ", en("BlnM", "Nrml")),
                    ),
                )
                .with(
                    "patternFill",
                    D::Descriptor(Descriptor::new("patternFill").with("enab", D::Boolean(true)).with("Ptrn", pat_ref()).with("Scl ", pc(75.0))),
                );
            if let Some(s) = scale {
                lefx = lefx.with("Scl ", pc(s));
            }
            let style = Descriptor::new("Styl").with("documentMode", D::Descriptor(Descriptor::new("documentMode"))).with("Lefx", D::Descriptor(lefx));
            let patterns = asl::parse(&asl_map::write_asl(&[], std::slice::from_ref(&base_pat)).unwrap()).unwrap().patterns;
            let file = AslFile { patterns, pattern_error: None, styles: vec![asl::AslStyle { name: name.into(), id: "s-1".into(), style }] };
            b64_encode(&asl::write(&file).unwrap())
        };
        let apply_at = |asl_b64: &str, dpi: f32| {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 192, "height": 192})).unwrap();
            s.edit("Resolution", |doc, _| {
                doc.resolution_dpi = dpi;
                Ok(())
            })
            .unwrap();
            s.execute("layer.new.layer", json!({"name": "Square"})).unwrap();
            s.edit("Fill Square", |doc, active| {
                let l = doc.layer_mut(active.unwrap()).unwrap();
                let px = [0.5_f32, 0.5, 0.5, 1.0].repeat(128 * 128);
                l.surface_mut().unwrap().write_region(Rect::new(32, 32, 160, 160), &px);
                Ok(())
            })
            .unwrap();
            let imp = s.execute(IMPORT, json!({"data": asl_b64, "group": "Derelict"})).unwrap();
            let warnings = imp["warnings"].as_array().unwrap().clone();
            let warnings: Vec<String> =
                warnings.into_iter().filter_map(|v| v.as_str().map(str::to_string)).filter(|w| !w.contains("patterns not in the file")).collect();
            let name = imp["imported"][0].as_str().unwrap().to_string();
            s.execute("style.presets.apply", json!({"preset": name, "group": "Derelict"})).unwrap();
            let doc = &s.active().unwrap().doc;
            let fx = doc.layers.last().unwrap().effects.items.clone();
            let rgba = photocraft_compose::render(doc, Rect::new(0, 0, 192, 192)).to_rgba8().pixels;
            (s, name, warnings, fx, rgba)
        };
        let dims = |fx: &[photocraft_doc::Effect]| -> (f32, f32, f32, f32, f32, f32) {
            let (mut bsz, mut bsft, mut btex, mut ds_d, mut ds_sz, mut pat_s) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
            for e in fx {
                match e {
                    photocraft_doc::Effect::BevelEmboss(b) => {
                        bsz = b.size;
                        bsft = b.soften;
                        btex = b.texture.as_ref().unwrap().scale;
                    }
                    photocraft_doc::Effect::DropShadow(d) => {
                        ds_d = d.distance;
                        ds_sz = d.size;
                    }
                    photocraft_doc::Effect::PatternOverlay { scale, .. } => pat_s = *scale,
                    _ => {}
                }
            }
            (bsz, bsft, btex, ds_d, ds_sz, pat_s)
        };

        let assert_dims = |got: (f32, f32, f32, f32, f32, f32), want: (f32, f32, f32, f32, f32, f32)| {
            assert_eq!((got.0, got.1, got.3, got.4), (want.0, want.1, want.3, want.4), "got {got:?} vs {want:?}");
            assert!((got.2 - want.2).abs() < 1e-5 && (got.5 - want.5).abs() < 1e-5, "got {got:?} vs {want:?}");
        };

        let asl_100 = make_asl("Base Metal 01", Some(100.0));
        let asl_300 = make_asl("Base Metal 01", Some(scale_300));

        let (_, _, w100_72, fx100_72, px100_72) = apply_at(&asl_100, 72.0);
        let (s300_72, n300_72, w300_72, fx300_72, px300_72) = apply_at(&asl_300, 72.0);
        let (_, _, w100_300, fx100_300, px100_300) = apply_at(&asl_100, 300.0);
        let (_, _, w300_300, fx300_300, px300_300) = apply_at(&asl_300, 300.0);

        assert!(w100_72.is_empty(), "{w100_72:?}");
        assert!(w300_72.is_empty(), "{w300_72:?}");
        assert!(w100_300.is_empty(), "{w100_300:?}");
        assert!(w300_300.is_empty(), "{w300_300:?}");

        // 100 % at 72 ppi and 416.6666666666667 % at 300 ppi both match their authoring resolution (1:1).
        assert_dims(dims(&fx100_72), (20.0, 4.0, 1.0, 10.0, 12.0, 0.75));
        assert_dims(dims(&fx300_300), (20.0, 4.0, 1.0, 10.0, 12.0, 0.75));
        assert_eq!(px100_72, px300_300);

        // 416.6666666666667 % (300 ppi) applied at 72 ppi scales by 72/300 = 24 % (rounded half up).
        assert_dims(dims(&fx300_72), (5.0, 1.0, 0.24, 2.0, 3.0, 0.18));
        assert_ne!(px100_72, px300_72, "72 ppi renders must differ between Scl 100 and 416.67");

        // 100 % (72 ppi) applied at 300 ppi scales by 300/72 = 416.67 % (rounded half up).
        assert_dims(dims(&fx100_300), (83.0, 17.0, 4.1666665, 42.0, 50.0, 3.125));
        assert_ne!(px100_300, px300_300, "300 ppi renders must differ between Scl 100 and 416.67");

        // Export and JSON preset persistence keep the exact stored scale and nested pattern scales unchanged.
        let s_exp = s300_72;
        let saved = s_exp.presets().to_json(&s_exp);
        let mut reloaded = crate::session();
        reloaded.patterns = s_exp.patterns.clone();
        reloaded.load_presets_json(saved);
        let exported = reloaded.execute(EXPORT, json!({"styles": [n300_72]})).unwrap();
        let raw = b64_decode(exported["data"].as_str().unwrap()).unwrap();
        let parsed = asl::parse(&raw).unwrap();
        let lefx = parsed.styles[0].style.items.iter().find(|(k, _)| k.is("Lefx")).unwrap().1.clone();
        let D::Descriptor(lefx) = lefx else { panic!("expected Lefx descriptor") };
        assert_eq!(lefx.get("Scl "), Some(&pc(scale_300)));
        let D::Descriptor(ebbl) = lefx.get("ebbl").unwrap() else { panic!("expected ebbl") };
        assert_eq!(ebbl.get("blur"), Some(&px(20.0)));
        assert_eq!(ebbl.get("Scl "), Some(&pc(100.0)));
        let D::Descriptor(pf) = lefx.get("patternFill").unwrap() else { panic!("expected patternFill") };
        assert_eq!(pf.get("Scl "), Some(&pc(75.0)));

        // Repeated application at 72 ppi then 300 ppi always scales from the stored preset values.
        let mut s_rep = reloaded;
        s_rep.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        s_rep.execute("layer.new.layer", json!({"name": "Layer"})).unwrap();
        s_rep.execute("style.presets.apply", json!({"preset": n300_72})).unwrap();
        assert_dims(dims(&s_rep.active().unwrap().doc.layers.last().unwrap().effects.items), (5.0, 1.0, 0.24, 2.0, 3.0, 0.18));
        s_rep
            .edit("Resolution 300", |doc, _| {
                doc.resolution_dpi = 300.0;
                Ok(())
            })
            .unwrap();
        s_rep.execute("style.presets.apply", json!({"preset": n300_72})).unwrap();
        assert_eq!(dims(&s_rep.active().unwrap().doc.layers.last().unwrap().effects.items), (20.0, 4.0, 1.0, 10.0, 12.0, 0.75));

        // Adding a scaled style (`add: true`) never rescales existing layer effects.
        s_rep
            .edit("Resolution 72", |doc, _| {
                doc.resolution_dpi = 72.0;
                Ok(())
            })
            .unwrap();
        s_rep.execute("layer.new.layer", json!({"name": "Existing"})).unwrap();
        s_rep.execute("layer.layerStyle.dropShadow", json!({"distance": 10, "size": 12})).unwrap();
        s_rep.execute("style.presets.apply", json!({"preset": n300_72, "add": true})).unwrap();
        let shadows: Vec<(f32, f32)> = s_rep
            .active()
            .unwrap()
            .doc
            .layers
            .last()
            .unwrap()
            .effects
            .items
            .iter()
            .filter_map(|e| match e {
                photocraft_doc::Effect::DropShadow(d) => Some((d.distance, d.size)),
                _ => None,
            })
            .collect();
        assert_eq!(shadows, vec![(10.0, 12.0), (2.0, 3.0)], "existing shadow stays unscaled; incoming scales to 24 %");

        // Absent `Scl ` leaves dimensions unchanged at both resolutions and exports 100 %.
        let asl_absent = make_asl("Absent Scale", None);
        let (mut s_abs, n_abs, w_abs, fx_abs_72, _) = apply_at(&asl_absent, 72.0);
        let (_, _, _, fx_abs_300, _) = apply_at(&asl_absent, 300.0);
        assert!(w_abs.is_empty(), "{w_abs:?}");
        assert_eq!(dims(&fx_abs_72), (20.0, 4.0, 1.0, 10.0, 12.0, 0.75));
        assert_eq!(dims(&fx_abs_300), (20.0, 4.0, 1.0, 10.0, 12.0, 0.75));
        let abs_out = s_abs.execute(EXPORT, json!({"styles": [n_abs]})).unwrap();
        let abs_parsed = asl::parse(&b64_decode(abs_out["data"].as_str().unwrap()).unwrap()).unwrap();
        let D::Descriptor(abs_lefx) = abs_parsed.styles[0].style.items.iter().find(|(k, _)| k.is("Lefx")).unwrap().1.clone() else { panic!("expected Lefx") };
        assert_eq!(abs_lefx.get("Scl "), Some(&pc(100.0)));

        // Legacy saved preset JSON without `effects_scale` still loads cleanly as `None`.
        let mut legacy = crate::session();
        legacy.load_presets_json(json!({
            "styles": [{
                "name": "Legacy",
                "items": [{"name": "Old Style", "effects": [], "blend": null, "fill_opacity": null, "opacity": null}]
            }]
        }));
        assert_eq!(legacy.presets().styles[0].items[0].effects_scale, None);

        // `sample_thumbnail` renders at 72 ppi, so a 300 ppi style swatch matches 72 ppi apply scaling.
        let thumb_100 = {
            let s = apply_at(&asl_100, 72.0).0;
            let st = s.presets().styles.iter().find(|g| g.name == "Derelict").unwrap().items[0].clone();
            crate::presets::styles::sample_thumbnail(&s, &st, 64)
        };
        let thumb_300 = {
            let st = s_rep.presets().styles.iter().find(|g| g.name == "Derelict").unwrap().items[0].clone();
            crate::presets::styles::sample_thumbnail(&s_rep, &st, 64)
        };
        assert_ne!(thumb_100, thumb_300, "thumbnail swatch must reflect effects_scale at 72 ppi");
    }
}
