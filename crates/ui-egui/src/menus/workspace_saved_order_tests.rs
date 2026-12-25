//! #29132: Window > Workspace lists the saved workspaces by name, in a block above the built-in ones.

use super::*;

/// The labels of Window > Workspace up to Essentials, "---" for a separator.
fn down_to_essentials(app: &PhotocraftApp) -> Vec<String> {
    let mut labels = Vec::new();
    for row in menu_rows(app).into_iter().filter(|r| r.path == ["Window", "Workspace"]) {
        labels.push(row.label.clone());
        if row.command.id == "window.workspace.essentials" {
            break;
        }
    }
    labels
}

#[test]
fn saved_workspaces_are_listed_by_name_above_the_built_in_ones() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    assert_eq!(down_to_essentials(&app), ["Core Tools", "Essentials (Default)"], "no block and no separator without a saved workspace");

    for name in ["delta", "Bravo", "charlie"] {
        crate::workspace_ui::save(&mut app, name).unwrap();
    }
    assert_eq!(down_to_essentials(&app), ["Bravo", "charlie", "delta", "---", "Core Tools", "Essentials (Default)"]);
    let stored: Vec<&str> = app.workspaces.set.saved.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(stored, ["delta", "Bravo", "charlie"], "only the display is sorted");

    crate::workspace_ui::save(&mut app, "DELTA").unwrap();
    crate::workspace_ui::save(&mut app, "alpha").unwrap();
    assert_eq!(down_to_essentials(&app), ["alpha", "Bravo", "charlie", "DELTA", "---", "Core Tools", "Essentials (Default)"]);

    // The current workspace cannot be deleted, so leave the saved ones first.
    let ctx = egui::Context::default();
    invoke(&mut app, &ctx, "window.workspace.essentials", serde_json::json!({})).unwrap();
    for name in ["alpha", "Bravo", "charlie", "DELTA"] {
        crate::workspace_ui::delete(&mut app, name).unwrap();
    }
    assert_eq!(down_to_essentials(&app), ["Core Tools", "Essentials (Default)"], "the block goes with the last saved workspace");
}
