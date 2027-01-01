//! The Adjustments panel's tiles follow Layer › New Adjustment Layer, in its order and its groups, and a tile makes the
//! layer it names (#27414).

use egui::accesskit::Role;
use egui::{Key, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type Panel = Harness<'static, Box<PhotocraftApp>>;

/// The Adjustments panel `width` wide over a new RGB document.
fn panel(width: f32) -> Panel {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(width, 900.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            app.frame += 1;
            crate::i18n::with_language(crate::i18n::Lang::EN, || {
                (crate::panels::registry::entry("adjustments").expect("the Adjustments panel").body)(app, ui);
            });
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// The names of the menu's entries, without their ellipsis, group by group.
fn menu_groups(app: &PhotocraftApp) -> Vec<Vec<String>> {
    let rows: Vec<_> = crate::menus::menu_rows(app).into_iter().filter(|row| row.path == ["Layer", "New Adjustment Layer"]).collect();
    rows.split(|row| row.label == "---").map(|group| group.iter().map(|row| row.label.trim_end_matches('…').to_owned()).collect()).collect()
}

/// The panel's tiles: each one's accessible name and where it stands.
fn tiles(h: &Panel) -> Vec<(String, Rect)> {
    h.get_all_by_role(Role::Button).map(|tile| (tile.accesskit_node().label().unwrap_or_default(), tile.rect())).collect()
}

fn active_name(h: &Panel) -> String {
    let state = h.state().session.active().unwrap();
    state.doc.layer(state.active_layer.unwrap()).unwrap().name.clone()
}

#[test]
fn the_tiles_stand_in_the_menus_order_and_groups() {
    for width in [200.0, 320.0, 488.0] {
        let h = panel(width);
        let groups = menu_groups(h.state());
        assert!(groups.len() > 1, "the menu has groups: {groups:?}");
        let tiles = tiles(&h);
        assert_eq!(tiles.iter().map(|(name, _)| name).collect::<Vec<_>>(), groups.iter().flatten().collect::<Vec<_>>(), "{width}");
        let mut rest = tiles.as_slice();
        let mut above = f32::NEG_INFINITY;
        for group in &groups {
            let (own, after) = rest.split_at(group.len());
            assert!(own.iter().all(|(_, at)| at.top() > above), "{width}: {group:?} starts below the group before it");
            above = own.iter().map(|(_, at)| at.bottom()).fold(above, f32::max);
            rest = after;
        }
    }
}

#[test]
fn each_tile_makes_the_layer_it_names() {
    let mut h = panel(320.0);
    for name in menu_groups(h.state()).into_iter().flatten() {
        h.get_by_role_and_label(Role::Button, &name).click();
        h.run_steps(4);
        assert_eq!(active_name(&h), format!("{name} 1"));
    }
}

#[test]
fn the_keys_reach_a_tile_and_pick_it() {
    let mut h = panel(320.0);
    for key in [Key::Tab, Key::ArrowRight, Key::ArrowRight, Key::Enter] {
        h.key_press(key);
        h.run_steps(4);
    }
    let third = tiles(&h)[2].0.clone();
    assert_eq!(active_name(&h), format!("{third} 1"));
}
