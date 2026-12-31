//! Reproduce numeric subfamilies without redistributing proprietary fonts.
use super::*;
use photocraft_doc::text::CharStyle;

fn numeric_font(source: &[u8], style: &str, ps: &str) -> Vec<u8> {
    static_font(source, &format!("Numeric Test {style}"), "Numeric Test", style, ps)
}

/// `source` renamed to the static face `style` of `family` (legacy family name `legacy`) with the
/// PostScript name `ps`, at weight class 400.
fn static_font(source: &[u8], legacy: &str, family: &str, style: &str, ps: &str) -> Vec<u8> {
    let mut bytes = source.to_vec();
    let count = u16::from_be_bytes(bytes[4..6].try_into().unwrap()) as usize;
    let mut name_record = 0;
    for i in 0..count {
        let r = 12 + i * 16;
        let offset = u32::from_be_bytes(bytes[r + 8..r + 12].try_into().unwrap()) as usize;
        match &bytes[r..r + 4] {
            b"name" => name_record = r,
            b"OS/2" => bytes[offset + 4..offset + 6].copy_from_slice(&400u16.to_be_bytes()),
            _ => {}
        }
    }
    let names = [(1u16, legacy), (2, "Regular"), (6, ps), (16, family), (17, style)];
    let mut table = Vec::new();
    let mut strings = Vec::new();
    for value in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
        table.extend(value.to_be_bytes());
    }
    for (id, value) in names {
        let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            table.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    table.extend(strings);
    let offset = bytes.len() as u32;
    bytes[name_record + 8..name_record + 12].copy_from_slice(&offset.to_be_bytes());
    bytes[name_record + 12..name_record + 16].copy_from_slice(&(table.len() as u32).to_be_bytes());
    bytes.extend(table);
    bytes
}

#[test]
fn numeric_subfamilies_with_identical_weights_select_distinct_faces() {
    let mut db = FontDb::new();
    db.register_font_data(numeric_font(&INTER_REGULAR, "20", "UnrelatedPS20"));
    db.register_font_data(numeric_font(&INTER_SEMIBOLD, "30", "UnrelatedPS30"));
    let faces = db.faces("Numeric Test");
    assert_eq!(faces.iter().map(|f| f.style.as_str()).collect::<Vec<_>>(), ["20", "30"]);
    assert!(faces.iter().all(|f| f.weight == 400.0));
    assert_eq!(db.resolve_postscript("UnrelatedPS30").family, "Numeric Test");
    assert!(db.resolve_postscript("UnrelatedPS30").exact);
    let mut a = CharStyle { font_family: "Numeric Test".into(), font_style: "20".into(), ..Default::default() };
    let mut b = CharStyle { font_style: "30".into(), ..a.clone() };
    db.select_named_face(&mut a);
    db.select_named_face(&mut b);
    assert_ne!(a.font_family, b.font_family);
    assert_eq!(db.faces(&a.font_family)[0].postscript_name.as_deref(), Some("UnrelatedPS20"));
    assert_eq!(db.faces(&b.font_family)[0].postscript_name.as_deref(), Some("UnrelatedPS30"));
    assert!(!db.families().iter().any(|f| f.starts_with(".PhotoCraft-face-")));
    let alias = b.font_family.clone();
    b.font_family = "Numeric Test".into();
    db.select_named_face(&mut b);
    assert_eq!(b.font_family, alias);
}

#[test]
fn an_unspecified_style_prefers_regular_between_faces_with_identical_attributes() {
    let mut db = FontDb::new();
    db.register_font_data(numeric_font(&INTER_SEMIBOLD, "Outline", ""));
    db.register_font_data(numeric_font(&INTER_REGULAR, "Regular", "NumericTestRegular"));

    let faces = db.faces("Numeric Test");
    assert_eq!(faces.iter().map(|face| face.style.as_str()).collect::<Vec<_>>(), ["Outline", "Regular"]);
    assert!(faces.iter().all(|face| face.weight == 400.0 && !face.italic));
    assert_eq!(db.postscript_at_weight("Numeric Test", 400, false, None).as_deref(), Some("NumericTestRegular"));
    assert!(db.postscript_at_weight("Numeric Test", 400, false, Some("Outline")).is_none(), "a nameless explicit face must not acquire Regular's name");
    assert_eq!(db.postscript_at_weight("Numeric Test", 400, false, Some("Unknown")).as_deref(), Some("NumericTestRegular"));
    assert!(db.postscript_at_weight("Numeric Test", 500, false, None).is_none());
    assert!(db.postscript_at_weight("Numeric Test", 400, true, None).is_none());
}

#[test]
fn numeric_styles_shape_different_outlines_and_keep_psd_identity() {
    use photocraft_doc::{TextLayer, text::TextRun};
    let mut engine = crate::TextEngine::new();
    engine.fonts.register_font_data(numeric_font(&INTER_REGULAR, "20", "UnrelatedPS20"));
    engine.fonts.register_font_data(numeric_font(&INTER_SEMIBOLD, "30", "UnrelatedPS30"));
    let layer = |style: &str| TextLayer {
        text: "Hamburgefonstiv".into(),
        runs: vec![TextRun {
            len: 14,
            style: CharStyle {
                font_family: "Numeric Test".into(),
                font_style: style.into(),
                size_pt: 32.0,
                postscript_name: Some(format!("UnrelatedPS{style}")),
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let a = engine.layout(&layer("20"), 72.0);
    let b = engine.layout(&layer("30"), 72.0);
    assert_ne!(a.lines[0].x1, b.lines[0].x1);
    let original = layer("30");
    let bytes = crate::psd::build_tysh(&original, 72.0, None).unwrap();
    let reopened = crate::psd::text_layer_from_tysh(&bytes, 72.0).unwrap();
    assert_eq!(reopened.char_runs()[0].style.postscript_name.as_deref(), Some("UnrelatedPS30"));
    let c = engine.layout(&reopened, 72.0);
    assert!((b.lines[0].x1 - c.lines[0].x1).abs() < 0.01);
}

#[test]
fn explicit_weight_is_not_overridden_by_a_stale_style_name() {
    let mut db = FontDb::new();
    let mut style = CharStyle { font_family: "Inter".into(), font_style: "Regular".into(), weight: 600, ..Default::default() };
    db.select_named_face(&mut style);
    assert_eq!(style.font_family, "Inter");
    assert_eq!(style.weight, 600);
    assert!(db.named_face("Inter", "Medium").is_some());
    assert!(db.named_face("missing", "20").is_none());
    assert!(isolated_face(Blob::new(Arc::new(vec![0; 16])), 0).is_none());
}

#[test]
fn collection_isolation_preserves_requested_face() {
    // Two faces with identical attributes: the second must not fall back to the first.
    let sources = [numeric_font(&INTER_REGULAR, "20", "Collection20"), numeric_font(&INTER_SEMIBOLD, "30", "Collection30")];
    let mut bytes = b"ttcf\0\x01\0\0\0\0\0\x02".to_vec();
    bytes.extend(20u32.to_be_bytes());
    bytes.extend((20 + sources[0].len() as u32).to_be_bytes());
    for source in sources {
        let start = bytes.len();
        bytes.extend(source);
        let count = u16::from_be_bytes(bytes[start + 4..start + 6].try_into().unwrap()) as usize;
        for i in 0..count {
            let r = start + 12 + i * 16 + 8;
            let offset = u32::from_be_bytes(bytes[r..r + 4].try_into().unwrap()) + start as u32;
            bytes[r..r + 4].copy_from_slice(&offset.to_be_bytes());
        }
    }
    let blob = Blob::new(Arc::new(bytes));
    assert!(isolated_face(blob.clone(), 2).is_none());
    let mut db = FontDb::new();
    db.register_blob(blob.clone(), None);
    let mut style = CharStyle { font_family: "Numeric Test".into(), font_style: "30".into(), ..Default::default() };
    db.select_named_face(&mut style);
    assert_eq!(db.faces(&style.font_family)[0].postscript_name.as_deref(), Some("Collection30"));
    let isolated = isolated_face(blob, 1).unwrap();
    let font = skrifa::FontRef::from_index(isolated.as_ref(), 0).unwrap();
    assert_eq!(font.localized_strings(StringId::POSTSCRIPT_NAME).english_or_first().unwrap().to_string(), "Collection30");
}

/// A copy of `source` whose name table spells the family in English and in Japanese.
fn localized_font(source: &[u8], english: &str, japanese: &str) -> Vec<u8> {
    let mut bytes = source.to_vec();
    let count = u16::from_be_bytes(bytes[4..6].try_into().unwrap()) as usize;
    let name_record = (0..count).map(|i| 12 + i * 16).find(|r| &bytes[*r..r + 4] == b"name").unwrap();
    let ps = english.replace(' ', "");
    let names = [(0x409u16, 1u16, english), (0x409, 2, "Regular"), (0x409, 6, ps.as_str()), (0x409, 16, english), (0x411, 1, japanese), (0x411, 16, japanese)];
    let mut table = Vec::new();
    let mut strings = Vec::new();
    for value in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
        table.extend(value.to_be_bytes());
    }
    for (lang, id, value) in names {
        let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, lang, id, encoded.len() as u16, strings.len() as u16] {
            table.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    table.extend(strings);
    let offset = bytes.len() as u32;
    bytes[name_record + 8..name_record + 12].copy_from_slice(&offset.to_be_bytes());
    bytes[name_record + 12..name_record + 16].copy_from_slice(&(table.len() as u32).to_be_bytes());
    bytes.extend(table);
    bytes
}

/// Show Font Names in English off: a font that names its family in Japanese is listed by that
/// name, keyed by the English family the menus and documents keep; English-only fonts are not.
#[test]
fn localized_family_names_map_english_families_to_native_names() {
    let mut db = FontDb::new();
    assert_eq!(db.register_font_data(localized_font(&INTER_REGULAR, "Gothic Test", "ゴシック テスト")), ["Gothic Test"]);
    assert!(db.families().iter().any(|f| f == "Gothic Test"));
    let local = db.localized_family_names();
    assert_eq!(local.get("Gothic Test").map(String::as_str), Some("ゴシック テスト"));
    assert!(!local.contains_key(DEFAULT_FAMILY));
    assert!(local.values().all(|v| !v.is_empty()));
}

/// A craft-fonts manifest entry for `bytes`, as `build.rs` writes one per manifest line.
fn craft(family: &'static str, scripts: &'static [&'static str], bytes: Vec<u8>) -> crate::CraftFont {
    crate::CraftFont { family, style: "Regular", scripts, bytes: bytes.leak() }
}

/// A TrueType collection of single-face fonts.
fn collection(faces: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = b"ttcf\0\x01\0\0".to_vec();
    bytes.extend((faces.len() as u32).to_be_bytes());
    let mut start = 12 + 4 * faces.len();
    for face in faces {
        bytes.extend((start as u32).to_be_bytes());
        start += face.len();
    }
    for face in faces {
        let start = bytes.len();
        bytes.extend(face);
        let count = u16::from_be_bytes(bytes[start + 4..start + 6].try_into().unwrap()) as usize;
        for i in 0..count {
            let r = start + 12 + i * 16 + 8;
            let offset = u32::from_be_bytes(bytes[r..r + 4].try_into().unwrap()) + start as u32;
            bytes[r..r + 4].copy_from_slice(&offset.to_be_bytes());
        }
    }
    bytes
}

/// Single-face craft fonts of every script register under their manifest family names, whatever
/// family their `name` tables give, and the ones the fallback lists name are in the fallback
/// stack. The Hans and Arab families are fallback-list names, and no craft-fonts manifest uses
/// any of the three, so `FontDb::new` does not register them from the build's own craft fonts.
#[test]
fn craft_fonts_of_every_script_register_under_their_manifest_families() {
    let fonts = [
        craft("WenQuanYi Micro Hei", &["Hans", "Latn"], localized_font(&INTER_REGULAR, "WenQuanYi Micro Hei", "WenQuanYi Micro Hei")),
        // The `name` tables of these two give the family "Numeric Test".
        craft("Geeza Pro", &["Arab"], numeric_font(&INTER_REGULAR, "20", "CraftTestArabic")),
        craft("Craft Test Gothic", &["Jpan", "Latn"], numeric_font(&INTER_SEMIBOLD, "30", "CraftTestGothic")),
    ];
    let mut db = FontDb::new();
    assert!(fonts.iter().all(|f| !db.has_family(f.family)));
    db.register_craft_fonts(&fonts);
    let families = db.families();
    for f in &fonts {
        assert!(families.iter().any(|n| n == f.family), "{} registered under its manifest family: {families:?}", f.family);
    }
    assert!(!db.has_family("Numeric Test"), "{families:?}");
    for family in ["WenQuanYi Micro Hei", "Geeza Pro"] {
        assert!(db.fallback_stack().any(|f| f == family), "{family} in {:?}", db.fallback_stack().collect::<Vec<_>>());
    }
}

/// Each face of a craft font collection keeps the family its `name` table gives.
#[test]
fn craft_font_collections_keep_their_face_families() {
    let faces = [localized_font(&INTER_REGULAR, "Craft Test A", "クラフト A"), localized_font(&INTER_SEMIBOLD, "Craft Test B", "クラフト B")];
    let fonts = [craft("Craft Test Collection", &["Jpan", "Latn"], collection(&faces))];
    let mut db = FontDb::new();
    db.register_craft_fonts(&fonts);
    assert!(db.has_family("Craft Test A") && db.has_family("Craft Test B"), "{:?}", db.families());
    assert!(!db.has_family("Craft Test Collection"));
}

/// A 16.16 fixed-point number as `fvar` stores it.
fn fixed(v: f32) -> [u8; 4] {
    ((v * 65536.0).round() as i32).to_be_bytes()
}

/// `source` rebuilt as a variable font with `wght` 100–900 and `wdth` 75–100 axes and two named
/// instances, without redistributing a variable font (#8797): "Light Condensed" (300, 75) has no
/// PostScript name of its own, so its name is derived as `InstanceTest-LightCondensed`;
/// "Heavy" (900, 100) names itself `InstanceTest-Black`. Outlines do not vary, but an `HVAR` table
/// (see [`width_hvar`]) narrows every advance on `wdth`, so layout width shows which instance drew.
fn instance_font(source: &[u8]) -> Vec<u8> {
    instance_font_with_prefix(source, None)
}

/// [`instance_font`], with a variations PostScript name prefix (name 25) when `prefix` is given:
/// the derived name of "Light Condensed" is then `<prefix>-LightCondensed`.
fn instance_font_with_prefix(source: &[u8], prefix: Option<&str>) -> Vec<u8> {
    instance_font_named(source, "Instance Test", prefix, "Light Condensed")
}

/// [`instance_font_with_prefix`] with its family name and the subfamily name of its first instance.
fn instance_font_named(source: &[u8], family: &str, prefix: Option<&str>, subfamily: &str) -> Vec<u8> {
    instance_font_built(source, family, prefix, subfamily, ("Heavy", true))
}

/// [`instance_font_named`] with the second instance's subfamily name and whether it names itself
/// `InstanceTest-Black` (else it has no PostScript name either).
fn instance_font_built(source: &[u8], family: &str, prefix: Option<&str>, subfamily: &str, (heavy, heavy_ps): (&str, bool)) -> Vec<u8> {
    let mut names = vec![(1u16, family), (2, "Regular"), (6, "InstanceTest-Regular"), (16, family)];
    names.extend(prefix.map(|p| (25, p)));
    names.extend([(256, "Weight"), (257, "Width"), (258, subfamily), (259, "InstanceTest-Black"), (260, heavy)]);
    let mut name = Vec::new();
    let mut strings = Vec::new();
    for value in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
        name.extend(value.to_be_bytes());
    }
    for (id, value) in names {
        let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            name.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    name.extend(strings);
    // Two axes of 20 bytes, then two instances of 4 + 2 * 4 + 2 bytes (with PostScript name IDs).
    let mut fvar = Vec::new();
    for n in [1u16, 0, 16, 2, 2, 20, 2, 14] {
        fvar.extend(n.to_be_bytes());
    }
    for (tag, min, default, max, name_id) in [(b"wght", 100.0, 400.0, 900.0, 256u16), (b"wdth", 75.0, 100.0, 100.0, 257)] {
        fvar.extend(tag);
        for v in [min, default, max] {
            fvar.extend(fixed(v));
        }
        fvar.extend([0, 0]);
        fvar.extend(name_id.to_be_bytes());
    }
    for (subfamily, coords, ps) in [(258u16, [300.0, 75.0], 0xFFFFu16), (260, [900.0, 100.0], if heavy_ps { 259 } else { 0xFFFF })] {
        fvar.extend(subfamily.to_be_bytes());
        fvar.extend([0, 0]);
        for v in coords {
            fvar.extend(fixed(v));
        }
        fvar.extend(ps.to_be_bytes());
    }
    // Rebuild the table directory: every table but `name` as it was, plus the new `name`, `fvar`
    // and `HVAR`.
    let count = u16::from_be_bytes(source[4..6].try_into().unwrap()) as usize;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
        .map(|i| {
            let r = 12 + i * 16;
            let at = u32::from_be_bytes(source[r + 8..r + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(source[r + 12..r + 16].try_into().unwrap()) as usize;
            (source[r..r + 4].try_into().unwrap(), source[at..at + len].to_vec())
        })
        .filter(|(tag, _)| tag != b"name")
        .collect();
    let table = |tag: &[u8; 4]| tables.iter().find(|(t, _)| t == tag).map(|(_, data)| data.as_slice()).unwrap();
    let hvar = width_hvar(table(b"hhea"), table(b"hmtx"), table(b"maxp"));
    tables.push((*b"name", name));
    tables.push((*b"fvar", fvar));
    tables.push((*b"HVAR", hvar));
    tables.sort_by_key(|(tag, _)| *tag);
    let mut out = source[0..4].to_vec();
    for n in [tables.len() as u16, 0, 0, 0] {
        out.extend(n.to_be_bytes());
    }
    let mut at = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend(tag);
        out.extend(0u32.to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// An `HVAR` table for [`instance_font`]'s axes (`wght`, then `wdth`) that takes 30% off every
/// glyph's advance at `wdth` 75 and nothing at the default 100, scaled linearly between. Advances
/// come from `hmtx`; glyph IDs map to deltas directly, as no advance mapping is given.
fn width_hvar(hhea: &[u8], hmtx: &[u8], maxp: &[u8]) -> Vec<u8> {
    let glyphs = u16::from_be_bytes(maxp[4..6].try_into().unwrap());
    let metrics = u16::from_be_bytes(hhea[34..36].try_into().unwrap()) as usize;
    let advance = |gid: usize| {
        let at = 4 * gid.min(metrics - 1);
        i32::from(u16::from_be_bytes(hmtx[at..at + 2].try_into().unwrap()))
    };
    let mut out = Vec::new();
    // Header: version 1.0, item variation store at 20, no advance, LSB or RSB mappings.
    for n in [1u16, 0] {
        out.extend(n.to_be_bytes());
    }
    for n in [20u32, 0, 0, 0] {
        out.extend(n.to_be_bytes());
    }
    // Item variation store: format 1, region list at 12, one item variation data at 28.
    out.extend(1u16.to_be_bytes());
    out.extend(12u32.to_be_bytes());
    out.extend(1u16.to_be_bytes());
    out.extend(28u32.to_be_bytes());
    // One region over two axes as (start, peak, end) in F2Dot14: `wght` unused, `wdth` -1..0
    // peaking at -1 (75).
    for n in [2u16, 1, 0, 0, 0, 0xC000, 0xC000, 0] {
        out.extend(n.to_be_bytes());
    }
    // Item variation data: one 16-bit delta per glyph for region 0.
    for n in [glyphs, 1, 1, 0] {
        out.extend(n.to_be_bytes());
    }
    for gid in 0..glyphs as usize {
        out.extend((-(advance(gid) * 3 / 10) as i16).to_be_bytes());
    }
    out
}

/// The axis values `select_named_face` gives a style of the synthesized variable family that
/// carries the PostScript name `ps`, sorted by axis.
fn instance_axes(db: &mut FontDb, ps: &str, variations: Vec<photocraft_doc::text::FontVariation>) -> Vec<(String, f32)> {
    let mut style = CharStyle { font_family: "Instance Test".into(), postscript_name: Some(ps.into()), weight: 300, variations, ..Default::default() };
    db.select_named_face(&mut style);
    let mut axes: Vec<_> = style.variations.into_iter().map(|v| (v.axis, v.value)).collect();
    axes.sort_by(|a, b| a.0.cmp(&b.0));
    axes
}

/// #8797: a PostScript name that names a named instance of a variable font (as a PSD stores
/// "Bahnschrift-LightCondensed") selects that instance's axis values, whether the instance names
/// itself or its name is derived from the family and subfamily names. A name no instance has
/// leaves the style at the default instance, and axes the style sets itself are kept.
#[test]
fn postscript_name_of_a_named_instance_selects_its_axis_values() {
    use photocraft_doc::text::FontVariation;
    let mut db = FontDb::new();
    db.register_font_data(instance_font(&INTER_REGULAR));
    assert_eq!(db.faces("Instance Test").len(), 1, "a variable family is one face");
    let axes = |pairs: &[(&str, f32)]| pairs.iter().map(|(a, v)| (a.to_string(), *v)).collect::<Vec<_>>();
    assert_eq!(instance_axes(&mut db, "InstanceTest-LightCondensed", vec![]), axes(&[("wdth", 75.0), ("wght", 300.0)]));
    assert_eq!(instance_axes(&mut db, "InstanceTest-Black", vec![]), axes(&[("wdth", 100.0), ("wght", 900.0)]));
    assert_eq!(instance_axes(&mut db, "InstanceTest-Missing", vec![]), axes(&[]));
    let own = vec![FontVariation { axis: "wght".into(), value: 350.0 }];
    assert_eq!(instance_axes(&mut db, "InstanceTest-LightCondensed", own), axes(&[("wdth", 75.0), ("wght", 350.0)]));
}

/// #11527, #10265: a PSD names an instance of a variable font with the variations prefix (name 25)
/// the font declares, as Google Fonts' variable fonts with an italic companion do
/// ("JosefinSansRoman-Bold" for the family "Josefin Sans"). No face has that PostScript name and the
/// family guessed from it is not installed, so the font was reported missing although installed.
/// It now resolves exactly to the installed family at the instance's weight. Only the full name
/// counts in this search of every family: another family's name with the same style does not.
#[test]
fn postscript_name_with_the_variations_prefix_resolves_to_the_installed_family() {
    let mut db = FontDb::new();
    db.register_font_data(instance_font_with_prefix(&INTER_REGULAR, Some("InstanceTestRoman")));
    let ps = "InstanceTestRoman-LightCondensed";
    assert!(!db.has_family(&guess_from_postscript(ps).family), "the guessed family is not installed");
    let resolved = db.resolve_postscript(ps);
    let default_weight = db.faces("Instance Test")[0].weight;
    assert!(resolved.exact, "{resolved:?}");
    assert!(db.has_family(&resolved.family), "{resolved:?}");
    assert!(f32::from(resolved.weight) < default_weight, "the light instance is lighter than the default: {resolved:?}");
    for other in ["InstanceTestRoman-Missing", "OtherFamily-LightCondensed"] {
        assert!(!db.resolve_postscript(other).exact, "{other}");
    }
}

/// The search of every family compares names literally, hyphen included, before the loose
/// comparison without punctuation: "InstanceTestLight-Condensed" is the name of the family whose
/// prefix is "InstanceTestLight", not of another family whose "InstanceTest" prefix and "Light
/// Condensed" subfamily only match once the hyphen is dropped, whichever family is searched first.
#[test]
fn postscript_name_prefers_the_family_that_matches_literally() {
    let own = instance_font_named(&INTER_REGULAR, "Instance Test Light", Some("InstanceTestLight"), "Condensed");
    let other = instance_font_named(&INTER_REGULAR, "Instance Test", Some("InstanceTest"), "Light Condensed");
    let ps = "InstanceTestLight-Condensed";
    for fonts in [[own.clone(), other.clone()], [other, own]] {
        let mut db = FontDb::new();
        for font in fonts {
            db.register_font_data(font);
        }
        let resolved = db.resolve_postscript(ps);
        assert!(resolved.exact, "{resolved:?}");
        assert_eq!(resolved.family, "Instance Test Light", "{resolved:?}");
    }
}

/// A static face whose PostScript name matches exactly is selected as before (#8797 only adds
/// a fallback for names no face has), and gets no axis values.
#[test]
fn exact_static_face_gets_no_instance_axes() {
    let mut db = FontDb::new();
    db.register_font_data(numeric_font(&INTER_SEMIBOLD, "30", "StaticPS30"));
    let mut style = CharStyle { font_family: "Numeric Test".into(), postscript_name: Some("StaticPS30".into()), ..Default::default() };
    db.select_named_face(&mut style);
    assert_ne!(style.font_family, "Numeric Test", "the exact face is selected through its alias");
    assert!(style.variations.is_empty(), "{:?}", style.variations);
}

/// A style whose `font_style` and weight also match the variable face itself ("Regular", 400) still
/// gets the named instance its PostScript name gives: the instance is tried before the
/// style-and-weight fallback, which would select the face at its default instance (#8797).
#[test]
fn named_instance_wins_over_a_matching_font_style() {
    let mut db = FontDb::new();
    db.register_font_data(instance_font(&INTER_REGULAR));
    let mut style = CharStyle {
        font_family: "Instance Test".into(),
        font_style: "Regular".into(),
        weight: 400,
        postscript_name: Some("InstanceTest-LightCondensed".into()),
        ..Default::default()
    };
    db.select_named_face(&mut style);
    assert_ne!(style.font_family, "Instance Test", "the variable face is selected through its alias");
    let mut axes: Vec<_> = style.variations.into_iter().map(|v| (v.axis, v.value)).collect();
    axes.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(axes, vec![("wdth".to_string(), 75.0), ("wght".to_string(), 300.0)]);
}

/// #8797 end to end without an installed font: text whose style carries a named instance's
/// PostScript name lays out as wide as that instance's axis values, which the synthesized `HVAR`
/// makes narrower than the default instance. The style's `font_style` and weight match the
/// variable face itself, so the default instance would be chosen if the instance were skipped.
#[test]
fn postscript_name_of_a_named_instance_lays_out_at_that_instance() {
    use photocraft_doc::TextLayer;
    use photocraft_doc::text::{FontVariation, TextRun};
    let mut engine = crate::TextEngine::new();
    engine.fonts.register_font_data(instance_font(&INTER_REGULAR));
    let text = "Hamburgefonstiv 0123";
    let mut width = |style: CharStyle| {
        let layer = TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], ..Default::default() };
        let l = engine.layout(&layer, 96.0);
        l.lines[0].x1 - l.lines[0].x0
    };
    let base = CharStyle { font_family: "Instance Test".into(), font_style: "Regular".into(), size_pt: 72.0, weight: 400, ..Default::default() };
    let axes = vec![FontVariation { axis: "wght".into(), value: 300.0 }, FontVariation { axis: "wdth".into(), value: 75.0 }];
    let family = width(base.clone());
    let instance = width(CharStyle { postscript_name: Some("InstanceTest-LightCondensed".into()), ..base.clone() });
    let explicit = width(CharStyle { variations: axes, ..base });
    assert!(explicit < family * 0.8, "wdth 75 is narrower: {explicit} vs {family}");
    assert!((instance - explicit).abs() < 0.5, "instance: {instance} px, its axes: {explicit} px, default instance: {family} px");
}

/// #26496: a family whose static faces and variable face name the same faces (the bundled static
/// Inter beside an installed variable Inter, both "Inter-Regular") lists each face once in Match
/// Font, and each named instance carries its own PostScript name, weight and axis values instead
/// of the variable face's, so it is drawn at that instance and not as the static Regular.
#[test]
fn match_font_lists_each_face_of_a_mixed_family_once_with_its_own_postscript_name() {
    use crate::match_font::{MatchScript, candidates};
    use photocraft_doc::TextLayer;
    use photocraft_doc::text::TextRun;
    use photocraft_raster::Interrupt;
    // The variable face's first instance is "Light Condensed" (derived name), then "Regular" as the
    // static face is; "Heavy" names itself InstanceTest-Black either way.
    for first in ["Light Condensed", "Regular"] {
        let mut engine = crate::TextEngine::new();
        engine.fonts.register_font_data(static_font(&INTER_REGULAR, "Instance Test", "Instance Test", "Regular", "InstanceTest-Regular"));
        engine.fonts.register_font_data(instance_font_named(&INTER_REGULAR, "Instance Test", None, first));
        let rows: Vec<_> = candidates(&mut engine, MatchScript::Roman, &Interrupt::NONE).into_iter().filter(|c| c.family == "Instance Test").collect();
        let names: Vec<(&str, Option<&str>)> = rows.iter().map(|c| (c.style.as_str(), c.postscript_name.as_deref())).collect();
        let mut styles: Vec<&str> = names.iter().map(|(style, _)| *style).collect();
        styles.sort_unstable();
        styles.dedup();
        let mut ps: Vec<_> = names.iter().map(|(_, ps)| *ps).collect();
        ps.sort_unstable();
        ps.dedup();
        assert_eq!((styles.len(), ps.len()), (rows.len(), rows.len()), "{first}: each face once, each with its own PostScript name: {names:?}");
        let row = |style: &str| rows.iter().find(|c| c.style == style).unwrap_or_else(|| panic!("{first}: no {style} row in {names:?}"));
        assert_eq!(row("Heavy").postscript_name.as_deref(), Some("InstanceTest-Black"), "{first}");
        assert!(row("Heavy").weight > row("Regular").weight, "{first}: {names:?}");
        if first == "Regular" {
            assert_eq!(rows.len(), 2, "the variable face's Regular is the static Regular's row: {names:?}");
            continue;
        }
        assert_eq!(rows.len(), 3, "{names:?}");
        let light = row("Light Condensed");
        assert_eq!(light.postscript_name.as_deref(), Some("InstanceTest-LightCondensed"));
        // Drawn as the search draws it: narrower than the static Regular (the instance's wdth 75).
        let text = "Hamburgefonstiv 0123";
        let mut width = |c: &crate::match_font::Candidate| {
            let style = CharStyle {
                font_family: c.family.clone(),
                font_style: c.style.clone(),
                postscript_name: c.postscript_name.clone(),
                weight: c.weight.round() as u16,
                variations: c.variations.clone(),
                size_pt: 72.0,
                ..Default::default()
            };
            let layout = engine.layout(&TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], ..Default::default() }, 96.0);
            layout.lines[0].x1 - layout.lines[0].x0
        };
        let (light_width, regular_width) = (width(light), width(row("Regular")));
        assert!(light_width < regular_width * 0.8, "Light Condensed {light_width} px vs Regular {regular_width} px");
    }
}

/// #26496: named instances without a PostScript name whose subfamily names have no ASCII letter
/// or digit (Japanese-only names) derive no name, so they do not all become "InstanceTest-" and
/// Match Font lists every one of them, not only the first.
#[test]
fn match_font_lists_every_instance_whose_name_derives_no_postscript_name() {
    use crate::match_font::{MatchScript, candidates};
    use photocraft_raster::Interrupt;
    let mut engine = crate::TextEngine::new();
    engine.fonts.register_font_data(instance_font_built(&INTER_REGULAR, "Instance Test", None, "細字", ("極太", false)));
    let faces = engine.fonts.faces("Instance Test");
    let names: Vec<_> = faces.iter().flat_map(|f| f.instance_postscript_names.clone()).collect();
    assert!(names.len() == 2 && names.iter().all(Option::is_none), "nothing to derive from the names: {names:?}");
    let rows: Vec<_> = candidates(&mut engine, MatchScript::Roman, &Interrupt::NONE).into_iter().filter(|c| c.family == "Instance Test").collect();
    let styles: Vec<&str> = rows.iter().map(|c| c.style.as_str()).collect();
    assert!(styles.contains(&"細字") && styles.contains(&"極太"), "every instance is listed: {styles:?}");
}

/// #35372: when a style asks for a weight or slant that an installed family lacks (leaving
/// `postscript_name` as `None`), PSD export must write the real PostScript name of the installed
/// face layout draws rather than synthesizing `<Family>-BoldItalic`, while still falling back
/// cleanly for uninstalled families and preserving explicit `postscript_name` values.
#[test]
fn psd_export_writes_installed_face_postscript_name_when_requested_style_is_absent() {
    use photocraft_doc::{TextLayer, text::TextRun};

    // Bundled JetBrains Mono is Regular-only: weight 700 + italic must write JetBrainsMono-Regular.
    // Because layout synthesizes bold and slant for missing styles on a Regular-only face, PSD
    // export sets `FauxBold` and `FauxItalic` even when in-memory faux flags were false (without
    // mutating the in-memory style), so reopened text renders with the exact same bold, slant, and
    // advances.
    let drawn_skew = |l: &crate::TextLayout| {
        let st = &l.styles[0];
        let face_skew = l.faces.first().map_or(0.0, |f| f.skew_deg);
        face_skew + if st.faux_italic { crate::render::FAUX_ITALIC_DEG } else { 0.0 }
    };
    let mut engine = crate::TextEngine::new();
    for (weight, faux_bold, faux_italic, want_faux_bold) in [(700, true, true, true), (700, false, false, true), (400, false, false, false)] {
        let style = CharStyle {
            font_family: crate::fonts::MONO_FAMILY.into(),
            weight,
            italic: true,
            faux_bold,
            faux_italic,
            size_pt: 24.0,
            postscript_name: None,
            ..Default::default()
        };
        let layer = TextLayer { text: "Hello".into(), runs: vec![TextRun { len: 5, style }], ..Default::default() };
        let before_layout = engine.layout(&layer, 72.0);
        assert_eq!(before_layout.styles[0].faux_bold, faux_bold, "automatic embolden must not force faux_bold onto fallback faces");
        assert_eq!(before_layout.styles[0].faux_italic, faux_italic, "automatic skew must not force faux_italic onto fallback faces");
        assert_eq!(
            before_layout.styles[0].faux_bold || before_layout.faces.iter().any(|f| f.embolden),
            want_faux_bold,
            "w={weight}, faux=({faux_bold},{faux_italic}): pre-save bold rendering must match reopened"
        );
        let tysh = crate::psd::build_tysh(&layer, 72.0, None).unwrap();
        assert_eq!(layer.runs[0].style.faux_bold, faux_bold, "in-memory faux_bold must not be mutated");
        assert_eq!(layer.runs[0].style.faux_italic, faux_italic, "in-memory faux_italic must not be mutated");
        let reopened = crate::psd::text_layer_from_tysh(&tysh, 72.0).unwrap();
        let run = &reopened.char_runs()[0].style;
        assert_eq!(run.postscript_name.as_deref(), Some("JetBrainsMono-Regular"), "w={weight}, faux=({faux_bold},{faux_italic})");
        assert_eq!((run.faux_bold, run.faux_italic), (want_faux_bold, true), "w={weight}, faux=({faux_bold},{faux_italic})");

        let after_layout = engine.layout(&reopened, 72.0);
        let before_w = before_layout.lines[0].x1 - before_layout.lines[0].x0;
        let after_w = after_layout.lines[0].x1 - after_layout.lines[0].x0;
        assert!((before_w - after_w).abs() < 0.01, "w={weight}, faux=({faux_bold},{faux_italic}): pre-save width {before_w} vs reopened {after_w}");
        if want_faux_bold {
            assert!(after_layout.styles[0].faux_bold || after_layout.faces.iter().any(|f| f.embolden), "reopened text must still render bold");
        }
        let before_skew = drawn_skew(&before_layout);
        let after_skew = drawn_skew(&after_layout);
        assert_eq!(before_skew, crate::render::FAUX_ITALIC_DEG, "w={weight}, faux=({faux_bold},{faux_italic}): pre-save drawn skew");
        assert_eq!(before_skew, after_skew, "w={weight}, faux=({faux_bold},{faux_italic}): drawn skew before save ({before_skew}) vs reopened ({after_skew})");

        let mut db = FontDb::new();
        assert!(db.family_draws_face(crate::fonts::MONO_FAMILY, "JetBrainsMono-Regular", run.weight, run.italic));
    }

    // Uninstalled family still synthesizes the fallback PostScript name.
    let missing_layer = TextLayer {
        text: "Hello".into(),
        runs: vec![TextRun {
            len: 5,
            style: CharStyle { font_family: "Uninstalled Test Family".into(), weight: 700, italic: true, postscript_name: None, ..Default::default() },
        }],
        ..Default::default()
    };
    let missing_tysh = crate::psd::build_tysh(&missing_layer, 72.0, None).unwrap();
    let missing_reopened = crate::psd::text_layer_from_tysh(&missing_tysh, 72.0).unwrap();
    assert_eq!(missing_reopened.char_runs()[0].style.postscript_name.as_deref(), Some("UninstalledTestFamily-BoldItalic"));
    assert!(!missing_reopened.char_runs()[0].style.faux_bold);

    // Explicit `postscript_name` is preserved unchanged even if that face is not installed.
    let explicit_layer = TextLayer {
        text: "Hello".into(),
        runs: vec![TextRun {
            len: 5,
            style: CharStyle {
                font_family: crate::fonts::MONO_FAMILY.into(),
                weight: 700,
                italic: true,
                postscript_name: Some("JetBrainsMono-BoldItalic".into()),
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let explicit_tysh = crate::psd::build_tysh(&explicit_layer, 72.0, None).unwrap();
    let explicit_reopened = crate::psd::text_layer_from_tysh(&explicit_tysh, 72.0).unwrap();
    assert_eq!(explicit_reopened.char_runs()[0].style.postscript_name.as_deref(), Some("JetBrainsMono-BoldItalic"));
}

/// #35372: for an installed variable font, PSD export preserves named instances and spanned
/// non-default weights (without resetting them to the base Regular face), while still writing the
/// real base face PostScript name when the requested slant is genuinely unavailable at the default
/// weight.
#[test]
fn variable_font_psd_export_preserves_spanned_weight_and_instances_without_missing_face() {
    use photocraft_doc::{
        TextLayer,
        text::{FontVariation, TextRun},
    };

    const FAMILY: &str = "Var Export Probe";
    {
        let mut engine = crate::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !engine.has_family(FAMILY) {
            engine.register_font_data(instance_font_named(&INTER_REGULAR, FAMILY, Some("VarExportProbe"), "Light Condensed"));
        }
    }

    let round_trip = |style: CharStyle| {
        let layer = TextLayer { text: "Hello".into(), runs: vec![TextRun { len: 5, style }], ..Default::default() };
        let tysh = crate::psd::build_tysh(&layer, 72.0, None).unwrap();
        let reopened = crate::psd::text_layer_from_tysh(&tysh, 72.0).unwrap();
        reopened.char_runs()[0].style.clone()
    };

    // 1. Named instance with explicit PostScript name ("Heavy" -> "InstanceTest-Black"), both via
    //    `weight: 900` and via an explicit `wght` variation override on `weight: 400`.
    let heavy = round_trip(CharStyle { font_family: FAMILY.into(), font_style: "Heavy".into(), weight: 900, ..Default::default() });
    assert_eq!(heavy.postscript_name.as_deref(), Some("InstanceTest-Black"));
    assert_eq!(heavy.weight, 900);
    let heavy_var = round_trip(CharStyle {
        font_family: FAMILY.into(),
        weight: 400,
        variations: vec![FontVariation { axis: "wght".into(), value: 900.0 }],
        ..Default::default()
    });
    assert_eq!(heavy_var.postscript_name.as_deref(), Some("InstanceTest-Black"));
    assert_eq!(heavy_var.weight, 900);

    // 2. Named instance with derived PostScript name ("Light Condensed" -> "VarExportProbe-LightCondensed")
    //    when `wdth` matches the condensed instance's width (75).
    let light_condensed = round_trip(CharStyle {
        font_family: FAMILY.into(),
        font_style: "Light Condensed".into(),
        weight: 300,
        variations: vec![FontVariation { axis: "wdth".into(), value: 75.0 }],
        ..Default::default()
    });
    assert_eq!(light_condensed.postscript_name.as_deref(), Some("VarExportProbe-LightCondensed"));
    assert_eq!(light_condensed.weight, 300);

    // 2b. Default width (no explicit `wdth` variation) at weight 300 must not pick the condensed
    //     instance; it preserves weight 300 at default width without narrowing on reopen.
    let light_default = round_trip(CharStyle { font_family: FAMILY.into(), weight: 300, ..Default::default() });
    assert_eq!(light_default.postscript_name.as_deref(), Some("VarExportProbe-Light"));
    assert_eq!(light_default.weight, 300);

    // 3. Spanned non-default weight with no named instance (700): keeps Bold weight instead of
    //    resetting to Regular (400), and still counts as drawn by the variable face.
    let bold = round_trip(CharStyle { font_family: FAMILY.into(), weight: 700, ..Default::default() });
    assert_eq!(bold.postscript_name.as_deref(), Some("VarExportProbe-Bold"));
    assert_eq!(bold.weight, 700);

    // 4. Unavailable slant at non-default spanned weight (700 + italic + faux_italic on an
    //    upright-only variable font): preserves weight 700 using the drawn upright slant instead
    //    of dropping to Regular (400) or fabricating "VarExportProbe-BoldItalic".
    let faux_italic_bold = round_trip(CharStyle { font_family: FAMILY.into(), weight: 700, italic: true, faux_italic: true, ..Default::default() });
    assert_eq!(faux_italic_bold.postscript_name.as_deref(), Some("VarExportProbe-Bold"));
    assert_eq!(faux_italic_bold.weight, 700);
    assert!(faux_italic_bold.faux_italic);

    // 5. Unavailable slant at default weight (400 + italic + faux_italic on an upright-only
    //    variable font): writes the real installed base face PostScript name.
    let faux_italic_regular = round_trip(CharStyle { font_family: FAMILY.into(), weight: 400, italic: true, faux_italic: true, ..Default::default() });
    assert_eq!(faux_italic_regular.postscript_name.as_deref(), Some("InstanceTest-Regular"));
    assert_eq!(faux_italic_regular.weight, 400);
    assert!(faux_italic_regular.faux_italic);

    let mut engine = crate::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for (label, run) in [
        ("heavy", &heavy),
        ("light_condensed", &light_condensed),
        ("light_default", &light_default),
        ("bold", &bold),
        ("faux_italic_bold", &faux_italic_bold),
        ("faux_italic_regular", &faux_italic_regular),
    ] {
        let ps = run.postscript_name.as_deref().unwrap();
        assert!(engine.fonts.family_draws_face(FAMILY, ps, run.weight, run.italic), "{label}: {ps} must be drawn by {FAMILY}");
    }
}

/// Builds an upright variable font with `wght` (100–900, default 400) and `slnt` (-20–0, default 0)
/// axes and three named instances:
/// - "Regular" (wght=400, slnt=0) -> `<prefix>-Regular`
/// - "Oblique" (wght=400, slnt=-10) -> `<prefix>-Oblique`
/// - "Bold Italic" (wght=700, slnt=-14) -> `<prefix>-BoldItalic`
fn slnt_variable_font(source: &[u8], family: &str, prefix: &str) -> Vec<u8> {
    let reg_ps = format!("{prefix}-Regular");
    let obl_ps = format!("{prefix}-Oblique");
    let bi_ps = format!("{prefix}-BoldItalic");
    let names: Vec<(u16, &str)> = vec![
        (1, family),
        (2, "Regular"),
        (6, &reg_ps),
        (16, family),
        (25, prefix),
        (256, "Weight"),
        (257, "Slant"),
        (258, "Regular"),
        (259, &reg_ps),
        (260, "Oblique"),
        (261, &obl_ps),
        (262, "Bold Italic"),
        (263, &bi_ps),
    ];
    let mut name = Vec::new();
    let mut strings = Vec::new();
    for value in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
        name.extend(value.to_be_bytes());
    }
    for (id, value) in names {
        let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            name.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    name.extend(strings);
    // Two axes (wght, slnt) of 20 bytes, three instances of 14 bytes (4 + 2*4 + 2).
    let mut fvar = Vec::new();
    for n in [1u16, 0, 16, 2, 2, 20, 3, 14] {
        fvar.extend(n.to_be_bytes());
    }
    for (tag, min, default, max, name_id) in [(b"wght", 100.0, 400.0, 900.0, 256u16), (b"slnt", -20.0, 0.0, 0.0, 257)] {
        fvar.extend(tag);
        for v in [min, default, max] {
            fvar.extend(fixed(v));
        }
        fvar.extend([0, 0]);
        fvar.extend(name_id.to_be_bytes());
    }
    for (subfamily, coords, ps) in [(258u16, [400.0, 0.0], 259u16), (260, [400.0, -10.0], 261), (262, [700.0, -14.0], 263)] {
        fvar.extend(subfamily.to_be_bytes());
        fvar.extend([0, 0]);
        for v in coords {
            fvar.extend(fixed(v));
        }
        fvar.extend(ps.to_be_bytes());
    }
    let count = u16::from_be_bytes(source[4..6].try_into().unwrap()) as usize;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
        .map(|i| {
            let r = 12 + i * 16;
            let at = u32::from_be_bytes(source[r + 8..r + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(source[r + 12..r + 16].try_into().unwrap()) as usize;
            (source[r..r + 4].try_into().unwrap(), source[at..at + len].to_vec())
        })
        .filter(|(tag, _)| tag != b"name")
        .collect();
    tables.push((*b"name", name));
    tables.push((*b"fvar", fvar));
    tables.sort_by_key(|(tag, _)| *tag);
    let mut out = source[0..4].to_vec();
    for n in [tables.len() as u16, 0, 0, 0] {
        out.extend(n.to_be_bytes());
    }
    let mut at = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend(tag);
        out.extend(0u32.to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// #35372: an upright variable face with a `slnt` axis must preserve its effective slant across
/// PSD export/reopen without a missing-font warning, and `matching_instance_postscript` must
/// compare numeric `slnt` coordinates so a less-slanted named instance (e.g. `-10` vs `-14`) is
/// not selected for an italic request or a mismatched explicit `slnt`.
#[test]
fn slnt_variable_font_psd_export_preserves_slant_and_rejects_mismatched_instances() {
    use photocraft_doc::{
        TextLayer,
        text::{FontVariation, TextRun},
    };

    const FAMILY: &str = "Var Slant Probe";
    const PREFIX: &str = "VarSlantProbe";
    let font_bytes = slnt_variable_font(&INTER_REGULAR, FAMILY, PREFIX);
    {
        let mut shared = crate::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !shared.has_family(FAMILY) {
            shared.register_font_data(font_bytes.clone());
        }
    }
    let mut engine = crate::TextEngine::new();
    engine.fonts.register_font_data(font_bytes);

    // 1. Implicit italic at weight 400 draws slnt=-14. The only slanted instance at 400 is
    //    "Oblique" at slnt=-10, which must be rejected; export must also not fall back to the
    //    upright "VarSlantProbe-Regular". Reopening must keep slnt=-14 with no missing-font warning.
    let italic_400 = CharStyle { font_family: FAMILY.into(), weight: 400, italic: true, size_pt: 24.0, ..Default::default() };
    let layer_400 = TextLayer { text: "Hello".into(), runs: vec![TextRun { len: 5, style: italic_400 }], ..Default::default() };
    let before_400 = engine.layout(&layer_400, 72.0);
    let tysh_400 = crate::psd::build_tysh(&layer_400, 72.0, None).unwrap();
    let reopened_400 = crate::psd::text_layer_from_tysh(&tysh_400, 72.0).unwrap();
    let run_400 = &reopened_400.char_runs()[0].style;
    assert_eq!(run_400.postscript_name.as_deref(), Some("VarSlantProbe-Italic"));
    assert!(run_400.italic && !run_400.faux_italic);
    assert!(engine.fonts.family_draws_face(FAMILY, "VarSlantProbe-Italic", run_400.weight, run_400.italic));
    let after_400 = engine.layout(&reopened_400, 72.0);
    assert_eq!(before_400.faces[0].coords, after_400.faces[0].coords, "reopened slnt coords must match pre-save (-14)");
    assert!(before_400.faces[0].coords[1] < 0, "pre-save layout must apply negative slnt axis");

    // 2. Implicit italic at weight 700 matches the "Bold Italic" instance (wght=700, slnt=-14).
    let italic_700 = CharStyle { font_family: FAMILY.into(), weight: 700, italic: true, size_pt: 24.0, ..Default::default() };
    let layer_700 = TextLayer { text: "Hello".into(), runs: vec![TextRun { len: 5, style: italic_700 }], ..Default::default() };
    let before_700 = engine.layout(&layer_700, 72.0);
    let tysh_700 = crate::psd::build_tysh(&layer_700, 72.0, None).unwrap();
    let reopened_700 = crate::psd::text_layer_from_tysh(&tysh_700, 72.0).unwrap();
    let run_700 = &reopened_700.char_runs()[0].style;
    assert_eq!(run_700.postscript_name.as_deref(), Some("VarSlantProbe-BoldItalic"));
    assert!(!run_700.faux_italic);
    assert!(engine.fonts.family_draws_face(FAMILY, "VarSlantProbe-BoldItalic", run_700.weight, run_700.italic));
    let after_700 = engine.layout(&reopened_700, 72.0);
    assert_eq!(before_700.faces[0].coords, after_700.faces[0].coords, "reopened Bold Italic slnt coords must match pre-save");

    // 3. Explicit slnt=-10 selects "VarSlantProbe-Oblique", whereas explicit slnt=-14 rejects it.
    let explicit_10 = CharStyle {
        font_family: FAMILY.into(),
        weight: 400,
        italic: false,
        variations: vec![FontVariation { axis: "slnt".into(), value: -10.0 }],
        ..Default::default()
    };
    assert_eq!(engine.fonts.drawn_postscript(&explicit_10).as_deref(), Some("VarSlantProbe-Oblique"));
    let explicit_14 = CharStyle {
        font_family: FAMILY.into(),
        weight: 400,
        italic: true,
        variations: vec![FontVariation { axis: "slnt".into(), value: -14.0 }],
        ..Default::default()
    };
    assert_eq!(engine.fonts.drawn_postscript(&explicit_14), None);
}

/// Builds an upright variable font with `wght` (100–900, default 400) and `opsz` (8–144, default 14)
/// axes and named instances specified as `(subfamily, wght, opsz, ps_name)`.
fn opsz_variable_font(source: &[u8], family: &str, base_ps: &str, instances: &[(&str, f32, f32, &str)]) -> Vec<u8> {
    let mut names: Vec<(u16, &str)> = vec![(1, family), (2, "Regular"), (6, base_ps), (16, family), (256, "Weight"), (257, "Optical Size")];
    let mut next_id = 258u16;
    let mut inst_records = Vec::with_capacity(instances.len());
    for &(subfamily, wght, opsz, ps) in instances {
        let sub_id = next_id;
        let ps_id = next_id + 1;
        next_id += 2;
        names.push((sub_id, subfamily));
        names.push((ps_id, ps));
        inst_records.push((sub_id, [wght, opsz], ps_id));
    }
    let mut name = Vec::new();
    let mut strings = Vec::new();
    for value in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
        name.extend(value.to_be_bytes());
    }
    for (id, value) in names {
        let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            name.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    name.extend(strings);
    // Two axes (wght, opsz) of 20 bytes, N instances of 14 bytes (4 + 2*4 + 2).
    let mut fvar = Vec::new();
    for n in [1u16, 0, 16, 2, 2, 20, inst_records.len() as u16, 14] {
        fvar.extend(n.to_be_bytes());
    }
    for (tag, min, default, max, name_id) in [(b"wght", 100.0, 400.0, 900.0, 256u16), (b"opsz", 8.0, 14.0, 144.0, 257)] {
        fvar.extend(tag);
        for v in [min, default, max] {
            fvar.extend(fixed(v));
        }
        fvar.extend([0, 0]);
        fvar.extend(name_id.to_be_bytes());
    }
    for (subfamily, coords, ps) in inst_records {
        fvar.extend(subfamily.to_be_bytes());
        fvar.extend([0, 0]);
        for v in coords {
            fvar.extend(fixed(v));
        }
        fvar.extend(ps.to_be_bytes());
    }
    let count = u16::from_be_bytes(source[4..6].try_into().unwrap()) as usize;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
        .map(|i| {
            let r = 12 + i * 16;
            let at = u32::from_be_bytes(source[r + 8..r + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(source[r + 12..r + 16].try_into().unwrap()) as usize;
            (source[r..r + 4].try_into().unwrap(), source[at..at + len].to_vec())
        })
        .filter(|(tag, _)| tag != b"name")
        .collect();
    tables.push((*b"name", name));
    tables.push((*b"fvar", fvar));
    tables.sort_by_key(|(tag, _)| *tag);
    let mut out = source[0..4].to_vec();
    for n in [tables.len() as u16, 0, 0, 0] {
        out.extend(n.to_be_bytes());
    }
    let mut at = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend(tag);
        out.extend(0u32.to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// #35372: `matching_instance_postscript` must compare effective optical size (`opsz`, including
/// automatic `opsz = size_pt`) before selecting a named instance, so a 24 pt style does not pick
/// a Text instance at `opsz=12` and pin its optical size on reopen.
#[test]
fn opsz_variable_font_psd_export_compares_effective_optical_size() {
    use photocraft_doc::{
        TextLayer,
        text::{FontVariation, TextRun},
    };

    const FAMILY: &str = "Var Opsz Probe";
    let font_bytes = opsz_variable_font(
        &INTER_REGULAR,
        FAMILY,
        "VarOpszProbe-Regular",
        &[
            ("Text", 400.0, 12.0, "VarOpszProbe-Text"),
            ("Display", 400.0, 24.0, "VarOpszProbe-Display"),
            ("Black Display", 900.0, 24.0, "VarOpszProbe-BlackDisplay"),
        ],
    );
    {
        let mut shared = crate::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !shared.has_family(FAMILY) {
            shared.register_font_data(font_bytes.clone());
        }
    }
    let mut engine = crate::TextEngine::new();
    engine.fonts.register_font_data(font_bytes);

    // 1. At 24 pt (automatic opsz=24), "Text" (opsz=12) is rejected and "Display" (opsz=24) wins.
    let at_24 = CharStyle { font_family: FAMILY.into(), weight: 400, size_pt: 24.0, ..Default::default() };
    assert_eq!(engine.fonts.drawn_postscript(&at_24).as_deref(), Some("VarOpszProbe-Display"));

    // 2. At 18 pt (no matching opsz instance), neither instance is picked; export writes the base
    //    face so reopen retains automatic opsz=18 rather than pinning opsz=12.
    let at_18 = CharStyle { font_family: FAMILY.into(), weight: 400, size_pt: 18.0, ..Default::default() };
    assert_eq!(engine.fonts.drawn_postscript(&at_18).as_deref(), Some("VarOpszProbe-Regular"));
    let layer_18 = TextLayer { text: "Hello".into(), runs: vec![TextRun { len: 5, style: at_18 }], ..Default::default() };
    let before_18 = engine.layout(&layer_18, 72.0);
    let tysh_18 = crate::psd::build_tysh(&layer_18, 72.0, None).unwrap();
    let reopened_18 = crate::psd::text_layer_from_tysh(&tysh_18, 72.0).unwrap();
    assert_eq!(reopened_18.char_runs()[0].style.postscript_name.as_deref(), Some("VarOpszProbe-Regular"));
    let after_18 = engine.layout(&reopened_18, 72.0);
    assert_eq!(before_18.faces[0].coords, after_18.faces[0].coords, "reopened automatic opsz=18 must match pre-save");

    // 3. Explicit opsz=24 at 12 pt selects "Display" rather than "Text".
    let explicit_24 = CharStyle {
        font_family: FAMILY.into(),
        weight: 400,
        size_pt: 12.0,
        variations: vec![FontVariation { axis: "opsz".into(), value: 24.0 }],
        ..Default::default()
    };
    assert_eq!(engine.fonts.drawn_postscript(&explicit_24).as_deref(), Some("VarOpszProbe-Display"));

    // 4. Superscript at 24 pt draws at 24 * 0.583 ~= 14 pt: must not select "Display" (opsz=24),
    //    keeping automatic opsz on reopen.
    let super_24 =
        CharStyle { font_family: FAMILY.into(), weight: 400, size_pt: 24.0, baseline: photocraft_doc::text::FontBaseline::Superscript, ..Default::default() };
    assert_eq!(engine.fonts.drawn_postscript(&super_24).as_deref(), Some("VarOpszProbe-Regular"));
    let layer_super = TextLayer { text: "Hello".into(), runs: vec![TextRun { len: 5, style: super_24 }], ..Default::default() };
    let before_super = engine.layout(&layer_super, 72.0);
    let tysh_super = crate::psd::build_tysh(&layer_super, 72.0, None).unwrap();
    let reopened_super = crate::psd::text_layer_from_tysh(&tysh_super, 72.0).unwrap();
    assert_eq!(reopened_super.char_runs()[0].style.postscript_name.as_deref(), Some("VarOpszProbe-Regular"));
    let after_super = engine.layout(&reopened_super, 72.0);
    assert_eq!(before_super.faces[0].coords, after_super.faces[0].coords, "reopened superscript automatic opsz must match pre-save");

    // 5. Explicit wght=900 on weight=400 at 18 pt rejects "Black Display" (opsz=24), and the
    //    fallback PostScript name must preserve weight 900 rather than falling back to Regular.
    let wght_900_18 = CharStyle {
        font_family: FAMILY.into(),
        weight: 400,
        size_pt: 18.0,
        variations: vec![FontVariation { axis: "wght".into(), value: 900.0 }],
        ..Default::default()
    };
    let layer_900 = TextLayer { text: "Hello".into(), runs: vec![TextRun { len: 5, style: wght_900_18 }], ..Default::default() };
    let tysh_900 = crate::psd::build_tysh(&layer_900, 72.0, None).unwrap();
    let reopened_900 = crate::psd::text_layer_from_tysh(&tysh_900, 72.0).unwrap();
    assert_eq!(reopened_900.char_runs()[0].style.postscript_name.as_deref(), Some("VarOpszProbe-Black"));
    assert_eq!(reopened_900.char_runs()[0].style.weight, 900);
}

/// #35372: positive tsume on a Regular-only font with automatic bold and italic synthesis (no
/// explicit faux flags) must measure the same 59/2048 em widening as after PSD export/reopen when
/// both faux flags become explicit, keeping glyph positions and line advances identical.
#[test]
fn tsume_with_synthesized_bold_and_italic_matches_reopened_layout() {
    use photocraft_doc::{TextLayer, text::TextRun};

    let mut engine = crate::TextEngine::new();
    let style = CharStyle {
        font_family: crate::fonts::MONO_FAMILY.into(),
        weight: 700,
        italic: true,
        faux_bold: false,
        faux_italic: false,
        tsume: 0.5,
        size_pt: 24.0,
        postscript_name: None,
        ..Default::default()
    };
    let layer = TextLayer { text: "Hello".into(), runs: vec![TextRun { len: 5, style }], ..Default::default() };
    let before = engine.layout(&layer, 72.0);
    let tysh = crate::psd::build_tysh(&layer, 72.0, None).unwrap();
    let reopened = crate::psd::text_layer_from_tysh(&tysh, 72.0).unwrap();
    assert!(reopened.char_runs()[0].style.faux_bold && reopened.char_runs()[0].style.faux_italic);
    let after = engine.layout(&reopened, 72.0);

    let before_w = before.lines[0].x1 - before.lines[0].x0;
    let after_w = after.lines[0].x1 - after.lines[0].x0;
    assert!((before_w - after_w).abs() < 1e-3, "tsume line width changed across save/reopen: {before_w} vs {after_w}");
    assert_eq!(before.glyphs.len(), after.glyphs.len());
    for (i, (bg, ag)) in before.glyphs.iter().zip(&after.glyphs).enumerate() {
        assert!((bg.x - ag.x).abs() < 1e-3, "glyph {i} x shifted across save/reopen: {} vs {}", bg.x, ag.x);
    }
}

/// #35372: an installed static face without a PostScript name ignores `wght` variations in layout,
/// so the PSD export fallback must keep `style.weight` rather than writing `<Family>-Black` and
/// triggering a missing-font warning on reopen.
#[test]
fn nameless_static_face_ignores_wght_variation_on_psd_export() {
    use photocraft_doc::{
        TextLayer,
        text::{FontVariation, TextRun},
    };

    const FAMILY: &str = "Nameless Static Probe";
    let font_bytes = static_font(&INTER_REGULAR, FAMILY, FAMILY, "Regular", "");
    {
        let mut shared = crate::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if shared.fonts.faces(FAMILY).is_empty() {
            shared.register_font_data(font_bytes.clone());
        }
    }
    let mut engine = crate::TextEngine::new();
    engine.fonts.register_font_data(font_bytes);

    let style = CharStyle {
        font_family: FAMILY.into(),
        weight: 400,
        postscript_name: None,
        variations: vec![FontVariation { axis: "wght".into(), value: 900.0 }],
        ..Default::default()
    };
    let layer = TextLayer { text: "Hello".into(), runs: vec![TextRun { len: 5, style }], ..Default::default() };
    let tysh = crate::psd::build_tysh(&layer, 72.0, None).unwrap();
    let reopened = crate::psd::text_layer_from_tysh(&tysh, 72.0).unwrap();
    let run = &reopened.char_runs()[0].style;
    assert_eq!(run.postscript_name.as_deref(), Some("NamelessStaticProbe-Regular"));
    assert_eq!(run.weight, 400);
    assert!(engine.fonts.family_draws_face(FAMILY, "NamelessStaticProbe-Regular", run.weight, run.italic));

    // When the family is not installed, there is no drawn static face proving `wght` is ignored,
    // so an explicit `wght` override is preserved in the synthesized PostScript name.
    let missing_style = CharStyle {
        font_family: "Uninstalled Var Probe".into(),
        weight: 400,
        postscript_name: None,
        variations: vec![FontVariation { axis: "wght".into(), value: 900.0 }],
        ..Default::default()
    };
    let missing_layer = TextLayer { text: "Hello".into(), runs: vec![TextRun { len: 5, style: missing_style }], ..Default::default() };
    let missing_tysh = crate::psd::build_tysh(&missing_layer, 72.0, None).unwrap();
    let missing_reopened = crate::psd::text_layer_from_tysh(&missing_tysh, 72.0).unwrap();
    let missing_run = &missing_reopened.char_runs()[0].style;
    assert_eq!(missing_run.postscript_name.as_deref(), Some("UninstalledVarProbe-Black"));
    assert_eq!(missing_run.weight, 900);
}
