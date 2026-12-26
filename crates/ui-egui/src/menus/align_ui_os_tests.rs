//! #26021: with Preferences › Workspace › Align UI according to OS settings on, and the system set to right-handed menus,
//! the menu bar's menus open with their right edge at their title's right edge. The options bar's dropdowns don't move.

use craft::host::target::Os;
use craft::ui::runtime::overlay::open_popups;
use egui::accesskit::Role;
use egui::{Event, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const LABEL: &str = "Align UI according to OS settings";

/// The app with its own menu bar, on a system whose menu alignment is `right_handed`.
fn harness(right_handed: bool) -> Result<H, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48}))?;
    app.ui.tool = Tool::Brush;
    craft::ui::testing::windows::set_os(app.ctx(), Os::Windows);
    app.ctx().data_mut(|data| data.insert_temp(super::os_setting(), right_handed));
    Ok(app_harness(app))
}

fn set_preference(h: &mut H, on: bool) -> Result<(), String> {
    h.state_mut().run("prefs.set", json!({"values": {"workspace.alignUiToOsSettings": on}}))?;
    h.run_steps(2);
    Ok(())
}

/// Clicks at `at` and returns the control the popup hangs from and the popup, then closes it.
fn opened(h: &mut H, at: Pos2) -> Result<(Rect, Rect), String> {
    h.event(Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() });
        h.step();
    }
    h.run_steps(8);
    let popups = open_popups(&h.ctx);
    let [(_, anchor, popup)] = popups[..] else { return Err(format!("not one open popup: {popups:?}")) };
    h.key_press(egui::Key::Escape);
    h.run_steps(8);
    assert!(open_popups(&h.ctx).is_empty(), "Escape closes it");
    Ok((anchor, popup))
}

#[test]
fn the_type_menu_opens_to_the_left_only_with_the_preference_and_right_handed_menus() -> Result<(), String> {
    for right_handed in [false, true] {
        let mut h = harness(right_handed)?;
        let title = h.get_by_label("Type").rect().center();
        // Turned on and off again in one run: it takes effect at once.
        for on in [false, true, false] {
            set_preference(&mut h, on)?;
            let (title, menu) = opened(&mut h, title)?;
            let case = format!("right-handed {right_handed}, preference {on}: title {title:?}, menu {menu:?}");
            assert!(menu.width() > title.width() + 8.0, "{case}");
            let left_ward = right_handed && on;
            assert_eq!((menu.right() - title.right()).abs() < 1.0, left_ward, "{case}");
            assert_eq!((menu.left() - title.left()).abs() < 1.0, !left_ward, "{case}");
        }
    }
    Ok(())
}

#[test]
fn an_options_bar_dropdown_opens_in_the_same_place_in_both_states() -> Result<(), String> {
    let mut h = harness(true)?;
    let mode = h
        .query_all_by_role(Role::ComboBox)
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.trim_end_matches(':') == "Mode"))
        .expect("the Brush's Mode dropdown")
        .rect()
        .center();
    set_preference(&mut h, false)?;
    let off = opened(&mut h, mode)?;
    set_preference(&mut h, true)?;
    assert_eq!(opened(&mut h, mode)?, off);
    Ok(())
}

#[test]
fn the_workspace_page_offers_the_checkbox_last_in_options_on_windows_only() -> Result<(), String> {
    let mut h = harness(false)?;
    crate::prefs_ui::open_preferences(h.state_mut(), "workspace");
    h.run_steps(4);
    let top = |label: &str| {
        let mut boxes = h.query_all_by_role(Role::CheckBox);
        boxes.find(|node| node.accesskit_node().label().is_some_and(|l| l.eq_ignore_ascii_case(label))).map(|node| node.rect().top())
    };
    let large_tabs = top("Large tabs").expect("Large Tabs");
    let more_options = top("Enable narrow options bar").expect("the first row of More Options");
    let align = top(LABEL);
    assert_eq!(align.is_some(), cfg!(target_os = "windows"));
    assert!(align.is_none_or(|align| large_tabs < align && align < more_options), "{large_tabs} {align:?} {more_options}");
    Ok(())
}
