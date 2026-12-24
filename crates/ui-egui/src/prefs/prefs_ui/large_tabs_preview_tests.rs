//! #26017: toggling Preferences › Workspace › Large Tabs resizes document tabs on the next frame
//! (tab bar, arranged panes and floating document windows); Cancel / Escape / Close restores them
//! without saving; OK and Apply commit and save; other Workspace options still wait for Apply/OK.
//! Large Tabs is on by default (#26016), so the tests that tick it start from a saved off.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use craft::settings::testing::MemoryFiles;
use craft::settings::{Location, OpenOptions, SettingsStore};
use egui::accesskit::Role;
use egui::{Key, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const DIR: &str = "/memory/photocraft-large-tabs-preview";

fn config_path() -> PathBuf {
    PathBuf::from(DIR).join("config.toml")
}

fn services_on(files: &Arc<MemoryFiles>) -> crate::Services {
    let options = OpenOptions::new(Location::Dir(DIR.into())).debounce(Duration::ZERO).files(files.clone());
    crate::Services { settings: Some(SettingsStore::<prefs::SavedPrefs>::open_with(options)), ..Default::default() }
}

fn stored(files: &MemoryFiles) -> Value {
    files.text(&config_path()).map_or(Value::Null, |text| toml::from_str::<Value>(&text).unwrap())
}

fn harness_with_docs(files: &Arc<MemoryFiles>, names: &[&str]) -> Harness<'static, Box<PhotocraftApp>> {
    let files = files.clone();
    let names: Vec<String> = names.iter().map(|s| (*s).to_owned()).collect();
    let mut h = Harness::builder().with_size(vec2(1280.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services_on(&files));
        app.background_jobs = false;
        app.run("prefs.set", json!({"path": "workspace.largeTabs", "value": false})).unwrap();
        for name in &names {
            app.run("file.new", json!({"width": 320, "height": 240, "name": name})).unwrap();
        }
        app
    });
    h.run_steps(4);
    h
}

fn doc_tab_rect(h: &Harness<'_, Box<PhotocraftApp>>, name: &str) -> Rect {
    h.query_all_by_role(Role::Tab)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.contains(name)))
        .unwrap_or_else(|| {
            let tabs: Vec<_> = h.query_all_by_role(Role::Tab).filter_map(|n| n.accesskit_node().label()).collect();
            panic!("document tab containing {name:?} not found; tabs={tabs:?}")
        })
        .rect()
}

fn click_checkbox(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) {
    h.query_all_by_role(Role::CheckBox)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.eq_ignore_ascii_case(label)))
        .unwrap_or_else(|| panic!("checkbox {label:?} not found"))
        .click();
}

fn click_close_button(h: &Harness<'_, Box<PhotocraftApp>>) {
    // The Preferences dialog's title-bar close button sits above the "Pages" list.
    let pages_top = h.get_by_label("Pages").rect().top();
    h.query_all_by_role(Role::Button)
        .find(|n| n.accesskit_node().label().as_deref() == Some("Close") && n.rect().bottom() <= pages_top + 4.0)
        .expect("Preferences close button not found")
        .click();
}

#[test]
fn large_tabs_previews_on_next_frame_and_cancel_paths_restore_without_saving() {
    #[derive(Clone, Copy, Debug)]
    enum CancelWay {
        Button,
        Escape,
        Close,
    }
    for way in [CancelWay::Button, CancelWay::Escape, CancelWay::Close] {
        let store = Arc::new(MemoryFiles::new());
        let mut h = harness_with_docs(&store, &["DocA"]);
        let small_h = doc_tab_rect(&h, "DocA").height();
        let saved_before = store.text(&config_path());

        super::open_preferences(h.state_mut(), "workspace");
        h.run_steps(3);
        assert_eq!(doc_tab_rect(&h, "DocA").height(), small_h, "opening Preferences keeps the saved small height");

        // Ticking Large Tabs must grow the tab row on the next frame without saving.
        click_checkbox(&h, "Large tabs");
        h.step();
        h.step();
        let large_h = doc_tab_rect(&h, "DocA").height();
        assert!(large_h > small_h + 2.0, "{way:?}: Large Tabs did not preview on the next frame (before {small_h}, after {large_h})");
        assert!(!h.state().session.prefs().workspace.large_tabs, "{way:?}: draft preview must not mutate saved prefs");
        assert_eq!(store.text(&config_path()), saved_before, "{way:?}: draft preview must not write settings file");

        // Unticking while still open shrinks the tab row back on the next frame.
        click_checkbox(&h, "Large tabs");
        h.step();
        h.step();
        assert!((doc_tab_rect(&h, "DocA").height() - small_h).abs() <= 0.5, "{way:?}: unticking Large Tabs did not shrink back");

        // Tick again, then cancel via button / Escape / window close button.
        click_checkbox(&h, "Large tabs");
        h.step();
        h.step();
        assert!((doc_tab_rect(&h, "DocA").height() - large_h).abs() <= 0.5);

        match way {
            CancelWay::Button => h.get_by_role_and_label(Role::Button, "Cancel").click(),
            CancelWay::Escape => h.key_press(Key::Escape),
            CancelWay::Close => click_close_button(&h),
        }
        h.run_steps(3);
        assert!(!super::window_open(h.state()), "{way:?}: Preferences did not close");
        assert!((doc_tab_rect(&h, "DocA").height() - small_h).abs() <= 0.5, "{way:?}: cancel did not restore tab row height");
        assert!(!h.state().session.prefs().workspace.large_tabs, "{way:?}: cancel must keep saved large_tabs false");
        assert_eq!(store.text(&config_path()), saved_before, "{way:?}: cancel must not write settings file");
    }
}

#[test]
fn large_tabs_ok_and_apply_commit_while_other_workspace_options_wait() {
    // Apply keeps the preview, commits & saves; another Workspace option still waits for Apply.
    let store = Arc::new(MemoryFiles::new());
    let mut h = harness_with_docs(&store, &["DocApply"]);
    let small_h = doc_tab_rect(&h, "DocApply").height();
    let saved_before = store.text(&config_path());

    super::open_preferences(h.state_mut(), "workspace");
    h.run_steps(3);
    click_checkbox(&h, "Large tabs");
    click_checkbox(&h, "Enable narrow options bar");
    h.step();
    h.step();
    let large_h = doc_tab_rect(&h, "DocApply").height();
    assert!(large_h > small_h + 2.0, "Large Tabs previews before Apply");
    assert!(!h.state().session.prefs().workspace.enable_narrow_options_bar, "other Workspace options wait for Apply");
    assert_eq!(store.text(&config_path()), saved_before, "nothing saved before Apply");

    super::apply_window(h.state_mut()).unwrap();
    h.run_steps(3);
    assert!(super::window_open(h.state()), "Apply keeps Preferences open");
    assert!((doc_tab_rect(&h, "DocApply").height() - large_h).abs() <= 0.5, "tab row stays large after Apply");
    assert!(h.state().session.prefs().workspace.large_tabs, "Apply commits large_tabs");
    assert!(h.state().session.prefs().workspace.enable_narrow_options_bar, "Apply commits Enable Narrow Options Bar");
    assert_eq!(stored(&store)["workspace"]["largeTabs"], json!(true), "Apply saves largeTabs");

    // OK commits and saves when closing.
    let store2 = Arc::new(MemoryFiles::new());
    let mut h2 = harness_with_docs(&store2, &["DocOk"]);
    let small_h2 = doc_tab_rect(&h2, "DocOk").height();
    super::open_preferences(h2.state_mut(), "workspace");
    h2.run_steps(3);
    click_checkbox(&h2, "Large tabs");
    h2.step();
    h2.step();
    let large_h2 = doc_tab_rect(&h2, "DocOk").height();
    assert!(large_h2 > small_h2 + 2.0);
    h2.get_by_role_and_label(Role::Button, "OK").click();
    h2.run_steps(3);
    assert!(!super::window_open(h2.state()), "OK closes Preferences");
    assert!((doc_tab_rect(&h2, "DocOk").height() - large_h2).abs() <= 0.5, "tab row stays large after OK");
    assert!(h2.state().session.prefs().workspace.large_tabs, "OK commits large_tabs");
    assert_eq!(stored(&store2)["workspace"]["largeTabs"], json!(true), "OK saves largeTabs");
}

#[test]
fn large_tabs_previews_live_on_arranged_panes_and_floating_document_windows() {
    // Arranged panes (2-up Vertical).
    let store = Arc::new(MemoryFiles::new());
    let mut h = harness_with_docs(&store, &["PaneA", "PaneB"]);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.twoUpVertical", json!({})).unwrap();
    h.run_steps(4);
    let area = h.state().last_canvas_rect;
    let small_a = doc_tab_rect(&h, "PaneA").height();
    let small_b = doc_tab_rect(&h, "PaneB").height();
    let small_cells = crate::canvas::arranged_cells(h.state(), area).expect("arranged cells");
    let small_canvas_top = small_cells[0].1.top();

    super::open_preferences(h.state_mut(), "workspace");
    h.run_steps(3);
    click_checkbox(&h, "Large tabs");
    h.step();
    h.step();
    let large_a = doc_tab_rect(&h, "PaneA").height();
    let large_b = doc_tab_rect(&h, "PaneB").height();
    let large_cells = crate::canvas::arranged_cells(h.state(), area).expect("arranged cells");
    assert!(large_a > small_a + 2.0, "left arranged pane tab bar did not grow ({small_a} -> {large_a})");
    assert!(large_b > small_b + 2.0, "right arranged pane tab bar did not grow ({small_b} -> {large_b})");
    assert!(large_cells[0].1.top() > small_canvas_top + 2.0, "arranged pane canvas did not move down for large tabs");

    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!((doc_tab_rect(&h, "PaneA").height() - small_a).abs() <= 0.5, "Escape restored left pane tab bar");
    assert!((doc_tab_rect(&h, "PaneB").height() - small_b).abs() <= 0.5, "Escape restored right pane tab bar");

    // Floating document window holding two tabs.
    let store_f = Arc::new(MemoryFiles::new());
    let mut hf = Harness::builder().with_size(vec2(1280.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services_on(&store_f));
        app.background_jobs = false;
        app.run("prefs.set", json!({"path": "workspace.largeTabs", "value": false})).unwrap();
        app.run("file.new", json!({"width": 500, "height": 300, "name": "FloatA"})).unwrap();
        app.sync_views();
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "window.arrange.floatAllInWindows", json!({})).unwrap();
        app.run("file.new", json!({"width": 500, "height": 300, "name": "FloatB"})).unwrap();
        app
    });
    hf.run_steps(6);
    assert_eq!(hf.state().ui.document_windows.floating.len(), 1, "one floating window holds both documents");
    assert_eq!(hf.state().ui.document_windows.floating[0].0.documents.len(), 2, "floating window shows a tab row");
    let small_fa = doc_tab_rect(&hf, "FloatB").height();

    super::open_preferences(hf.state_mut(), "workspace");
    hf.run_steps(3);
    click_checkbox(&hf, "Large tabs");
    hf.step();
    hf.step();
    let large_fa = doc_tab_rect(&hf, "FloatB").height();
    assert!(large_fa > small_fa + 2.0, "floating document window tab row did not grow ({small_fa} -> {large_fa})");

    hf.key_press(Key::Escape);
    hf.run_steps(3);
    assert!((doc_tab_rect(&hf, "FloatB").height() - small_fa).abs() <= 0.5, "Escape restored floating window tab row");
}

#[test]
fn unticking_saved_large_tabs_shrinks_immediately_and_cancel_restores_large() {
    let store = Arc::new(MemoryFiles::new());
    let mut h = harness_with_docs(&store, &["DocSaved"]);
    let small = doc_tab_rect(&h, "DocSaved");
    let small_h = small.height();

    h.state_mut().run("prefs.set", json!({"path": "workspace.largeTabs", "value": true})).unwrap();
    h.run_steps(3);
    let large = doc_tab_rect(&h, "DocSaved");
    let large_h = large.height();
    assert!(large_h > small_h + 2.0, "saved large_tabs starts tall");
    assert!((large.width() - small.width()).abs() <= 0.5, "Large Tabs changes only the height: {small:?} -> {large:?}");

    super::open_preferences(h.state_mut(), "workspace");
    h.run_steps(3);
    click_checkbox(&h, "Large tabs");
    h.step();
    h.step();
    assert!((doc_tab_rect(&h, "DocSaved").height() - small_h).abs() <= 0.5, "unticking Large Tabs shrinks the tab row on the next frame");
    assert!(h.state().session.prefs().workspace.large_tabs, "saved large_tabs stays true before OK/Apply");

    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(3);
    assert!(!super::window_open(h.state()));
    assert!((doc_tab_rect(&h, "DocSaved").height() - large_h).abs() <= 0.5, "Cancel brings large tabs back");
    assert!(h.state().session.prefs().workspace.large_tabs, "Cancel keeps saved large_tabs true");
}
