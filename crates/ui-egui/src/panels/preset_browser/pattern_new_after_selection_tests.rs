//! The Patterns panel's New button places the new pattern right after the selected one, in its folder (#31578); with
//! nothing selected it runs `pattern.presets.new` as before. The button opens the Define Pattern dialog first (#31576),
//! whose OK runs that command with the selected pattern as `after` and has the panel select the new pattern
//! ([`reveal_new_pattern`]); these tests run the same steps without the dialog (`pattern_new_dialog_tests` goes through it).

use super::*;
use photocraft_engine::presets::PresetsExt;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.sync_views();
    app
}

fn id_of(app: &PhotocraftApp, name: &str) -> String {
    app.session.patterns.items.iter().find(|p| p.name == name).expect("a stock pattern").id.clone()
}

/// The names in the folder `group`, in panel order.
/// What the dialog's OK does: `pattern.presets.new` with the selected pattern as `after`, then the panel's next draw
/// selects the new pattern ([`reveal_new_pattern`]).
fn new_after_ok(app: &mut PhotocraftApp, rows: &[PresetKey]) {
    let after = app.ui.presets_ui.selected.get(PATTERNS.id).cloned();
    let params = after.as_ref().map_or_else(|| json!({}), |after| json!({"after": after}));
    let reply = app.run("pattern.presets.new", params).unwrap();
    app.ui.presets_ui.pattern_reveal = Some((reply["pattern"].as_str().unwrap().to_owned(), after.is_some()));
    reveal_new_pattern(app, rows);
}

fn folder(app: &PhotocraftApp, group: &str) -> Option<Vec<String>> {
    let groups = &app.session.presets().pattern_groups;
    let g = groups.iter().find(|g| g.name == group)?;
    Some(g.items.iter().filter_map(|id| app.session.patterns.items.iter().find(|p| &p.id == id)).map(|p| p.name.clone()).collect())
}

#[test]
fn new_passes_the_selected_pattern_and_nothing_without_one() {
    let new = PresetEvent::Footer(PresetFooterEvent::New);
    let rows = [PresetKey::Group("Textures".into()), PresetKey::Item("w".into())];
    assert_eq!(act(PATTERNS, &new, &rows, Some("w")), Some(Act::Run("pattern.presets.new".into(), json!({"after": "w"}))));
    assert_eq!(act(PATTERNS, &new, &rows, None), Some(Act::Run("pattern.presets.new".into(), json!({}))));
}

#[test]
fn new_with_weave_selected_lands_after_weave_and_is_selected() {
    let mut app = app();
    let weave = id_of(&app, "Weave");
    app.ui.presets_ui.selected.insert(PATTERNS.id.into(), weave);
    new_after_ok(&mut app, &[]);
    let textures = folder(&app, "Textures").expect("the Textures folder");
    assert_eq!(textures.len(), 4, "{textures:?}");
    assert_eq!(textures[..2], ["Bricks".to_string(), "Weave".to_string()], "{textures:?}");
    assert_eq!(textures[3], "Paper Noise", "{textures:?}");
    let new_id = app.session.presets().pattern_groups.iter().find(|g| g.name == "Textures").map(|g| g.items[2].clone());
    assert_eq!(app.ui.presets_ui.selected.get(PATTERNS.id).cloned(), new_id, "the new pattern is the selected one");
    assert_eq!(folder(&app, "Patterns").map(|g| g.len()).unwrap_or(0), 0, "nothing lands in the trailing folder");
}

/// Textures is closed until the user opens it: New opens it, so the new, selected pattern shows. With nothing
/// selected the folders stay as they are.
#[test]
fn new_opens_the_folder_of_the_placed_pattern() {
    let rows = [PresetKey::Group("Geometric".into()), PresetKey::Group("Textures".into())];
    for selected in [true, false] {
        let mut app = app();
        app.ui.presets_ui.browsers.insert(PATTERNS.id.into(), PresetState::new());
        if selected {
            let weave = id_of(&app, "Weave");
            app.ui.presets_ui.selected.insert(PATTERNS.id.into(), weave);
        }
        new_after_ok(&mut app, &rows);
        let toggled = &app.ui.presets_ui.browsers[PATTERNS.id].toggled;
        assert_eq!(toggled.contains(&rows[1]), selected, "Textures open: {selected}");
        assert_eq!(toggled.len(), usize::from(selected), "no other folder changes");
    }
}

/// Not measured, kept as before: with nothing selected the new pattern ends the trailing Patterns folder.
#[test]
fn new_with_nothing_selected_still_ends_the_trailing_folder() {
    let mut app = app();
    app.ui.presets_ui.selected.remove(PATTERNS.id);
    new_after_ok(&mut app, &[]);
    assert_eq!(folder(&app, "Textures"), Some(vec!["Bricks".to_string(), "Weave".to_string(), "Paper Noise".to_string()]));
    assert_eq!(folder(&app, "Patterns").map(|g| g.len()), Some(1));
    assert_eq!(app.session.presets().pattern_groups.last().map(|g| g.name.as_str()), Some("Patterns"));
}
