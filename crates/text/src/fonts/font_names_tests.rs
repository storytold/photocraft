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
    let custom = width(CharStyle { postscript_name: Some("InstanceTest_500wght_80wdth".into()), ..base.clone() });
    let custom_axes = width(CharStyle { variations: vec![FontVariation { axis: "wdth".into(), value: 80.0 }], ..base.clone() });
    let explicit = width(CharStyle { variations: axes, ..base });
    assert!(instance < custom && custom < family);
    assert!((custom - custom_axes).abs() < 0.5, "custom PSD instance should shape at width 80");
    assert!(explicit < family * 0.8, "wdth 75 is narrower: {explicit} vs {family}");
    assert!((instance - explicit).abs() < 0.5, "instance: {instance} px, its axes: {explicit} px, default instance: {family} px");
}

/// Variable-font `fvar` named instances resolve as exact PostScript faces (including explicit
/// `postScriptNameID` and name-25 `VARIATIONS_POSTSCRIPT_NAME_PREFIX` on split italic variable
/// files such as `UbuntuSansItalic-BoldItalic`), recovering the true family instead of guessing
/// a missing `"<Family> Italic"` family (#6085).
#[test]
fn named_instances_resolve_as_exact_postscript_faces() {
    let mut split_italic = instance_font(&INTER_REGULAR);
    // Rewrite the synthesized variable font's `name` table as an italic variable file of family
    // "Split Var" whose PostScript variation prefix (name 25) is "SplitVarItalic".
    let count = u16::from_be_bytes(split_italic[4..6].try_into().unwrap()) as usize;
    let mut name_rec = 0;
    for i in 0..count {
        let r = 12 + i * 16;
        let off = u32::from_be_bytes(split_italic[r + 8..r + 12].try_into().unwrap()) as usize;
        match &split_italic[r..r + 4] {
            b"name" => name_rec = r,
            b"OS/2" => split_italic[off + 62..off + 64].copy_from_slice(&1u16.to_be_bytes()),
            b"head" => split_italic[off + 44..off + 46].copy_from_slice(&2u16.to_be_bytes()),
            _ => {}
        }
    }
    let names = [
        (1u16, "Split Var"),
        (2, "Italic"),
        (6, "SplitVar-Italic"),
        (16, "Split Var"),
        (17, "Italic"),
        (25, "SplitVarItalic"),
        (256, "Weight"),
        (257, "Width"),
        (258, "Bold Italic"),
        (259, "SplitVarItalic-HeavyItalic"),
        (260, "Heavy Italic"),
    ];
    let mut table = Vec::new();
    let mut strings = Vec::new();
    for v in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
        table.extend(v.to_be_bytes());
    }
    for (id, value) in names {
        let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            table.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    table.extend(strings);
    let end = split_italic.len() as u32;
    split_italic[name_rec + 8..name_rec + 12].copy_from_slice(&end.to_be_bytes());
    split_italic[name_rec + 12..name_rec + 16].copy_from_slice(&(table.len() as u32).to_be_bytes());
    split_italic.extend(table);

    let mut db = FontDb::new();
    db.register_font_data(instance_font(&INTER_REGULAR));
    db.register_font_data(split_italic);

    let insts = db.named_instances("Instance Test");
    assert_eq!(
        insts.iter().map(|i| (i.style.as_str(), i.postscript_name.as_deref(), i.weight as u16, i.italic)).collect::<Vec<_>>(),
        [("Light Condensed", Some("InstanceTest-LightCondensed"), 300, false), ("Heavy", Some("InstanceTest-Black"), 900, false)]
    );
    assert_eq!(db.named_style_instance("Instance Test", "light condensed", false).and_then(|i| i.postscript_name), Some("InstanceTest-LightCondensed".into()));

    assert_eq!(db.resolve_postscript("InstanceTest-LightCondensed"), ResolvedFont { family: "Instance Test".into(), weight: 300, italic: false, exact: true });
    assert_eq!(db.resolve_postscript("InstanceTest-Black"), ResolvedFont { family: "Instance Test".into(), weight: 900, italic: false, exact: true });
    assert_eq!(db.resolve_postscript("SplitVarItalic-BoldItalic"), ResolvedFont { family: "Split Var".into(), weight: 300, italic: true, exact: true });
    assert_eq!(db.resolve_postscript("SplitVarItalic-HeavyItalic"), ResolvedFont { family: "Split Var".into(), weight: 900, italic: true, exact: true });
}

#[test]
fn instance_by_postscript_prefers_literal_punctuation_before_normalized_match() {
    // Two explicit PostScript names in the same family whose normalized keys collide:
    // `Var-A-B` precedes `Var-AB`. Querying `Var-AB` must match `Var-AB` (weight 900), not `Var-A-B` (300).
    let mut font = instance_font_built(&INTER_REGULAR, "Punct Var", Some("Var"), "First", ("Second", true));
    let count = u16::from_be_bytes(font[4..6].try_into().unwrap()) as usize;
    let mut name_rec = 0;
    let mut fvar_off = 0;
    for i in 0..count {
        let r = 12 + i * 16;
        let off = u32::from_be_bytes(font[r + 8..r + 12].try_into().unwrap()) as usize;
        match &font[r..r + 4] {
            b"name" => name_rec = r,
            b"fvar" => fvar_off = off,
            _ => {}
        }
    }
    // Instance 0 starts at fvar + 16 + 2*20 = fvar + 56, size 14; its postScriptNameID is at +12..+14.
    // Give instance 0 explicit PS ID 261 ("Var-A-B") and instance 1 explicit PS ID 259 ("Var-AB").
    font[fvar_off + 56 + 12..fvar_off + 56 + 14].copy_from_slice(&261u16.to_be_bytes());
    let names = [
        (1u16, "Punct Var"),
        (2, "Regular"),
        (6, "PunctVar-Regular"),
        (16, "Punct Var"),
        (25, "Var"),
        (256, "Weight"),
        (257, "Width"),
        (258, "First"),
        (259, "Var-AB"),
        (260, "Second"),
        (261, "Var-A-B"),
    ];
    let mut table = Vec::new();
    let mut strings = Vec::new();
    for v in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
        table.extend(v.to_be_bytes());
    }
    for (id, value) in names {
        let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            table.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    table.extend(strings);
    let end = font.len() as u32;
    font[name_rec + 8..name_rec + 12].copy_from_slice(&end.to_be_bytes());
    font[name_rec + 12..name_rec + 16].copy_from_slice(&(table.len() as u32).to_be_bytes());
    font.extend(table);

    let mut db = FontDb::new();
    db.register_font_data(font);
    let exact = db.instance_by_postscript("Punct Var", "Var-AB").unwrap();
    assert_eq!((exact.style.as_str(), exact.weight as u16), ("Second", 900));
    let dashed = db.instance_by_postscript("Punct Var", "Var-A-B").unwrap();
    assert_eq!((dashed.style.as_str(), dashed.weight as u16), ("First", 300));
}

#[test]
fn literal_postscript_face_wins_over_coordinate_match_cold_and_warm() {
    let alpha_var = instance_font_named(&INTER_REGULAR, "Alpha", Some("Alpha"), "Light");
    let zeta_static = static_font(&INTER_SEMIBOLD, "Zeta", "Zeta", "Regular", "Alpha_650wght");
    // Cold lookup: Alpha sorts ahead of Zeta, yet Zeta's literal face must still win.
    let mut cold = FontDb::new();
    cold.register_font_data(alpha_var.clone());
    cold.register_font_data(zeta_static.clone());
    let resolved_cold = cold.resolve_postscript("Alpha_650wght");
    assert_eq!(resolved_cold.family, "Zeta");
    assert!(resolved_cold.exact);

    // Warm lookup (after scanning Zeta earlier): same result.
    let mut warm = FontDb::new();
    warm.register_font_data(alpha_var.clone());
    warm.register_font_data(zeta_static);
    let _ = warm.resolve_postscript("Zeta-Missing");
    let resolved_warm = warm.resolve_postscript("Alpha_650wght");
    assert_eq!(resolved_warm, resolved_cold);

    // Without a literal match, the coordinate name still resolves to Alpha.
    let coord = cold.resolve_postscript("Alpha_550wght");
    assert_eq!(coord, ResolvedFont { family: "Alpha".into(), weight: 550, italic: false, exact: true });
}

#[test]
fn resolve_postscript_with_variations_respects_supported_axes_and_keeps_heuristic_style() {
    use photocraft_doc::text::FontVariation;

    let mut db = FontDb::new();
    let mut static_bold = static_font(&INTER_SEMIBOLD, "Static Test", "Static Test", "Bold", "StaticTest-Bold");
    let count = u16::from_be_bytes(static_bold[4..6].try_into().unwrap()) as usize;
    for i in 0..count {
        let r = 12 + i * 16;
        if &static_bold[r..r + 4] == b"OS/2" {
            let off = u32::from_be_bytes(static_bold[r + 8..r + 12].try_into().unwrap()) as usize;
            static_bold[off + 4..off + 6].copy_from_slice(&700u16.to_be_bytes());
        }
    }
    db.register_font_data(static_bold);
    db.register_font_data(instance_font(&INTER_REGULAR));
    let wght_400 = [FontVariation { axis: "wght".into(), value: 400.0 }];
    let wght_650 = [FontVariation { axis: "wght".into(), value: 650.0 }];

    // Exact static face: leftover `wght=650` must not replace the static face's own weight (700).
    let static_exact = db.resolve_postscript_with_variations("StaticTest-Bold", &wght_650);
    assert!(static_exact.exact);
    assert_eq!(static_exact.weight, 700);

    // Non-exact heuristic recovery: `StaticTest-BoldMT` guesses weight 700; leftover `wght=400` must not overwrite it.
    let heuristic = db.resolve_postscript_with_variations("StaticTest-BoldMT", &wght_400);
    assert!(!heuristic.exact);
    assert_eq!(heuristic.family, "Static Test");
    assert_eq!(heuristic.weight, 700);

    let mut style = CharStyle {
        font_family: "Missing Family".into(),
        postscript_name: Some("StaticTest-BoldMT".into()),
        variations: wght_400.to_vec(),
        ..Default::default()
    };
    crate::layout::adopt_postscript_face(&mut db, &mut style);
    assert_eq!((style.font_family.as_str(), style.weight), ("Static Test", 700));

    // Exact variable instance supporting `wght`: variation override still applies.
    let var_exact = db.resolve_postscript_with_variations("InstanceTest-Black", &wght_650);
    assert!(var_exact.exact);
    assert_eq!((var_exact.family.as_str(), var_exact.weight), ("Instance Test", 650));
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
