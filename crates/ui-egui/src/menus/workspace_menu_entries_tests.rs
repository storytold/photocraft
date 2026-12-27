//! #27190: Window > Workspace lists the built-in workspaces by name, marks Essentials as the default and names the active
//! workspace in its reset entry, as the options bar's workspace switcher does.

use serde_json::json;

use super::*;

/// Window > Workspace as the menus show it: (command id, label), "---" for a separator.
fn entries(app: &PhotocraftApp) -> Vec<(String, String)> {
    menu_rows(app).into_iter().filter(|r| r.path == ["Window", "Workspace"]).map(|r| (r.command.id.clone(), r.label.clone())).collect()
}

fn new_app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

fn choose(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    invoke(app, &ctx, id, json!({})).unwrap();
}

/// The reset entry's label.
fn reset(app: &PhotocraftApp) -> String {
    entries(app).into_iter().find(|(id, _)| id == "workspace.reset").expect("the reset entry").1
}

#[test]
fn the_built_in_workspaces_are_listed_by_name_with_essentials_as_the_default() {
    let app = new_app();
    let entries = entries(&app);
    let shown: Vec<(&str, &str)> = entries.iter().map(|(id, label)| (id.as_str(), label.as_str())).collect();
    assert_eq!(
        shown[..9],
        [
            ("window.workspace.coreTools", "Core Tools"),
            ("window.workspace.essentials", "Essentials (Default)"),
            ("window.workspace.graphicAndWeb", "Graphic and Web"),
            ("window.workspace.motion", "Motion"),
            ("window.workspace.painting", "Painting"),
            ("window.workspace.photography", "Photography"),
            ("window.workspace.pixelArt", "Pixel Art"),
            (shown[7].0, "---"),
            ("workspace.reset", "Reset Essentials"),
        ]
    );
}

#[test]
fn every_built_in_entry_still_opens_its_own_workspace() {
    let mut app = new_app();
    for (id, name) in [("graphicAndWeb", "Graphic and Web"), ("motion", "Motion"), ("pixelArt", "Pixel Art"), ("essentials", "Essentials")] {
        choose(&mut app, &format!("window.workspace.{id}"));
        let set = &app.workspaces.set;
        assert_eq!(set.find(&set.current).map(|w| w.name.as_str()), Some(name));
    }
}

#[test]
fn the_reset_entry_names_the_active_workspace() {
    let mut app = new_app();
    choose(&mut app, "window.workspace.photography");
    assert_eq!(reset(&app), "Reset Photography");
    choose(&mut app, "window.workspace.painting");
    assert_eq!(reset(&app), "Reset Painting");
    choose(&mut app, "workspace.reset");
    assert_eq!(app.workspaces.set.current, "painting", "the entry resets, it does not switch");
    choose(&mut app, "window.workspace.essentials");
    assert_eq!(reset(&app), "Reset Essentials", "without the default mark");
}

/// A saved workspace stands in its own block above the built-in list (#29132); how its name reads in the reset entry was not measured, so
/// the entry keeps "Reset Workspace".
#[test]
fn a_saved_workspace_stands_above_the_built_in_ones() {
    let mut app = new_app();
    crate::workspace_ui::save(&mut app, "My Layout").unwrap();
    let labels: Vec<String> = entries(&app).into_iter().map(|(_, label)| label).collect();
    assert_eq!(labels[..4], ["My Layout", "---", "Core Tools", "Essentials (Default)"]);
    assert_eq!(labels[8..11], ["Pixel Art", "---", "Reset Workspace"]);
}

/// The Keyboard Shortcuts and Menus lists name commands, not the state of the window.
#[test]
fn the_command_lists_keep_the_plain_reset_name() {
    let mut app = new_app();
    choose(&mut app, "window.workspace.painting");
    let rows = base_rows(&app);
    assert_eq!(rows.iter().find(|r| r.command.id == "workspace.reset").map(|r| r.label.as_str()), Some("Reset Workspace"));
}

/// The reset entry takes the switcher's translation, also when the command has a translation of its own.
#[test]
fn the_reset_entry_is_translated_around_the_name() {
    let fr = crate::i18n::fixture_lang("fr", "@id\tworkspace.reset\tRéinitialiser l'espace de travail\n\tReset {}\tRéinitialiser {}\n");
    assert_eq!(state::translated_reset_label(fr, "Painting"), "Réinitialiser Painting");
    assert_eq!(state::translated_reset_label(crate::i18n::Lang::EN, "Painting"), "Reset Painting");
    // The generic command label keeps the command's own translation.
    assert_eq!(translated_menu_label(fr, "workspace.reset", "Reset Workspace"), "Réinitialiser l'espace de travail");
}

/// The built-in workspace's name is translated when the menu is built, in the language it is built in.
#[test]
fn the_built_in_name_in_the_reset_entry_is_translated() {
    let fr = crate::i18n::fixture_lang("fr", "\tReset {}\tRéinitialiser {}\n\tPainting\tPeinture\n");
    assert_eq!(state::translated_reset_label(fr, "Painting"), "Réinitialiser Peinture");
}

/// A name "Workspace" is a name like any other, not the generic command label.
#[test]
fn a_workspace_named_workspace_is_translated_around_its_name() {
    let fr = crate::i18n::fixture_lang("fr", "@id\tworkspace.reset\tRéinitialiser l'espace de travail\n\tReset {}\tRéinitialiser {}\n");
    assert_eq!(state::translated_reset_label(fr, "Workspace"), "Réinitialiser Workspace");
}

/// A saved workspace called "Workspace" gets the generic command label like any saved workspace.
#[test]
fn a_saved_workspace_named_workspace_keeps_the_generic_reset_label() {
    let mut app = new_app();
    crate::workspace_ui::save(&mut app, "Workspace").unwrap();
    assert_eq!(reset(&app), "Reset Workspace");
}
