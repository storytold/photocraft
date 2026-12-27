//! #25956: Preferences › Performance is laid out as the reference application's page: the Memory Usage and Graphics
//! Processor Settings boxes side by side, the History & Cache box under them with a popup slider on both of its number
//! fields, and PhotoCraft's own settings below.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::{self, GpuBackend, RenderingMode};
use serde_json::json;

use super::super::{apply_window, tests as window_tests, window_open};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const ADVANCED: &str = "Advanced Graphics Processor Settings";
const USE_GRAPHICS: &str = "Use Graphics Processor";

fn page_with(setup: impl FnOnce(&mut PhotocraftApp) + 'static) -> H {
    let files = Arc::new(MemoryFiles::new());
    window_tests::prefs_harness(&files, "performance", egui::vec2(1600.0, 1000.0), setup)
}

fn page() -> H {
    page_with(|_| {})
}

fn performance(h: &H) -> prefs::Performance {
    h.state().session.prefs().performance.clone()
}

fn click(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(4);
}

/// Presses a button of the Advanced Graphics Processor Settings dialog, not the Preferences window's under it.
fn press_in_advanced(h: &mut H, button: &str) {
    h.get_by_role_and_label(Role::Dialog, ADVANCED).get_by_role_and_label(Role::Button, button).click();
    h.run_steps(4);
}

#[test]
fn the_groups_stand_as_in_the_reference_application() {
    let h = page();
    let group = |label: &str| h.get_by_role_and_label(Role::Group, label).rect();
    let (memory, graphics, history) = (group("Memory Usage"), group("Graphics Processor Settings"), group("History & Cache"));
    assert!(memory.right() <= graphics.left(), "side by side: {memory:?} {graphics:?}");
    assert!((memory.top() - graphics.top()).abs() < 1.0, "level at the top: {memory:?} {graphics:?}");
    assert!(history.top() >= memory.bottom().max(graphics.bottom()), "History & Cache is below both: {history:?}");

    let inside = |role, label: &str, frame: egui::Rect| {
        let rect = h.get_by_role_and_label(role, label).rect();
        assert!(frame.contains_rect(rect), "{label} {rect:?} is in its box {frame:?}");
        rect
    };
    inside(Role::SpinButton, "Let PhotoCraft Use:", memory);
    inside(Role::Slider, "Let PhotoCraft Use:", memory);
    inside(Role::CheckBox, USE_GRAPHICS, graphics);
    inside(Role::Button, "Advanced Settings…", graphics);
    let button = inside(Role::Button, "Huge Pixel Dimensions", history);
    for (role, label) in [(Role::SpinButton, "History States:"), (Role::SpinButton, "Cache Levels:"), (Role::ComboBox, "Cache Tile Size:")] {
        let field = inside(role, label, history);
        assert!(button.right() <= field.left(), "the buttons are left of {label}");
    }
    let note = h.get_by_label("Set Cache Levels to 2 or higher for optimum GPU performance.").rect();
    assert!(history.contains_rect(note), "{note:?} is in {history:?}");
    for (role, label) in [
        (Role::CheckBox, "Low Resolution Previews"),
        (Role::SpinButton, "GPU Memory (MB, 0 = Automatic)"),
        (Role::SpinButton, "Effect Cache (MB)"),
        (Role::CheckBox, "Foreground Composite Caching"),
    ] {
        assert!(h.get_by_role_and_label(role, label).rect().top() >= history.bottom(), "{label} is below History & Cache");
    }
    // The web build hides Multithreaded compositing.
    #[cfg(not(target_arch = "wasm32"))]
    {
        // These two rows share the untitled group of additional Performance settings.
        let first = h.get_by_role_and_label(Role::CheckBox, "Multithreaded compositing");
        let settings = std::iter::successors(first.parent(), |node| node.parent())
            .find(|scope| scope.query_by_role_and_label(Role::CheckBox, "Foreground Composite Caching").is_some())
            .expect("the Performance settings contain both checkboxes");
        let threading = first.rect();
        let caching = settings.get_by_role_and_label(Role::CheckBox, "Foreground Composite Caching").rect();
        assert!(threading.top() >= history.bottom(), "Multithreaded compositing is below History & Cache");
        assert!(threading.bottom() <= caching.top(), "Foreground Composite Caching follows Multithreaded compositing");
        let column = threading.union(caching).x_range();
        for role in [Role::CheckBox, Role::SpinButton, Role::ComboBox, Role::Button, Role::Slider] {
            for node in settings.query_all_by_role(role) {
                let rect = node.rect();
                if rect.x_range().intersects(column) {
                    let y = rect.center().y;
                    assert!(y <= threading.bottom() || y >= caching.top(), "an intervening control: {:?}", node.accesskit_node().label());
                }
            }
        }
    }
}

#[test]
fn the_graphics_box_names_the_graphics_card() {
    let h = page_with(|app| app.perf.gpu_info.adapter = "Example Graphics 9".into());
    let frame = h.get_by_role_and_label(Role::Group, "Graphics Processor Settings").rect();
    assert!(frame.contains_rect(h.get_by_label("Example Graphics 9").rect()));
}

#[test]
fn use_graphics_processor_switches_between_automatic_and_the_processor() {
    let mut h = page();
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, USE_GRAPHICS).accesskit_node().toggled(), Some(Toggled::True));
    click(&mut h, Role::CheckBox, USE_GRAPHICS);
    assert!(h.get_by_role_and_label(Role::Button, "Advanced Settings…").accesskit_node().is_disabled(), "greyed while the box is off");
    apply_window(h.state_mut()).unwrap();
    h.run_steps(3);
    let off = performance(&h);
    assert_eq!((off.rendering_mode, off.use_gpu), (Some(RenderingMode::Cpu), false));
    click(&mut h, Role::CheckBox, USE_GRAPHICS);
    assert!(!h.get_by_role_and_label(Role::Button, "Advanced Settings…").accesskit_node().is_disabled());
    apply_window(h.state_mut()).unwrap();
    let on = performance(&h);
    assert_eq!((on.rendering_mode, on.use_gpu), (Some(RenderingMode::Auto), true));
}

/// The page no longer lists the GPU choice, so a saved one has to survive an OK that never touched the box.
#[test]
fn a_saved_gpu_choice_shows_as_on_and_stays() {
    let mut h = page_with(|app| {
        app.run("prefs.set", json!({"values": {"performance.renderingMode": "gpu"}})).unwrap();
    });
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, USE_GRAPHICS).accesskit_node().toggled(), Some(Toggled::True));
    apply_window(h.state_mut()).unwrap();
    assert_eq!(performance(&h).rendering_mode, Some(RenderingMode::Gpu));
    h.run_steps(3);
    for (mode, on) in [(RenderingMode::Cpu, false), (RenderingMode::Auto, true)] {
        click(&mut h, Role::CheckBox, USE_GRAPHICS);
        apply_window(h.state_mut()).unwrap();
        h.run_steps(3);
        let now = performance(&h);
        assert_eq!((now.rendering_mode, now.use_gpu), (Some(mode), on));
    }
}

#[test]
fn advanced_settings_keeps_the_backend_on_ok_and_drops_it_on_cancel() {
    // A saved backend is always listed, so both entries are there on every system.
    let mut h = page_with(|app| {
        app.run("prefs.set", json!({"values": {"performance.gpuBackend": "gl"}})).unwrap();
    });
    let saved = performance(&h).gpu_backend;
    assert_ne!(saved, GpuBackend::Auto);
    for (button, kept) in [("Cancel", saved), ("OK", GpuBackend::Auto)] {
        click(&mut h, Role::Button, "Advanced Settings…");
        click(&mut h, Role::ComboBox, "GPU Backend");
        let automatic = h.query_all_by_role(Role::ListBoxOption).next().expect("the list is open");
        automatic.click();
        h.run_steps(4);
        press_in_advanced(&mut h, button);
        assert!(h.query_by_role_and_label(Role::Dialog, ADVANCED).is_none(), "{button} closes the dialog");
        assert!(window_open(h.state()), "{button} leaves Preferences open");
        assert_eq!(performance(&h).gpu_backend, saved, "nothing is saved before the window's own OK");
        apply_window(h.state_mut()).unwrap();
        h.run_steps(3);
        assert_eq!(performance(&h).gpu_backend, kept, "{button}");
    }
}

#[test]
fn preferences_waits_for_the_advanced_dialog() {
    let mut h = page();
    click(&mut h, Role::Button, "Advanced Settings…");
    let enabled = |h: &H, role, label: &str| h.get_all_by_role_and_label(role, label).filter(|node| !node.accesskit_node().is_disabled()).count();
    assert_eq!(enabled(&h, Role::Button, "OK"), 1, "only the dialog's own OK");
    assert_eq!(enabled(&h, Role::CheckBox, USE_GRAPHICS), 0, "the page behind takes no input");
    assert!(apply_window(h.state_mut()).is_err(), "automation can't confirm the window either");
    assert!(window_open(h.state()));
    h.run_steps(3);
    press_in_advanced(&mut h, "Cancel");
    assert_eq!(enabled(&h, Role::Button, "OK"), 1, "the window's OK is back");
    apply_window(h.state_mut()).unwrap();
}

/// The check box is the choice of the processor: startup ignores a saved CPU backend while it is on.
#[test]
fn the_backend_list_leaves_the_processor_to_the_check_box() {
    let mut h = page_with(|app| {
        app.run("prefs.set", json!({"values": {"performance.renderingMode": "auto", "performance.gpuBackend": "cpu"}})).unwrap();
    });
    click(&mut h, Role::Button, "Advanced Settings…");
    click(&mut h, Role::ComboBox, "GPU Backend");
    assert!(h.query_all_by_role(Role::ListBoxOption).count() > 1, "the list is open");
    assert!(h.query_by_label("CPU (no GPU acceleration)").is_none());
}

#[test]
fn an_untouched_advanced_dialog_keeps_a_backend_set_meanwhile() {
    let mut h = page();
    click(&mut h, Role::Button, "Advanced Settings…");
    h.state_mut().run("prefs.set", json!({"values": {"performance.gpuBackend": "gl"}})).unwrap();
    h.run_steps(3);
    let set = performance(&h).gpu_backend;
    assert_ne!(set, GpuBackend::Auto);
    press_in_advanced(&mut h, "OK");
    apply_window(h.state_mut()).unwrap();
    assert_eq!(performance(&h).gpu_backend, set);
}

#[test]
fn a_reopened_window_starts_without_the_advanced_dialog() {
    let mut h = page();
    click(&mut h, Role::Button, "Advanced Settings…");
    assert!(h.query_by_role_and_label(Role::Dialog, ADVANCED).is_some());
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel::<super::super::dialogs::PrefsDialog>(&ctx);
    h.run_steps(3);
    assert!(!window_open(h.state()), "Preferences is closed");
    super::super::open_preferences(h.state_mut(), "performance");
    h.run_steps(4);
    assert!(window_open(h.state()));
    assert!(h.query_by_role_and_label(Role::Dialog, ADVANCED).is_none());
}

#[test]
fn the_popup_sliders_run_over_the_whole_range() {
    for (label, most) in [("History States:", 1000), ("Cache Levels:", 8)] {
        for (at_end, expected) in [(false, 1), (true, most)] {
            let mut h = page();
            click(&mut h, Role::Button, &format!("{label} slider"));
            let track = h
                .query_all_by_role(Role::Slider)
                .find(|n| n.accesskit_node().label().as_deref() != Some("Let PhotoCraft Use:"))
                .expect("the popup slider")
                .rect();
            let (from, to) = (track.center(), egui::pos2(if at_end { track.right() + 20.0 } else { track.left() - 20.0 }, track.center().y));
            h.hover_at(from);
            h.drag_at(from);
            h.run_steps(2);
            h.hover_at(to);
            h.run_steps(2);
            h.drop_at(to);
            h.run_steps(3);
            h.key_press(egui::Key::Escape);
            h.run_steps(3);
            assert!(window_open(h.state()), "Escape closes the slider only");
            apply_window(h.state_mut()).unwrap();
            let now = performance(&h);
            let value = if most == 8 { now.cache_levels } else { now.history_states };
            assert_eq!(value, expected, "{label} at the {} end", if at_end { "right" } else { "left" });
        }
    }
}

#[test]
fn search_finds_every_setting_under_its_label() {
    for (query, role, label) in [
        ("Memory Usage", Role::SpinButton, "Let PhotoCraft Use:"),
        ("Available RAM", Role::SpinButton, "Let PhotoCraft Use:"),
        ("Graphics Processor", Role::CheckBox, USE_GRAPHICS),
        ("GPU Backend", Role::Button, "Advanced Settings…"),
        ("Advanced Settings", Role::Button, "Advanced Settings…"),
        ("History States", Role::SpinButton, "History States:"),
        ("Cache Levels", Role::SpinButton, "Cache Levels:"),
        ("Cache Tile Size", Role::ComboBox, "Cache Tile Size:"),
        ("Low Resolution Previews", Role::CheckBox, "Low Resolution Previews"),
        ("Effect Cache (MB)", Role::SpinButton, "Effect Cache (MB)"),
    ] {
        // Another page is open, so the control is there only once the search has found it.
        let mut h = window_tests::prefs_harness(&Arc::new(MemoryFiles::new()), "general", egui::vec2(1600.0, 1000.0), |_| {});
        assert!(h.query_by_role_and_label(role, label).is_none(), "{label} is not on the General page");
        let ctx = h.ctx.clone();
        let id = craft::ui::dialog::dialog_id("photocraft.preferences");
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "search", json!(query)).unwrap();
        h.run_steps(4);
        assert!(h.query_by_role_and_label(role, label).is_some(), "searching {query:?} shows {label}");
    }
}
