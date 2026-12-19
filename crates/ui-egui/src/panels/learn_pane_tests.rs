use super::*;
use crate::PhotocraftApp;

#[test]
fn automation_remembers_the_tab_and_rejects_unknown_tabs() {
    let ctx = Context::default();
    assert_eq!(command(&ctx, "ui.learn.open", &json!({})).unwrap().unwrap(), json!({"open": true, "tab": "skills"}));
    command(&ctx, "ui.learn.setTab", &json!({"tab": "forYou"})).unwrap().unwrap();
    assert!(command(&ctx, "ui.learn.setTab", &json!({"tab": "missing"})).unwrap().is_err());
    command(&ctx, "ui.learn.close", &json!({})).unwrap().unwrap();
    assert!(!is_open(&ctx));
    assert_eq!(command(&ctx, "ui.learn.open", &json!({})).unwrap().unwrap(), json!({"open": true, "tab": "forYou"}));
}

#[test]
fn bulb_and_commands_leave_the_document_and_history_unchanged() {
    use egui::{Key, Modifiers, vec2};
    use egui_kittest::{Harness, kittest::Queryable};

    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app
    });
    h.run_steps(8);
    let session_snapshot = |app: &PhotocraftApp| {
        let active = app.session.active().unwrap();
        (active.doc.id, active.history.entries().len())
    };
    let before = session_snapshot(h.state());
    let search = h.get_by_label("Search for tools, help, and more").rect();
    let bulb = h.get_by_label("Explore starter tutorials");
    let workspace = h.get_by_label("Choose a Workspace").rect();
    assert!(search.right() <= bulb.rect().left());
    assert!(bulb.rect().right() <= workspace.left());
    bulb.click();
    h.run_steps(4);
    assert!(is_open(h.state().ctx()));
    h.get_by_label("Organize Layers").click();
    h.run_steps(4);
    h.get_by_label("Organize layers in a group").click();
    h.run_steps(4);
    h.get_by_label("1. Choose Window > Layers if the Layers panel is hidden.");
    assert_eq!(h.state_mut().run("ui.learn.setTab", json!({"tab": "forYou"})).unwrap()["tab"], "forYou");
    h.run_steps(4);
    h.get_by_label("Browse Skills");
    h.hover_at(h.state().last_canvas_rect.center());
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.run_steps(4);
    assert!(h.query_all_by_label("Browse Skills").next().is_none(), "hiding the dock also hides Learn");
    assert!(is_open(h.state().ctx()), "hiding the dock preserves the open Learn pane");
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.run_steps(4);
    h.get_by_label("Browse Skills");
    h.get_by_label("Explore starter tutorials").click();
    h.run_steps(4);
    assert!(!is_open(h.state().ctx()));
    h.state_mut().run("view.screenMode.fullScreenWithMenuBar", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.view.screen_mode, craft::ui::shell::ScreenMode::FullScreenWithMenuBar);
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.run_steps(4);
    assert!(h.query_all_by_label("Browse Skills").next().is_none(), "Shift+Tab hides Learn in full screen with menu bar");
    h.get_by_label("Explore starter tutorials").click();
    h.run_steps(4);
    h.get_by_label("Browse Skills");
    h.get_by_label("Explore starter tutorials").click();
    h.run_steps(4);
    assert!(!is_open(h.state().ctx()));
    assert_eq!(h.state_mut().run("ui.learn.open", json!({})).unwrap()["tab"], "forYou");
    assert_eq!(h.state_mut().run("ui.learn.close", json!({})).unwrap()["open"], false);
    assert_eq!(session_snapshot(h.state()), before);
}

#[test]
fn keyboard_navigation_moves_focus_and_announces_learn_page_changes_once() {
    use craft::ui::runtime::frame::take_output;
    use egui::accesskit::Role;
    use egui::{Key, vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app
    });
    h.run_steps(8);
    h.get_by_label("Explore starter tutorials").click();
    h.run_steps(4);
    let title = "Crop and straighten";
    h.get_by_role_and_label(Role::Button, title).focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::Button, title).is_focused());
    h.key_press(Key::Enter);
    let mut announcements = 0;
    for _ in 0..4 {
        h.run_steps(1);
        announcements += take_output(&h.ctx).announcements.iter().filter(|text| text.as_str() == title).count();
    }
    assert!(h.get_by_role_and_label(Role::Button, "Back to Skills").is_focused());
    assert_eq!(announcements, 1);
    assert!(h.query_all_by_role(Role::Status).any(|node| node.accesskit_node().label().is_some_and(|label| label.contains(title))));
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert!(h.get_by_role_and_label(Role::Button, "Learn home").is_focused(), "redrawing the detail does not take focus back");

    let returned = "Returned to Skills";
    for route in ["Learn home", "Back to Skills"] {
        assert!(h.get_by_role_and_label(Role::Button, route).is_focused());
        h.key_press(Key::Enter);
        let mut announcements = 0;
        for _ in 0..4 {
            h.run_steps(1);
            announcements += take_output(&h.ctx).announcements.iter().filter(|text| text.as_str() == returned).count();
        }
        assert!(h.get_by_role_and_label(Role::Button, title).is_focused(), "{route} returns focus to the skill card");
        assert_eq!(announcements, 1, "{route} announces the return once");
        assert!(h.query_all_by_role(Role::Status).any(|node| node.accesskit_node().label().is_some_and(|label| label.contains(returned))));
        if route == "Learn home" {
            h.key_press(Key::Enter);
            h.run_steps(4);
        }
    }
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert!(h.get_by_role_and_label(Role::Button, "Paint with a sampled color").is_focused(), "redrawing the list does not take focus back");

    h.state_mut().run("ui.learn.setTab", json!({"tab": "forYou"})).unwrap();
    h.run_steps(2);
    assert!(!h.query_all_by_role(Role::Status).any(|node| node.accesskit_node().label().is_some_and(|label| label.contains(returned))), "leaving the Skills page clears its old announcement");
}
