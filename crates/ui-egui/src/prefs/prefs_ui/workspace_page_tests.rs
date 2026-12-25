//! #26014: Preferences › Workspace shows its checkboxes in an Options group and a More Options group, in the reference
//! application's order and Title Case wording, with Remember Workspace Changes below both; the search finds each
//! setting alone by its old and its new label. Enable Floating Document Window Docking stays hidden until it works,
//! so the page leaves its slot out.
use craft::i18n::Folder;
use craft::i18n::matcher::Matcher;
use craft::ui::patterns::preferences::{PreferencesModel, SettingsDocument, list_pages, row_shown};
use egui::vec2;

use super::dialogs::preference_pages;
use super::fields::{PrefPages, rules};
use super::tests::{app_with_store, prefs_harness};

/// The texts the last frame painted, without a trailing colon, with each one's top edge.
fn painted(h: &egui_kittest::Harness<'static, Box<crate::PhotocraftApp>>) -> Vec<(String, f32)> {
    fn collect(shape: &egui::Shape, out: &mut Vec<(String, f32)>) {
        match shape {
            egui::Shape::Text(text) => out.push((text.galley.text().trim_end_matches(':').to_owned(), text.galley.rect.translate(text.pos.to_vec2()).top())),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().map(|clipped| &clipped.shape).for_each(|shape| collect(shape, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|clipped| collect(&clipped.shape, &mut out));
    out
}

#[test]
fn the_workspace_page_groups_its_rows_under_options_and_more_options() {
    let (_, files) = app_with_store();
    let h = prefs_harness(&files, "workspace", vec2(1280.0, 800.0), |_| {});
    let texts = painted(&h);
    let top = |name: &str| texts.iter().find(|(text, _)| text == name).map(|(_, top)| *top);
    let order = [
        "Options",
        "Auto-Collapse Iconic Panels",
        "Auto-Show Hidden Panels",
        "Open Documents as Tabs",
        "Large Tabs",
        "More Options",
        "Enable Narrow Options Bar",
        "Remember workspace changes",
    ];
    let tops: Vec<(&str, Option<f32>)> = order.iter().map(|name| (*name, top(name))).collect();
    assert!(tops.iter().all(|(_, top)| top.is_some()), "every title and label is painted: {tops:?}");
    let tops: Vec<f32> = tops.into_iter().filter_map(|(_, top)| top).collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "in this order, top to bottom: {order:?} at {tops:?}");
    for old in ["Auto collapse icon panels", "Auto show hidden panels", "Open documents as tabs", "Large tabs", "Enable narrow options bar"] {
        assert!(top(old).is_none(), "the old label {old:?} is gone");
    }
}

#[test]
fn the_search_finds_each_workspace_setting_alone_by_its_old_and_its_new_label() {
    let doc = SettingsDocument::new(PrefPages::default())
        .expect("the default preferences")
        .pages(preference_pages(crate::i18n::framework_i18n().from_code("en").unwrap()))
        .rules(rules(&egui::Context::default()));
    let pages = PreferencesModel::pages(&doc);
    // The Workspace rows a search shows; `None` when it does not list the page.
    let shown = |query: &str| -> Option<Vec<&str>> {
        let matcher = Matcher::new(&Folder::new("en"), query);
        let listed = list_pages(&pages, &matcher).into_iter().find(|listed| pages[listed.index].id == "workspace")?;
        let rows = pages[listed.index].groups.iter().flat_map(|group| &group.rows);
        Some(rows.filter(|row| row_shown(&matcher, &listed, row)).map(|row| row.key).collect())
    };
    for (old, new, key) in [
        ("Auto collapse icon panels", "Auto-Collapse Iconic Panels", "workspace.autoCollapseIconPanels"),
        ("Auto show hidden panels", "Auto-Show Hidden Panels", "workspace.autoShowHiddenPanels"),
        ("Open documents as tabs", "Open Documents as Tabs", "workspace.openDocumentsAsTabs"),
        ("Large tabs", "Large Tabs", "workspace.largeTabs"),
        ("Enable narrow options bar", "Enable Narrow Options Bar", "workspace.enableNarrowOptionsBar"),
        ("Remember workspace changes", "Remember Workspace Changes", "workspace.rememberWorkspaceChanges"),
    ] {
        for query in [old, new] {
            assert_eq!(shown(query), Some(vec![key]), "searching {query:?}");
        }
    }
    // Part of a label narrows the page too.
    assert_eq!(shown("collapse icon"), Some(vec!["workspace.autoCollapseIconPanels"]));
    assert_eq!(shown("window docking"), Some(vec!["workspace.enableFloatingDocumentWindowDocking"]));
}
