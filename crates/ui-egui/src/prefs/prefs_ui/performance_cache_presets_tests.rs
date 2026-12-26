//! #25958: Preferences › Performance › Cache Tile Size is a dropdown of the reference application's four entries, and
//! the three Optimize buttons set Cache Levels and Cache Tile Size together. A tile size saved in pixels by earlier
//! versions selects the nearest entry.
use craft::ui::patterns::preferences::{PreferencesModel, RowKind, SettingsDocument};
use craft::ui::runtime::frame::take_output;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::prefs::{self, CacheTileSize};
use serde_json::json;

use super::{PrefPages, rules};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Preferences open on the Performance page, with History States at an invented 37 so the buttons can be seen to
/// leave it alone.
fn harness() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en", "performance.historyStates": 37, "performance.cacheLevels": 3}})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "performance");
        app
    });
    h.run_steps(5);
    h
}

fn press(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::Button, label).scroll_to_me();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(4);
}

fn performance(h: &H) -> prefs::Performance {
    h.state().session.prefs().performance.clone()
}

#[test]
fn cache_tile_size_is_a_dropdown_of_four_entries_read_at_next_launch() {
    let ctx = egui::Context::default();
    let doc = SettingsDocument::new(PrefPages::of(&prefs::Preferences::default())).expect("the pages serialize").rules(rules(&ctx));
    let pages = PreferencesModel::pages(&doc);
    let row = pages
        .iter()
        .flat_map(|page| page.groups.iter().flat_map(|group| group.rows.iter()))
        .find(|row| row.key == "performance.cacheTileSize")
        .expect("the Cache Tile Size row");
    let RowKind::Choice { value, options, .. } = &row.kind else { panic!("a dropdown, not {:?}", row.kind) };
    assert_eq!(value.to_string(), "1028K", "1028K on a new install");
    let labels: Vec<String> = options.iter().filter_map(|option| option.value().map(|_| option.label().as_str().to_owned())).collect();
    assert_eq!(labels, ["128K", "132K", "1024K", "1028K"]);
    assert!(row.help.is_some_and(|help| help.contains("next launch")), "the page says it applies at next launch: {:?}", row.help);
}

#[test]
fn each_optimize_button_sets_cache_levels_and_tile_size_and_nothing_else() {
    let mut h = harness();
    for (button, levels, tile) in
        [("Web / UI Design", 2, CacheTileSize::K132), ("Huge Pixel Dimensions", 6, CacheTileSize::K1028), ("Default / Photos", 4, CacheTileSize::K1028)]
    {
        if button == "Default / Photos" {
            // Start from a small tile, so this button is seen to change it.
            press(&mut h, "Web / UI Design");
        }
        press(&mut h, button);
        crate::prefs_ui::apply_window(h.state_mut()).unwrap();
        h.run_steps(3);
        let now = performance(&h);
        assert_eq!((now.cache_levels, now.cache_tile_size), (levels, tile), "{button}");
        assert_eq!(now.history_states, 37, "{button} leaves History States alone");
    }
}

/// The buttons change two rows away from the focus, so a screen reader has to be told, but only of a real change.
#[test]
fn a_button_announces_the_change_once() {
    let mut h = harness();
    let first = announced_by_web_button(&mut h);
    assert!(first.iter().any(|text| text.contains("Cache Levels") && text.contains("Cache Tile Size")), "{first:?}");
    let again = announced_by_web_button(&mut h);
    assert!(!again.iter().any(|text| text.contains("Cache Levels")), "a second press changes nothing: {again:?}");
}

fn announced_by_web_button(h: &mut H) -> Vec<String> {
    h.get_by_role_and_label(Role::Button, "Web / UI Design").scroll_to_me();
    h.run_steps(3);
    let _ = take_output(&h.ctx);
    h.get_by_role_and_label(Role::Button, "Web / UI Design").click();
    let mut said = Vec::new();
    for _ in 0..4 {
        h.step();
        said.extend(take_output(&h.ctx).announcements);
    }
    said
}

#[test]
fn cancel_undoes_a_button() {
    let mut h = harness();
    let before = performance(&h);
    press(&mut h, "Web / UI Design");
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    assert_eq!(performance(&h), before, "Cancel keeps the saved settings");
}

#[test]
fn small_entries_draw_smaller_tiles_and_the_default_draws_as_before() {
    let small = [CacheTileSize::K128, CacheTileSize::K132].map(CacheTileSize::tile_side);
    let large = [CacheTileSize::K1024, CacheTileSize::K1028].map(CacheTileSize::tile_side);
    assert!(small.iter().all(|s| large.iter().all(|l| s < l)), "{small:?} are smaller than {large:?}");
    let before: prefs::Performance = serde_json::from_value(json!({})).unwrap();
    assert_eq!(before.cache_tile_size.tile_side(), 8192, "a new install keeps the tile earlier versions drew with");
}

#[test]
fn a_tile_size_saved_in_pixels_selects_the_nearest_entry() {
    let load = |pixels: serde_json::Value| -> CacheTileSize {
        serde_json::from_value::<prefs::Performance>(json!({"cacheTileSize": pixels})).unwrap().cache_tile_size
    };
    let small = load(json!(3000));
    let large = load(json!(12000));
    assert!(small.tile_side() < large.tile_side(), "a small saved tile picks a small entry: {small:?}, {large:?}");
    assert_eq!(load(json!(8192)), CacheTileSize::default(), "the old default picks the default entry");
    assert_eq!(load(json!("132K")), CacheTileSize::K132, "an entry's name loads as itself");
}

/// Clients that wrote pixels with `prefs.set` before the entries keep working; other values are still refused.
#[test]
fn prefs_set_takes_a_tile_side_in_pixels_as_the_nearest_entry() {
    let mut app = PhotocraftApp::with_context(egui::Context::default(), photocraft_engine::Session::new(), Default::default());
    let mut set = |value: serde_json::Value| {
        let done = app.run("prefs.set", json!({"path": "performance.cacheTileSize", "value": value}));
        if let Err(why) = &done {
            assert!(why.contains("132K") && why.contains("pixels"), "the refusal names both forms: {why}");
        }
        (done.is_ok(), app.session.prefs().performance.cache_tile_size)
    };
    assert_eq!(set(json!(3000)), (true, CacheTileSize::nearest(3000)));
    assert_ne!(CacheTileSize::nearest(3000), CacheTileSize::default(), "the write above changed the setting");
    assert_eq!(set(json!(8192)), (true, CacheTileSize::default()));
    assert_eq!(set(json!("132K")), (true, CacheTileSize::K132));
    for refused in [json!(1), json!(3000.5), json!(20000), json!("64K"), json!(true)] {
        assert_eq!(set(refused.clone()), (false, CacheTileSize::K132), "{refused}");
    }
}

/// A write of the whole section follows the same rules as a write of the one value.
#[test]
fn a_section_write_checks_the_tile_size_too() {
    let mut saved = prefs::Preferences::default();
    for refused in [json!(100), json!(1000.5)] {
        assert!(saved.set("performance", json!({"cacheTileSize": refused})).is_err(), "{refused}");
    }
    assert_eq!(saved.performance, prefs::Performance::default(), "a refused write changes nothing");
    saved.set("performance", json!({"cacheTileSize": 3000})).unwrap();
    assert_eq!(saved.performance.cache_tile_size, CacheTileSize::nearest(3000));
}
