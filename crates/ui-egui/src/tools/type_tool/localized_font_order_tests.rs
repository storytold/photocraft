use std::sync::Arc;

use craft::font_catalog::{Catalog, FontEnv, Limits, Os, Source};
use craft::font_manager::picker::{FamilyInfos, FontFilters, family_rows};
use serde_json::json;

const LOCALIZED_NAME: &str = "A Localized Face";
/// The Korean family name the test writes into the font for #10321.
const KOREAN_NAME: &str = "제트브레인스 모노";

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

fn localized_jetbrains_mono() -> Vec<u8> {
    localized_jetbrains_mono_in(0x0411, LOCALIZED_NAME)
}

/// JetBrains Mono with a Windows family-name record `name` in the language `lcid` (0x0411 Japanese, 0x0412 Korean).
fn localized_jetbrains_mono_in(lcid: u16, name: &str) -> Vec<u8> {
    let label: Vec<_> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
    jetbrains_mono_with_family_record(1, lcid, &label)
}

/// The bundled JetBrains Mono with one more Windows family-name record (name ID 1) in `encoding` and `language`,
/// storing `label` as given.
fn jetbrains_mono_with_family_record(encoding: u16, language: u16, label: &[u8]) -> Vec<u8> {
    let mut bytes = photocraft_text::fonts::JETBRAINS_MONO_REGULAR.clone();
    let table_directory_end = 12 + 16 * usize::from(u16_at(&bytes, 4));
    let name_entry = (12..table_directory_end).step_by(16).find(|&entry| &bytes[entry..entry + 4] == b"name").expect("bundled font has a name table");
    let table = u32::from_be_bytes(bytes[name_entry + 8..name_entry + 12].try_into().unwrap()) as usize;
    let strings = table + usize::from(u16_at(&bytes, table + 4));
    let records_start = table + 6;
    let records_end = records_start + 12 * usize::from(u16_at(&bytes, table + 2));

    // Reuse the English full-name record to add a family name in the given language.
    // The English family record remains available and sorts in the opposite order.
    let record = (records_start..records_end)
        .step_by(12)
        .find(|&record| u16_at(&bytes, record) == 3 && u16_at(&bytes, record + 4) == 0x0409 && u16_at(&bytes, record + 6) == 4)
        .expect("bundled font has a Windows English full name");
    assert!(label.len() <= usize::from(u16_at(&bytes, record + 8)));
    let label_start = strings + usize::from(u16_at(&bytes, record + 10));
    bytes[label_start..label_start + label.len()].copy_from_slice(label);
    bytes[record + 2..record + 4].copy_from_slice(&encoding.to_be_bytes());
    bytes[record + 4..record + 6].copy_from_slice(&language.to_be_bytes());
    bytes[record + 6..record + 8].copy_from_slice(&1u16.to_be_bytes());
    bytes[record + 8..record + 10].copy_from_slice(&(label.len() as u16).to_be_bytes());

    let (records, remainder) = bytes[records_start..records_end].as_chunks_mut::<12>();
    assert!(remainder.is_empty());
    records.sort_by_key(|record| <[u8; 8]>::try_from(&record[..8]).unwrap());
    bytes
}

#[test]
fn font_name_preference_keeps_family_order_search_and_recents() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    for bytes in [photocraft_text::fonts::INTER_REGULAR.clone(), localized_jetbrains_mono()] {
        catalog.add_bytes(bytes, Source::Bundled, &Limits::default()).unwrap();
    }
    catalog.rescan();

    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.recent_fonts = vec!["JetBrains Mono".to_owned(), "Inter".to_owned()];
    let families = FamilyInfos::of(&catalog);
    let filters = FontFilters::default();

    for (english, label) in [(true, "JetBrains Mono"), (false, LOCALIZED_NAME)] {
        app.run("prefs.set", json!({"path": "type.showFontNamesInEnglish", "value": english})).unwrap();
        let font_state = super::font_state(&app);
        let rows = |query| family_rows(&catalog, &families, query, Some(&font_state.settings), &filters, &[], "ja");
        let unfiltered = rows("");
        // The Japanese-named family also heads the Japanese interface's language group (#15305); the full list is below it.
        let (recent, all): (Vec<_>, Vec<_>) = unfiltered.iter().filter(|row| !row.language_group).partition(|row| row.recent);
        assert_eq!(all.iter().map(|row| row.family.as_str()).collect::<Vec<_>>(), ["Inter", "JetBrains Mono"],);
        assert_eq!(recent.iter().map(|row| row.family.as_str()).collect::<Vec<_>>(), ["JetBrains Mono", "Inter"],);
        assert_eq!(all[1].shown, label);

        for query in ["JetBrains", LOCALIZED_NAME] {
            let matched = rows(query);
            assert_eq!(matched.len(), 1, "query {query:?}");
            assert_eq!(matched[0].family, "JetBrains Mono");
            assert_eq!(matched[0].shown, label);
            assert!(!matched[0].recent);
        }
    }
}

/// #10321: with the preferences as installed, the font menus list a font by the family name it gives in the interface
/// language (a Korean font in a Korean interface), and by its English family name in an English interface.
#[test]
fn default_preferences_list_a_font_by_its_name_in_the_interface_language() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    for bytes in [photocraft_text::fonts::INTER_REGULAR.clone(), localized_jetbrains_mono_in(0x0412, KOREAN_NAME)] {
        catalog.add_bytes(bytes, Source::Bundled, &Limits::default()).unwrap();
    }
    catalog.rescan();

    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.recent_fonts.clear();
    let font_state = super::font_state(&app);
    let families = FamilyInfos::of(&catalog);
    let filters = FontFilters::default();
    let shown = |language: &str, query: &str| -> Vec<String> {
        family_rows(&catalog, &families, query, Some(&font_state.settings), &filters, &[], language)
            .into_iter()
            .filter(|row| row.family == "JetBrains Mono" && !row.language_group)
            .map(|row| row.shown)
            .collect()
    };
    for korean in ["ko", "ko-KR"] {
        assert_eq!(shown(korean, ""), [KOREAN_NAME], "{korean}");
        assert_eq!(shown(korean, KOREAN_NAME), [KOREAN_NAME], "{korean}: the Korean name finds it");
    }
    assert_eq!(shown("en", ""), ["JetBrains Mono"]);
}

/// The Chinese family name of a font that stores it only in a Windows record in the PRC encoding (GBK, as 16-bit
/// codes), as Chinese fonts of the GBK era do. #13425: such a font was listed and found only by its English name.
const GBK_NAME: &str = "测试宋体";
/// [`GBK_NAME`] in GBK: one 16-bit code per character.
const GBK_CODES: [u16; 4] = [0xB2E2, 0xCAD4, 0xCBCE, 0xCCE5];

#[test]
fn a_family_named_in_chinese_only_in_gbk_is_shown_and_found_by_that_name() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let record: Vec<u8> = GBK_CODES.into_iter().flat_map(u16::to_be_bytes).collect();
    // Windows platform, PRC encoding (3), Chinese (PRC) language (0x0804).
    let font = jetbrains_mono_with_family_record(3, 0x0804, &record);
    for bytes in [photocraft_text::fonts::INTER_REGULAR.clone(), font] {
        catalog.add_bytes(bytes, Source::Bundled, &Limits::default()).unwrap();
    }
    catalog.rescan();

    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let families = FamilyInfos::of(&catalog);
    let filters = FontFilters::default();

    // With English names off, a Chinese interface shows the Chinese name; with them on, the English one. Either way
    // the Chinese name finds the family, and the document keeps the English family.
    for (english, label) in [(false, GBK_NAME), (true, "JetBrains Mono")] {
        app.run("prefs.set", json!({"path": "type.showFontNamesInEnglish", "value": english})).unwrap();
        let font_state = super::font_state(&app);
        let rows = |query| family_rows(&catalog, &families, query, Some(&font_state.settings), &filters, &[], "zh-CN");
        let listed = rows("");
        let row = listed.iter().find(|row| row.family == "JetBrains Mono").expect("the family is listed");
        assert_eq!(row.shown, label, "English names {english}");

        let matched = rows(GBK_NAME);
        assert_eq!(matched.iter().map(|row| row.family.as_str()).collect::<Vec<_>>(), ["JetBrains Mono"], "English names {english}");
        assert_eq!(matched[0].shown, label, "English names {english}");
    }
}

/// #15305: the font menus list the families that cover the interface language's script as a group right under the
/// recent fonts, above families that sort before them by name, and still list every family below the group. An
/// interface in a language written in Latin lists as before.
#[test]
fn the_interface_languages_fonts_list_first_under_the_recents() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    for bytes in [photocraft_text::fonts::INTER_REGULAR.clone(), localized_jetbrains_mono()] {
        catalog.add_bytes(bytes, Source::Bundled, &Limits::default()).unwrap();
    }
    catalog.rescan();

    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.recent_fonts = vec!["Inter".to_owned()];
    let font_state = super::font_state(&app);
    let families = FamilyInfos::of(&catalog);
    let filters = FontFilters::default();
    let rows = |language| family_rows(&catalog, &families, "", Some(&font_state.settings), &filters, &[], language);
    let names = |rows: &[craft::font_manager::picker::FamilyRow], pick: &dyn Fn(&craft::font_manager::picker::FamilyRow) -> bool| {
        rows.iter().filter(|row| pick(row)).map(|row| row.family.clone()).collect::<Vec<_>>()
    };

    let japanese = rows("ja");
    assert!(japanese[0].recent && japanese[0].family == "Inter", "the recents stay first: {japanese:?}");
    assert!(japanese[1].language_group && japanese[1].family == "JetBrains Mono", "the Japanese family follows the recents: {japanese:?}");
    assert_eq!(names(&japanese, &|row| row.language_group), ["JetBrains Mono"], "only the Japanese family is in the group");
    let english = rows("en");
    assert!(english.iter().all(|row| !row.language_group), "an English interface has no group: {english:?}");
    let mut ungrouped = font_state.settings.clone();
    ungrouped.language_fonts_first = false;
    let before = family_rows(&catalog, &families, "", Some(&ungrouped), &filters, &[], "ja");
    let below = |rows: &[_]| names(rows, &|row| !row.recent && !row.language_group);
    assert_eq!(below(&japanese), below(&before), "every family lists below the group, in its usual order");
}
