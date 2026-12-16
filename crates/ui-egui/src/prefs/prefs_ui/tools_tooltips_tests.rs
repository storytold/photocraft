//! #19008: Tools explanations belong to hovered controls, including the app's custom rows.
//! Standard-row hover requires craft-libs#3936 and a later merged-only pin update.

use super::{TOOLS_TIPS, rules};
use craft::ui::patterns::preferences::setting_label;
use egui::accesskit::Role;
use egui::{Event, Modifiers, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn window() -> H {
    let mut h = Harness::builder().with_size(vec2(1280.0, 900.0)).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        crate::prefs_ui::open_preferences(&mut app, "tools");
        app
    });
    h.run_steps(4);
    assert!(crate::prefs_ui::window_open(h.state()));
    h
}

/// Search is the real window's way of bringing each row into view, independent of page scrolling.
fn find(h: &mut H, label: &str) {
    h.get_by_label("Search settings").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(Event::Text(label.to_owned()));
    h.run_steps(4);
}

fn rect(h: &H, label: &str) -> Rect {
    h.query_all_by_label_contains(label)
        .find(|node| {
            node.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':') == label)
                && !matches!(node.accesskit_node().role(), Role::Label | Role::GenericContainer)
        })
        .unwrap_or_else(|| panic!("no control named {label}"))
        .rect()
}

fn tip_is_shown(h: &H, text: &str) -> bool {
    h.query_all_by_role(Role::Tooltip).any(|node| node.accesskit_node().label().is_some_and(|label| label == text))
}

fn hover_explanation(h: &mut H, search: &str, label: &str, text: &str) {
    find(h, search);
    assert!(!tip_is_shown(h, text), "{label}: nothing shows before hover");
    assert!(h.query_all_by_label(text).next().is_none(), "{label}: the explanation is not a permanent help line");
    let at = rect(h, label).center();
    h.hover_at(at);
    h.run_steps(45);
    assert!(tip_is_shown(h, text), "{label}: the hovered control explains itself");
    h.hover_at(Pos2::new(1250.0, 870.0));
    h.run_steps(45);
    assert!(!tip_is_shown(h, text), "{label}: leaving hides the explanation");
}

#[test]
fn every_rendered_tools_control_has_a_hover_explanation() {
    let mut h = window();
    let rules = rules(&h.ctx);
    let tools = serde_json::to_value(photocraft_engine::prefs::Tools::default()).unwrap();
    for key in tools.as_object().unwrap().keys() {
        let path = format!("tools.{key}");
        if matches!(key.as_str(), "pressureCurve" | "tabletInput") {
            continue;
        }
        let rule = rules.iter().find(|rule| rule.key == path).expect("a rendered Tools rule");
        let label = rule.label.clone().unwrap_or_else(|| setting_label(&path));
        let text = rule.help.as_deref().expect("the Tools row has an explanation");
        hover_explanation(&mut h, &label, &label, text);
    }

    for (key, label) in [
        ("tools.pressureCurve", "Pressure Curve"),
        ("tools.pressureCurve.linear", "Linear"),
        ("tools.pressureCurve.soft", "Soft"),
        ("tools.pressureCurve.hard", "Hard"),
    ] {
        let text = TOOLS_TIPS.iter().find(|(path, _)| *path == key).unwrap().1.english;
        hover_explanation(&mut h, "Pressure Curve", label, text);
    }
    if cfg!(target_os = "windows") {
        let text = TOOLS_TIPS.iter().find(|(path, _)| *path == "tools.tabletInput").unwrap().1.english;
        hover_explanation(&mut h, "Tablet Input", "Tablet Input", text);
    }
}

#[test]
fn tools_explanations_follow_either_show_tooltips_switch() {
    let mut h = window();
    let targets = [
        ("Overscroll", "Overscroll", "tools.overscroll"),
        ("Pressure Curve", "Pressure Curve", "tools.pressureCurve"),
        ("Pressure Curve", "Soft", "tools.pressureCurve.soft"),
    ];
    for (interface_on, tools_on) in [(true, true), (false, true), (true, false), (true, true)] {
        h.state_mut().session.edit_prefs(|prefs| {
            prefs.interface.show_tooltips = interface_on;
            prefs.tools.show_tooltips = tools_on;
        });
        h.run_steps(4);
        for (search, label, key) in targets {
            find(&mut h, search);
            let at = rect(&h, label).center();
            h.hover_at(at);
            h.run_steps(45);
            let text = TOOLS_TIPS.iter().find(|(path, _)| *path == key).unwrap().1.english;
            assert_eq!(tip_is_shown(&h, text), interface_on && tools_on, "{label}: Interface={interface_on}, Tools={tools_on}");
        }
        if cfg!(target_os = "windows") {
            find(&mut h, "Tablet Input");
            let at = rect(&h, "Tablet Input").center();
            h.hover_at(at);
            h.run_steps(45);
            let text = TOOLS_TIPS.iter().find(|(path, _)| *path == "tools.tabletInput").unwrap().1.english;
            assert_eq!(tip_is_shown(&h, text), interface_on && tools_on, "Tablet Input: Interface={interface_on}, Tools={tools_on}");
        }
    }
}
