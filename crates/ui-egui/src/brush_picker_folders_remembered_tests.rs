//! #27093: the Brush Preset picker starts with the four built-in groups closed, and the folders opened or closed in it
//! come back after a restart, which reads the same preferences.

use craft::ui::patterns::presets::PresetView;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::paint::{BrushPreset, presets::GROUPS};
use photocraft_engine::prefs::Preferences;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn kit(name: &str, group: &str, folder: &[&str]) -> BrushPreset {
    let folder = folder.iter().map(|f| (*f).to_owned()).collect();
    BrushPreset { name: name.into(), brush: Default::default(), builtin: false, group: group.into(), folder, captures: Default::default() }
}

/// General Brushes (Soft Round), and the user's Kit (Pen) with the folder Inks (Nib) in it.
fn library() -> Vec<BrushPreset> {
    vec![kit("Soft Round", "General Brushes", &[]), kit("Pen", "Kit", &[]), kit("Nib", "Kit", &["Inks"])]
}

/// An app started with the preferences `prefs`, as a launch restores the picker from them, over `presets`.
fn start(prefs: Option<Preferences>, presets: Vec<BrushPreset>) -> Box<PhotocraftApp> {
    let mut session = photocraft_engine::Session::new();
    if let Some(prefs) = prefs {
        session.prefs.edit(|p| *p = prefs);
    }
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    super::restore(&mut app);
    *app.session.tools.presets = std::sync::Arc::new(presets);
    app.ui.tool = Tool::Brush;
    app
}

/// The picker open over `app`: at a point of the canvas, or from the options bar's chip.
fn picker(mut app: Box<PhotocraftApp>, chip: bool) -> H {
    if !chip {
        super::open(&mut app, [60.0, 80.0]);
    }
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 900.0)).with_step_dt(1.0 / 60.0).build_app(
        move |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            if chip { super::show_field(ui, app, true) } else { super::show_at(ui, app) }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    if chip {
        h.get_all_by_role(Role::ComboBox).next().expect("the chip").click();
        h.run_steps(4);
    }
    h
}

/// Whether a row whose name starts with `name` is shown.
fn shown(h: &H, name: &str) -> bool {
    h.query_all(egui_kittest::kittest::by()).any(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(&format!("{name},"))))
}

/// Presses a group's disclosure button, called "Expand <group>" or "Collapse <group>".
fn press(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

fn prefs(h: &H) -> Option<Preferences> {
    Some(h.state().session.prefs().clone())
}

#[test]
fn with_fresh_settings_the_four_built_in_groups_start_closed() {
    let mut presets: Vec<BrushPreset> = GROUPS.iter().map(|group| kit(&format!("In {group}"), group, &[])).collect();
    presets.push(kit("Pen", "Kit", &[]));
    for chip in [false, true] {
        let h = picker(start(None, presets.clone()), chip);
        for group in GROUPS {
            assert!(shown(&h, group), "chip={chip}: {group} is listed");
            assert!(!shown(&h, &format!("In {group}")), "chip={chip}: {group} is closed");
        }
        assert!(shown(&h, "Pen"), "chip={chip}: a group of the user's own starts open");
    }
}

#[test]
fn folders_opened_and_closed_in_the_picker_come_back_after_a_restart() {
    for chip in [false, true] {
        let mut h = picker(start(None, library()), chip);
        press(&mut h, "Expand General Brushes");
        press(&mut h, "Collapse Inks");
        assert!(shown(&h, "Soft Round") && shown(&h, "Pen") && !shown(&h, "Nib"), "chip={chip}: the presses flipped both");

        let mut again = picker(start(prefs(&h), library()), chip);
        assert!(shown(&again, "Soft Round"), "chip={chip}: the opened group is open after the restart");
        assert!(shown(&again, "Pen") && !shown(&again, "Nib"), "chip={chip}: the nested folder is closed after the restart");

        press(&mut again, "Expand Inks");
        press(&mut again, "Collapse General Brushes");
        let third = picker(start(prefs(&again), library()), chip);
        assert!(shown(&third, "Nib") && !shown(&third, "Soft Round"), "chip={chip}: and flipped back after another one");
    }
}

#[test]
fn settings_of_an_older_version_load_with_the_built_in_groups_closed() {
    let view = json!({"recent_row": false, "parts": {"tip": true, "name": true, "stroke": false}, "show_search": false});
    let old = Preferences { brush_picker: view, ..Default::default() };
    let app = start(Some(old), library());
    assert!(!app.ui.brush_picker_state.recent_row, "the older view is restored");
    let h = picker(app, false);
    assert!(!shown(&h, "Soft Round") && shown(&h, "Pen") && shown(&h, "Nib"));
}

#[test]
fn an_unreadable_list_of_folders_gives_the_start_state_and_keeps_the_view() {
    let view = json!({"recent_row": false, "closed_folders": "General Brushes"});
    let damaged = Preferences { brush_picker: view, ..Default::default() };
    let app = start(Some(damaged), library());
    assert!(!app.ui.brush_picker_state.recent_row, "the rest of the view is restored");
    let h = picker(app, false);
    assert!(!shown(&h, "Soft Round") && shown(&h, "Pen"));
}

#[test]
fn the_picker_and_the_brushes_panel_keep_their_own_folders() {
    let mut app = start(None, library());
    app.ui.brushes_panel.view = PresetView::List;
    let panel_before = app.ui.brushes_panel.toggled.clone();
    let mut h = picker(app, false);
    press(&mut h, "Collapse Kit");
    assert_eq!(h.state().ui.brushes_panel.toggled, panel_before, "the picker leaves the panel's folders");

    let app = h.state_mut();
    app.ui.brushes_panel.toggled.clear();
    crate::brush_panel::brushes::persist_view(app);
    let after = start(prefs(&h), library());
    let h = picker(after, false);
    assert!(!shown(&h, "Soft Round") && !shown(&h, "Pen"), "the panel's open groups leave the picker's closed");
}

/// The user's presets load in the background after the launch; the list forgets the folders it does not show yet.
#[test]
fn folders_of_a_library_that_is_still_loading_are_not_forgotten() {
    let mut h = picker(start(None, library()), false);
    press(&mut h, "Collapse Inks");
    let saved = prefs(&h);

    let (_library, loading) = std::sync::mpsc::channel();
    let mut app = start(saved, library()[..1].to_vec());
    app.services.preset_store = Some(loading);
    let mut h = picker(app, false);
    press(&mut h, "Expand General Brushes");
    let app = h.state_mut();
    app.services.preset_store = None;
    *app.session.tools.presets = std::sync::Arc::new(library());
    h.run_steps(4);
    assert!(shown(&h, "Pen") && !shown(&h, "Nib"), "Inks is still closed once the library is there");

    let h = picker(start(prefs(&h), library()), false);
    assert!(shown(&h, "Soft Round") && !shown(&h, "Nib"), "and after the next restart");
}
