//! #11398: Edit › Preferences says "Plugins…" and "RAW Defaults…" and has the reference
//! application's two separators (after the first entry and before Camera Raw…).

use crate::menu_catalog::CATALOG;

/// The submenu's rows, top to bottom: (label or "---", command id).
fn rows() -> Vec<(&'static str, &'static str)> {
    CATALOG.iter().filter(|e| e.0 == ["Edit", "Preferences"]).map(|e| (e.1, e.3)).collect()
}

#[test]
fn preferences_submenu_reads_in_the_reference_order_with_two_separators() {
    let labels: Vec<&str> = rows().into_iter().map(|r| r.0).collect();
    // Row 1 ("Settings…") is #8239's: whatever it says, it is first and followed by a separator.
    assert_eq!(
        &labels[1..],
        [
            "---",
            "AI Integrations…",
            "Interface…",
            "Workspace…",
            "Notifications…",
            "Tools…",
            "History & Content Credentials…",
            "File Handling…",
            "Export…",
            "Performance…",
            "Scratch Disks…",
            "Cursors…",
            "Transparency & Gamut…",
            "Units & Rulers…",
            "Guides, Grid & Slices…",
            "Plugins…",
            "Type…",
            "Enhanced Controls…",
            "---",
            "RAW Defaults…",
        ]
    );
}

#[test]
fn preferences_submenu_ids_are_unchanged() {
    let ids: Vec<&str> = rows().into_iter().map(|r| r.1).collect();
    assert_eq!(
        ids,
        [
            "edit.preferences.general",
            "---",
            "edit.preferences.integrations",
            "edit.preferences.interface",
            "edit.preferences.workspace",
            "edit.preferences.notifications",
            "edit.preferences.tools",
            "edit.preferences.historyLog",
            "edit.preferences.fileHandling",
            "edit.preferences.export",
            "edit.preferences.performance",
            "edit.preferences.scratchDisks",
            "edit.preferences.cursors",
            "edit.preferences.transparencyAndGamut",
            "edit.preferences.unitsAndRulers",
            "edit.preferences.guidesGridAndSlices",
            "edit.preferences.plugIns",
            "edit.preferences.type",
            "edit.preferences.enhancedControls",
            "---",
            "edit.preferences.rawDefaults",
        ]
    );
}

#[test]
fn engine_labels_match_the_catalogue_for_the_renamed_rows() {
    for id in ["edit.preferences.plugIns", "edit.preferences.rawDefaults"] {
        let catalogue = CATALOG.iter().find(|e| e.3 == id).unwrap_or_else(|| panic!("{id} missing from the catalogue")).1;
        let engine = photocraft_engine::commands::find(id).unwrap_or_else(|| panic!("{id} missing from the engine")).label;
        assert_eq!(engine, catalogue, "{id}");
    }
    assert_eq!(photocraft_engine::commands::find("edit.preferences.plugIns").unwrap().label, "Plugins…");
    assert_eq!(photocraft_engine::commands::find("edit.preferences.rawDefaults").unwrap().label, "RAW Defaults…");
}

#[test]
fn preferences_dialog_page_names_follow_the_menu() {
    let title = |key: &str| photocraft_engine::prefs::SECTIONS.iter().find(|(k, _)| *k == key).map(|(_, t)| *t);
    assert_eq!(title("plugIns"), Some("Plugins"));
    assert_eq!(title("rawDefaults"), Some("RAW Defaults"));
    assert_eq!(title("integrations"), Some("AI Integrations"));
}

#[test]
fn preferences_sidebar_page_ids_follow_the_menu_order() {
    use crate::prefs::prefs_ui::preference_pages;

    let menu_ids: Vec<_> = rows().into_iter().filter_map(|(_, command)| command.strip_prefix("edit.preferences.")).collect();
    let section_ids: Vec<_> = photocraft_engine::prefs::SECTIONS.iter().map(|(id, _)| *id).collect();
    let pages = preference_pages(crate::i18n::framework_i18n().from_code("en").unwrap());
    let page_ids: Vec<_> = pages.iter().map(|page| page.id.as_str()).collect();
    assert_eq!(section_ids, menu_ids);
    assert_eq!(page_ids, menu_ids);
    assert_eq!((pages[1].id.as_str(), pages[1].title.as_str()), ("integrations", "AI Integrations"));
}

#[test]
fn integrations_page_title_uses_the_menu_label_without_ellipsis() {
    let (label, id) = rows()[2];
    for lang in crate::i18n::Lang::all() {
        let expected = crate::i18n::tr_id(lang, id, label).trim_end_matches('…');
        let framework_lang = crate::i18n::framework_i18n().from_code(lang.code()).unwrap();
        let actual = crate::prefs::prefs_ui::preference_pages(framework_lang).into_iter().find(|page| page.id == "integrations").unwrap().title;
        assert_eq!(actual, expected, "{}", lang.code());
    }
}
