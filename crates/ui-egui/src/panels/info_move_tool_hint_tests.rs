//! The active Move tool's idle hint, including the transition into and out of Free Transform (#25469).

use craft::ui::runtime::frame::take_output;
use egui::accesskit::Role;
use egui::{Event, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::state::Tool;

const MOVE: &str = "Drag to move the layer or selection.";
const OPTIONS: &str = if cfg!(target_os = "macos") { "Shift and Option change the move options." } else { "Shift and Alt change the move options." };

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 40, "y": 40, "width": 80, "height": 60})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Pencil);
    // Brushes is the group below, so the splitter under Info can grow it.
    for panel in ["brushes", "navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    let mut h = app_harness(app);
    super::info_tool_hint_tests::grow_info_group(&mut h);
    h
}

fn assert_hint(h: &H, shown: bool) {
    assert_eq!(h.query_by_role_and_label(Role::Label, MOVE).is_some(), shown);
    assert_eq!(h.query_by_role_and_label(Role::Label, OPTIONS).is_some(), shown);
    if shown {
        assert!(h.get_by_role_and_label(Role::Label, MOVE).rect().top() < h.get_by_role_and_label(Role::Label, OPTIONS).rect().top());
    }
}

fn announcements(h: &mut H) -> usize {
    let expected = format!("{MOVE} {OPTIONS}");
    (0..4)
        .map(|_| {
            h.run_steps(1);
            take_output(&h.ctx).announcements.iter().filter(|text| text.as_str() == expected).count()
        })
        .sum()
}

#[test]
fn the_idle_move_hint_is_visible_and_announced_when_the_tool_is_selected() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    assert_hint(&h, false);

    crate::tool_memory::select(h.state_mut(), Tool::Move);
    assert_eq!(announcements(&mut h), 1);
    assert_hint(&h, true);
    assert_eq!(announcements(&mut h), 0);

    for mods in [Modifiers::SHIFT, Modifiers::ALT] {
        h.event(Event::ModifiersChanged(mods));
        h.run_steps(4);
        assert_hint(&h, false);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    assert_eq!(announcements(&mut h), 1);
    assert_hint(&h, true);

    h.state_mut().run("file.close", json!({"save": false})).unwrap();
    h.run_steps(4);
    assert_hint(&h, false);
}

#[test]
fn free_transform_temporarily_hides_the_idle_move_hint() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    crate::tool_memory::select(h.state_mut(), Tool::Move);
    h.run_steps(4);
    assert_hint(&h, true);

    for commit in [false, true] {
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
        h.run_steps(4);
        assert!(h.state().ui.transform.is_some());
        assert_hint(&h, false);

        // The Done/Cancel handlers can close an untouched box without running an engine
        // command. Exercise them without any pointer or key event that could repaint Info.
        if commit {
            crate::transform_tool::commit(h.state_mut());
        } else {
            crate::transform_tool::cancel(h.state_mut());
        }
        assert!(h.state().ui.transform.is_none(), "commit={commit}");
        let announced = announcements(&mut h);
        assert_hint(&h, true);
        assert_eq!(announced, 1, "returning from transform, commit={commit}");
    }
}
