//! View › Compare with Original (#28255): the contextual task bar's form while the comparison is on.

use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::canvas::compare_split::{COMMAND, on, report};
use crate::{PhotocraftApp, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The two View dropdowns: the options bar's and the task bar's.
const DROPDOWNS: [&str; 2] = ["View", "Compare"];

/// A document with the Brush as the tool, whose pixel layer shows the image bar.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        app.ui.tool = Tool::Brush;
        app
    });
    h.run_steps(8);
    h
}

fn invoke(h: &mut H, id: &str, params: Value) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, params).unwrap();
    h.run_steps(6);
}

fn compared() -> H {
    let mut h = harness();
    invoke(&mut h, COMMAND, json!({}));
    h
}

fn has(h: &H, role: Role, label: &str) -> bool {
    h.query_by_role_and_label(role, label).is_some()
}

fn click(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(6);
}

fn press(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(6);
}

/// What the dropdown `name` shows.
fn value(h: &H, name: &str) -> Option<String> {
    h.get_by_role_and_label(Role::ComboBox, name).accesskit_node().value()
}

fn bar_visible(h: &H) -> bool {
    crate::control::inspect(h.state(), &h.ctx)["taskBar"]["visible"].as_bool().unwrap()
}

#[test]
fn the_comparison_has_the_only_bar_and_done_ends_it() {
    let mut h = harness();
    let other = "Remove background";
    assert!(has(&h, Role::Button, other) && !has(&h, Role::Button, "Done"), "the image bar before");
    invoke(&mut h, COMMAND, json!({}));
    assert!(!has(&h, Role::Button, other) && bar_visible(&h));
    let left = |role, label| h.get_by_role_and_label(role, label).rect().left();
    let lefts = [left(Role::ComboBox, "Compare"), left(Role::Button, "More options"), left(Role::Button, "Done")];
    assert!(lefts[0] < lefts[1] && lefts[1] < lefts[2], "the order: {lefts:?}");
    let dropdown = h.get_by_role_and_label(Role::ComboBox, "Compare").rect();
    let labelled = h.query_all_by_label("Compare").any(|node| node.rect().right() <= dropdown.left() + 1.0);
    assert!(labelled, "the label stands before the dropdown");

    click(&mut h, Role::Button, "Done");
    assert_eq!((on(h.state()), h.state().ui.tool), (false, Tool::Brush));
    assert!(has(&h, Role::Button, other) && !has(&h, Role::ComboBox, "Compare"), "the image bar is back");
}

#[test]
fn the_two_dropdowns_follow_each_other_and_tick_the_current_view() {
    let mut h = compared();
    let picks = [("Compare", "Split Top/Bottom", "topBottom"), ("View", "Original Only", "single"), ("Compare", "Split Left/Right", "leftRight")];
    for (name, label, view) in picks {
        click(&mut h, Role::ComboBox, name);
        click(&mut h, Role::ListBoxOption, label);
        assert_eq!((on(h.state()), &report(h.state())["view"]), (true, &json!(view)));
        for name in DROPDOWNS {
            assert_eq!(value(&h, name).as_deref(), Some(label), "{name}");
            click(&mut h, Role::ComboBox, name);
            for option in h.query_all_by_role(Role::ListBoxOption) {
                let node = option.accesskit_node();
                assert_eq!(node.is_selected(), Some(node.label().as_deref() == Some(label)), "{name}: {:?}", node.label());
            }
            press(&mut h, Key::Escape);
        }
    }
}

#[test]
fn the_more_menu_hides_the_bar_and_shows_properties_without_ending_the_comparison() {
    let mut h = compared();
    click(&mut h, Role::Button, "More options");
    let mut rows: Vec<(f32, String)> = [Role::MenuItem, Role::MenuItemCheckBox]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role))
        .filter_map(|node| Some((node.rect().top(), node.accesskit_node().label()?)))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let rows: Vec<String> = rows.into_iter().map(|(_, label)| label).collect();
    let ours = ["More Properties", "Hide bar", "Reset bar position", "Pin bar position"];
    assert!(rows.windows(ours.len()).any(|part| part == ours), "{rows:?}");

    press(&mut h, Key::Escape);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(4);
    click(&mut h, Role::Button, "More options");
    click(&mut h, Role::MenuItem, "More Properties");
    assert!(crate::panel_docking::is_front(h.state(), "properties") && on(h.state()));

    click(&mut h, Role::Button, "More options");
    click(&mut h, Role::MenuItemCheckBox, "Hide bar");
    assert!(on(h.state()) && !has(&h, Role::ComboBox, "Compare") && !bar_visible(&h));
    invoke(&mut h, COMMAND, json!({"on": false}));
    assert!(!bar_visible(&h), "hidden outside the comparison too");
    invoke(&mut h, "window.panel.contextualTaskBar", json!({}));
    invoke(&mut h, COMMAND, json!({"on": true}));
    assert!(has(&h, Role::ComboBox, "Compare") && bar_visible(&h), "the Window menu's entry shows it again");
}

#[test]
fn the_bars_controls_work_from_the_keyboard() {
    let mut h = compared();
    let focus = |h: &mut H, role, label: &str| {
        h.get_by_role_and_label(role, label).focus();
        h.run_steps(4);
        assert!(h.get_by_role_and_label(role, label).is_focused(), "{label}");
    };
    for name in DROPDOWNS {
        focus(&mut h, Role::ComboBox, name);
        press(&mut h, Key::Escape);
        assert!(on(h.state()) && !h.get_by_role_and_label(Role::ComboBox, name).is_focused(), "{name}: the first Escape only leaves it");
    }
    focus(&mut h, Role::Button, "More options");
    press(&mut h, Key::Enter);
    assert!(on(h.state()) && has(&h, Role::MenuItemCheckBox, "Hide bar"), "Enter opens the menu");
    press(&mut h, Key::Escape);
    focus(&mut h, Role::Button, "Done");
    press(&mut h, Key::Enter);
    assert!(!on(h.state()));
}
