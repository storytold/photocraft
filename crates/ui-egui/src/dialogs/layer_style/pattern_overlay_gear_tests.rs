//! #16974: the Pattern Overlay page as the reference application lays it out. Its group is titled "Pattern", the
//! Pattern field is a thumbnail of about 60 x 60, the popup opens with the library's folders closed, and the popup's
//! gear menu lists the pattern library's rows in the measured order and runs the Patterns panel's commands. Driven
//! through the dialog on the dialog host, with clicks.
use egui::Rect;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};

use super::open;
use super::pattern_field::{PatternLook, remembered_look};
use super::pattern_overlay_picker_tests::{app_with_patterns, app_with_patterns_on};
use super::tests::{EffectKind, HostedLayerStyle, LayerStylePage, StyleValue, harness};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The gear menu's rows as the reference application lists them, separators left out.
const GEAR_ROWS: [&str; 11] = [
    "New Pattern…",
    "Rename Pattern…",
    "Delete Pattern…",
    "Text Only",
    "Small Thumbnail",
    "Large Thumbnail",
    "Small List",
    "Large List",
    "Append Default Patterns…",
    "Import Patterns…",
    "Export Selected Patterns…",
];

/// The library of `app_with_patterns` open in Layer Style on its Pattern Overlay page.
fn opened() -> H {
    let mut h = harness(app_with_patterns());
    open(h.state_mut(), Some(EffectKind::PatternOverlay.key())).expect("the Layer Style dialog opens");
    h.run_steps(6);
    h
}

/// A node's accessible name, without a trailing colon.
fn name_of(node: &Node<'_>) -> String {
    node.accesskit_node().label().map(|label| label.trim_end_matches(':').to_string()).unwrap_or_default()
}

/// The dialog's combo box named `label`.
fn combo_node<'h>(h: &'h H, label: &str) -> Node<'h> {
    h.query_all_by_role(Role::ComboBox).rfind(|node| name_of(node) == label).unwrap_or_else(|| panic!("a {label} field"))
}

/// Where the dialog's combo box named `label` is.
fn combo(h: &H, label: &str) -> Rect {
    combo_node(h, label).rect()
}

/// Opens the Pattern field's popup.
fn open_popup(h: &mut H) {
    combo_node(h, "Pattern").click();
    h.run_steps(6);
}

/// Whether a node named `label` is shown.
fn shown(h: &H, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// The rows of the open gear menu, top to bottom: (top, name, disabled).
fn gear_rows(h: &H) -> Vec<(f32, String, bool)> {
    let mut rows: Vec<(f32, String, bool)> = [Role::MenuItem, Role::MenuItemRadio, Role::MenuItemCheckBox]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role).map(|node| (node.rect().top(), name_of(&node), node.accesskit_node().is_disabled())).collect::<Vec<_>>())
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows
}

/// Opens the popup and its gear menu.
fn open_gear(h: &mut H) {
    open_popup(h);
    h.query_all_by_label("Pattern Options").next().expect("the gear button").click();
    h.run_steps(4);
}

/// Opens the gear and clicks its row named `label`.
fn gear_row(h: &mut H, label: &str) {
    open_gear(h);
    let rows = gear_rows(h);
    assert!(rows.iter().any(|(_, name, disabled)| name == label && !disabled), "the gear menu has an enabled {label:?} row: {rows:?}");
    let row = [Role::MenuItem, Role::MenuItemRadio, Role::MenuItemCheckBox]
        .into_iter()
        .find_map(|role| h.query_all_by_role(role).find(|node| name_of(node) == label))
        .unwrap_or_else(|| panic!("the {label:?} row"));
    row.click();
    h.run_steps(6);
}

/// The ids of the library's patterns.
fn library(h: &H) -> Vec<String> {
    h.state().session.patterns.items.iter().map(|pattern| pattern.id.clone()).collect()
}

/// The page's fields sit in a group titled "Pattern": the group that holds the Blend Mode field carries that name,
/// not the effect's name, which the page's heading already shows.
#[test]
fn the_pattern_overlay_group_is_titled_pattern() {
    let h = opened();
    let blend = combo(&h, "Blend Mode");
    let holding: Vec<String> = h.query_all_by_role(Role::Group).filter(|node| node.rect().contains_rect(blend)).map(|node| name_of(&node)).collect();
    assert!(holding.iter().any(|name| name == "Pattern"), "a group titled Pattern holds the page's fields: {holding:?}");
}

/// The Pattern field is a large thumbnail: about 60 x 60 in the reference, well over one and a half times the height
/// of the Blend Mode field on the same page.
#[test]
fn the_pattern_field_is_a_large_thumbnail() {
    let h = opened();
    let (pattern, blend) = (combo(&h, "Pattern"), combo(&h, "Blend Mode"));
    assert!(pattern.height() > 1.5 * blend.height(), "the Pattern field {pattern:?} is much taller than the Blend Mode field {blend:?}");
}

/// The popup opens with the library's folders closed: their headers show, their patterns do not, and the pattern in no
/// folder does.
#[test]
fn the_folders_are_closed_when_the_popup_opens() {
    let mut h = opened();
    open_popup(&mut h);
    assert!(shown(&h, "Basics") && shown(&h, "Cloth"), "the folders show");
    for inside in ["Plain", "Stripes", "Dots", "Linen", "Canvas"] {
        assert!(!shown(&h, inside), "{inside} stays inside its closed folder");
    }
    assert!(shown(&h, "Unfiled"), "the pattern in no folder shows");
}

/// The popup's gear lists the pattern library's rows in the reference application's order.
#[test]
fn the_gear_menu_lists_the_library_rows_in_order() {
    let mut h = opened();
    open_gear(&mut h);
    let rows: Vec<String> = gear_rows(&h).into_iter().map(|(_, name, _)| name).collect();
    assert_eq!(rows, GEAR_ROWS, "the gear menu's rows");
}

/// New Pattern… defines a pattern into the library, as the Patterns panel's New does.
#[test]
fn new_pattern_adds_a_pattern_to_the_library() {
    let mut h = opened();
    let before = library(&h);
    gear_row(&mut h, "New Pattern…");
    let after = library(&h);
    assert!(after.len() > before.len(), "the library holds one more pattern: {before:?} then {after:?}");
    assert!(before.iter().all(|id| after.contains(id)), "and keeps the ones it had");
}

/// Delete Pattern… removes the pattern the field holds from the library and leaves the others.
#[test]
fn delete_pattern_removes_the_fields_pattern_from_the_library() {
    let mut h = opened();
    let held = h.state().session.active().expect("a document").doc.patterns[0].id.clone();
    let before = library(&h);
    assert!(before.contains(&held), "the field's pattern is a library pattern");
    gear_row(&mut h, "Delete Pattern…");
    let after = library(&h);
    assert!(!after.contains(&held), "the field's pattern left the library: {after:?}");
    assert!(before.iter().filter(|id| **id != held).all(|id| after.contains(id)), "the other patterns stay");
}

/// A view picked in the gear is the one the popup shows, and the next opening starts on it.
#[test]
fn a_view_picked_in_the_gear_is_kept() {
    let mut h = opened();
    assert_eq!(remembered_look(&h.ctx), PatternLook::SmallThumbnail, "Small Thumbnail before any pick");
    gear_row(&mut h, "Large List");
    assert_eq!(remembered_look(&h.ctx), PatternLook::LargeList, "the pick is kept for the next opening");
}

/// Sets the Pattern value of the effect on the dialog's current page, as a pick in the field would.
fn set_field(h: &mut H, pattern: &str) {
    let app = h.state_mut();
    let (id, _, _) = app.layer_style_target.expect("the dialog is open");
    let draft = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(id).expect("the dialog").draft_mut();
    let LayerStylePage::Effect(instance) = draft.page else { panic!("an effect page") };
    draft.set_param(instance, "pattern", StyleValue::Text(pattern.to_string()));
}

/// The Pattern value of the effect on the dialog's current page.
fn field(h: &H) -> String {
    let app = h.state();
    let (id, _, _) = app.layer_style_target.expect("the dialog is open");
    let draft = app.framework.dialogs.get_by_id::<HostedLayerStyle>(id).expect("the dialog").draft();
    let LayerStylePage::Effect(instance) = draft.page else { panic!("an effect page") };
    match draft.style.effect(instance).and_then(|effect| effect.params.get("pattern")) {
        Some(StyleValue::Text(pattern)) => pattern.clone(),
        other => panic!("a text Pattern value: {other:?}"),
    }
}

/// Deleting a pattern only the library holds moves the field to a pattern that is still there, so OK can still apply
/// the style.
#[test]
fn deleting_a_library_only_pattern_moves_the_field_off_it() {
    let mut h = opened();
    set_field(&mut h, "tile-1");
    gear_row(&mut h, "Delete Pattern…");
    let after = library(&h);
    assert!(!after.contains(&"tile-1".to_string()), "the field's pattern left the library: {after:?}");
    let now = field(&h);
    assert_ne!(now, "tile-1", "the field no longer holds the deleted pattern");
    assert!(after.contains(&now), "the field holds a library pattern: {now:?} in {after:?}");
}

/// #31106: Export Selected Patterns… opens a save picker that suggests "Untitled Patterns.pat", as the Gradients and
/// Brushes panels suggest their own default names, whatever the field's pattern is called.
#[test]
fn export_selected_patterns_suggests_untitled_patterns() {
    let (mut h, files, _) = export_harness(Some("/proj/poster.psd"), false);
    gear_row(&mut h, "Export Selected Patterns…");
    let request = files.requests().pop().expect("the save picker is open");
    assert_eq!(request.kind, craft::host::PickKind::Save);
    assert_eq!(request.file_name.as_deref(), Some("Untitled Patterns.pat"));
    assert_eq!(request.filters.len(), 1);
    assert_eq!(request.filters[0].extensions, ["pat"]);
    assert_eq!(request.directory.as_deref(), Some(std::path::Path::new("/proj")), "the dialog starts beside the document");
}

type Written = std::rc::Rc<std::cell::RefCell<Vec<(String, Vec<u8>)>>>;

/// The Pattern Overlay page over an app whose file service is scripted and whose writer logs what it is given; the
/// active document is saved at `document` when that is given. A writer that `reject`s fails every write.
fn export_harness(document: Option<&str>, reject: bool) -> (H, std::sync::Arc<craft::host::ScriptedFiles>, Written) {
    let files = std::sync::Arc::new(craft::host::ScriptedFiles::held());
    let written = Written::default();
    let log = written.clone();
    let services = crate::Services {
        files: Some(files.clone()),
        write: Some(Box::new(move |path, bytes| {
            if reject {
                return Err("disk full".into());
            }
            log.borrow_mut().push((path.to_owned(), bytes.to_vec()));
            Ok(())
        })),
        ..Default::default()
    };
    let mut app = app_with_patterns_on(services);
    app.session.active_mut().expect("a document").path = document.map(str::to_owned);
    let mut h = harness(app);
    open(h.state_mut(), Some(EffectKind::PatternOverlay.key())).expect("the Layer Style dialog opens");
    h.run_steps(6);
    (h, files, written)
}

/// The picked file gets a `.pat` holding the field's pattern through the app's writer (the web's download), and the
/// chosen folder is where the document's next save dialog starts.
#[test]
fn export_selected_patterns_writes_the_pattern_through_the_writer() {
    let (mut h, files, written) = export_harness(Some("/proj/poster.psd"), false);
    gear_row(&mut h, "Export Selected Patterns…");
    files.answer(craft::host::Picked::Paths(vec![std::path::PathBuf::from("/patterns/chosen.pat")])).unwrap();
    h.state_mut().poll_file_dialog();
    let written = written.borrow();
    let [(path, bytes)] = written.as_slice() else { panic!("{} files", written.len()) };
    assert_eq!(path, "/patterns/chosen.pat");
    let patterns = photocraft_io::pattern_map::read_pat(bytes).expect("a .pat file");
    assert_eq!(patterns.iter().map(|pattern| pattern.id.as_str()).collect::<Vec<_>>(), ["tile-5"], "the field's pattern alone");
    let doc = h.state().session.active().expect("a document").doc.id;
    assert_eq!(h.state().save_dirs.get(&doc).map(std::path::PathBuf::as_path), Some(std::path::Path::new("/patterns")));
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}

/// The web answers a download name with no folder: the file is written under that name and no folder is remembered.
#[test]
fn export_selected_patterns_downloads_under_the_suggested_name() {
    let (mut h, files, written) = export_harness(None, false);
    gear_row(&mut h, "Export Selected Patterns…");
    assert_eq!(files.requests().pop().expect("the save picker is open").directory, None);
    files.answer(craft::host::Picked::Paths(vec![std::path::PathBuf::from("Untitled Patterns.pat")])).unwrap();
    h.state_mut().poll_file_dialog();
    assert_eq!(written.borrow().iter().map(|(path, _)| path.as_str()).collect::<Vec<_>>(), ["Untitled Patterns.pat"]);
    assert!(h.state().save_dirs.is_empty());
}

/// A control client can't reach the person's save dialog or its writer through the row.
#[test]
fn automation_cannot_export_through_the_save_dialog() {
    let (mut h, files, written) = export_harness(None, false);
    gear_row(&mut h, "Export Selected Patterns…");
    files.answer(craft::host::Picked::Paths(vec![std::path::PathBuf::from("chosen.pat")])).unwrap();
    h.state_mut().automation_input = true;
    h.state_mut().poll_file_dialog();
    h.state_mut().automation_input = false;
    assert!(written.borrow().is_empty());
}

/// An action recorded with Export Selected Patterns… plays back into the file that was picked: the step keeps the
/// destination, so playing it writes the file again.
#[test]
fn a_recorded_export_selected_patterns_step_rewrites_the_file() {
    let (mut h, files, _) = export_harness(None, false);
    let dir = std::env::temp_dir().join(format!("pc-pattern-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let chosen = dir.join("chosen.pat");
    gear_row(&mut h, "Export Selected Patterns…");
    files.answer(craft::host::Picked::Paths(vec![chosen.clone()])).unwrap();
    h.state_mut().poll_file_dialog();
    let step = {
        let steps: Vec<_> = h.state().session.journal.iter().filter(|(id, _)| id == "pattern.export").collect();
        let [(_, params)] = steps.as_slice() else { panic!("{} export steps", steps.len()) };
        params.clone()
    };
    assert_eq!(step["path"], chosen.to_string_lossy().as_ref());
    assert!(!chosen.exists(), "the app's writer stored the file, not the command");
    h.state_mut().session.execute("pattern.export", step).expect("the recorded step plays");
    let patterns = photocraft_io::pattern_map::read_pat(&std::fs::read(&chosen).expect("playback wrote the file")).expect("a .pat file");
    assert_eq!(patterns.iter().map(|pattern| pattern.id.as_str()).collect::<Vec<_>>(), ["tile-5"]);
    std::fs::remove_dir_all(dir).ok();
}

/// An export the writer refused wrote no file, so it is no step of a recording either.
#[test]
fn a_failed_export_selected_patterns_is_not_recorded() {
    let (mut h, files, _) = export_harness(None, true);
    gear_row(&mut h, "Export Selected Patterns…");
    files.answer(craft::host::Picked::Paths(vec![std::path::PathBuf::from("/patterns/chosen.pat")])).unwrap();
    h.state_mut().poll_file_dialog();
    assert!(h.state().ui.status_error, "the refusal is reported");
    assert!(!h.state().session.journal.iter().any(|(id, _)| id == "pattern.export"), "{:?}", h.state().session.journal);
}
