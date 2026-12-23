//! #25986: Preferences › Transparency & Gamut › Grid Colors lists Custom…, a separator,
//! Light / Medium / Dark, a separator, and Red / Orange / Green / Blue / Purple, each with
//! a checker icon in its two colours, without changing the stored preference values.

use egui::accesskit::Role;
use egui::{Color32, Rect, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable, by};
use photocraft_engine::prefs::{CheckerColors, TransparencyAndGamut};
use serde_json::json;

use crate::PhotocraftApp;
use crate::prefs_ui::{apply_window, open_preferences};

type H = Harness<'static, Box<PhotocraftApp>>;

const GRID_COLORS: &str = "Grid Colors";

fn window(setup: impl FnOnce(&mut PhotocraftApp) + 'static) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1200.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
        setup(&mut app);
        open_preferences(&mut app, "transparencyAndGamut");
        app
    });
    h.run_steps(5);
    h
}

fn combo<'a>(h: &'a H) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::ComboBox)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':').eq_ignore_ascii_case(GRID_COLORS)))
        .unwrap_or_else(|| {
            let labels: Vec<String> = h.query_all_by_role(Role::ComboBox).filter_map(|n| n.accesskit_node().label().map(|s| s.to_string())).collect();
            panic!("missing {GRID_COLORS} dropdown; found {labels:?}")
        })
}

fn open_list(h: &mut H) {
    combo(h).click();
    h.run_steps(4);
}

/// The open list's options by name, with `―` where a separator sits, top to bottom.
fn list_order(h: &H) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = h
        .query_all(by().predicate(|n| n.role() == Role::ListBoxOption || (n.role() == Role::ListItem && n.is_hidden())))
        .map(|n| {
            let label = if n.accesskit_node().role() == Role::ListBoxOption { n.accesskit_node().label().unwrap_or_default() } else { "―".into() };
            (n.rect().center().y, label)
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, label)| label).collect()
}

/// Filled rectangle shapes painted in the last frame, flattened out of nested shapes.
fn filled_rects(h: &H) -> Vec<(Rect, Color32)> {
    fn walk(shape: &Shape, out: &mut Vec<(Rect, Color32)>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            Shape::Rect(rect) if rect.fill != Color32::TRANSPARENT => out.push((rect.rect, rect.fill)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in &h.output().shapes {
        walk(&clipped.shape, &mut out);
    }
    out
}

#[test]
fn entries_follow_reference_order_with_two_separators_and_custom_ellipsis() {
    let mut h = window(|_| {});
    assert_eq!(combo(&h).accesskit_node().value().as_deref(), Some("Light"));
    open_list(&mut h);
    let expected = ["Custom…", "―", "Light", "Medium", "Dark", "―", "Red", "Orange", "Green", "Blue", "Purple"];
    assert_eq!(list_order(&h), expected);
    // The current entry (Light) is marked selected in the open listbox.
    let light = h.get_by_role_and_label(Role::ListBoxOption, "Light");
    assert_eq!(light.accesskit_node().is_selected(), Some(true), "current entry is checked");
}

#[test]
fn each_entry_paints_a_checker_icon_in_its_colours_and_custom_uses_custom_colours() {
    let custom_light = "#123456";
    let custom_dark = "#abcdef";
    let mut h = window(move |app| {
        app.run("prefs.set", json!({"values": {"transparencyAndGamut.customLight": custom_light, "transparencyAndGamut.customDark": custom_dark}})).unwrap();
    });
    open_list(&mut h);
    let rects = filled_rects(&h);
    let cases = [
        ("Custom…", CheckerColors::Custom),
        ("Light", CheckerColors::Light),
        ("Medium", CheckerColors::Medium),
        ("Dark", CheckerColors::Dark),
        ("Red", CheckerColors::Red),
        ("Orange", CheckerColors::Orange),
        ("Green", CheckerColors::Green),
        ("Blue", CheckerColors::Blue),
        ("Purple", CheckerColors::Purple),
    ];
    for (label, choice) in cases {
        let row = h.get_by_role_and_label(Role::ListBoxOption, label).rect();
        let [light, dark] =
            TransparencyAndGamut { grid_colors: choice, custom_light: custom_light.into(), custom_dark: custom_dark.into(), ..Default::default() }.colors();
        let want_light = Color32::from_rgb(light[0], light[1], light[2]);
        let want_dark = Color32::from_rgb(dark[0], dark[1], dark[2]);
        let in_row: Vec<Color32> = rects.iter().filter(|(r, _)| row.contains_rect(*r)).map(|(_, c)| *c).collect();
        assert!(in_row.contains(&want_light), "{label} icon should paint light colour {want_light:?}; painted {in_row:?}");
        assert!(in_row.contains(&want_dark), "{label} icon should paint dark colour {want_dark:?}; painted {in_row:?}");
    }
}

#[test]
fn custom_icon_keeps_default_custom_colours_before_any_custom_colours_are_set() {
    let mut h = window(|_| {});
    open_list(&mut h);
    let rects = filled_rects(&h);
    let row = h.get_by_role_and_label(Role::ListBoxOption, "Custom…").rect();
    let [light, dark] = TransparencyAndGamut { grid_colors: CheckerColors::Custom, ..Default::default() }.colors();
    let in_row: Vec<Color32> = rects.iter().filter(|(r, _)| row.contains_rect(*r)).map(|(_, c)| *c).collect();
    assert!(in_row.contains(&Color32::from_rgb(light[0], light[1], light[2])));
    assert!(in_row.contains(&Color32::from_rgb(dark[0], dark[1], dark[2])));
}

#[test]
fn picking_entries_stores_the_unchanged_pref_values() {
    let mut h = window(|_| {});
    for (label, expected, stored) in [
        ("Custom…", CheckerColors::Custom, "custom"),
        ("Purple", CheckerColors::Purple, "purple"),
        ("Dark", CheckerColors::Dark, "dark"),
        ("Light", CheckerColors::Light, "light"),
    ] {
        open_list(&mut h);
        h.get_by_role_and_label(Role::ListBoxOption, label).click();
        h.run_steps(4);
        if expected == CheckerColors::Custom {
            // Custom… chooses two colors before it changes the setting.
            for _ in 0..2 {
                assert!(crate::color_picker_ui::window_picker_open(h.state(), crate::color_picker_ui::PickWindow::Preferences));
                h.key_press(egui::Key::Enter);
                h.run_steps(4);
            }
        }
        apply_window(h.state_mut()).unwrap();
        h.run_steps(3);
        let prefs = h.state().session.prefs();
        assert_eq!(prefs.transparency_and_gamut.grid_colors, expected, "picked {label}");
        assert_eq!(prefs.to_json()["transparencyAndGamut"]["gridColors"], json!(stored));
    }
}

#[path = "transparency_custom_grid_tests.rs"]
mod transparency_custom_grid_tests;
