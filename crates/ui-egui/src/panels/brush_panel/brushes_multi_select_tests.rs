//! Ctrl/Cmd and Shift clicks select several presets in the Brushes panel, and Delete and a drag act on all of them
//! (#27161).

use craft::behavior::{GestureId, Mixed};
use craft::ui::patterns::presets::PresetView;
use craft::ui::runtime::frame::take_output;
use egui::accesskit::Role;
use egui::{Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};

type H = Harness<'static, Box<PhotocraftApp>>;

const VIEWS: [PresetView; 2] = [PresetView::List, PresetView::Grid];

fn kit(name: &str, group: &str) -> BrushPreset {
    BrushPreset { name: name.into(), brush: Default::default(), builtin: false, group: group.into(), folder: Vec::new(), captures: Default::default() }
}

/// The whole app over a document, with the Brushes panel in `view` listing `presets` (name and group).
fn app_with(view: PresetView, presets: &[(&str, &str)]) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150})).expect("a document");
    *app.session.tools.presets = Arc::new(presets.iter().map(|(name, group)| kit(name, group)).collect());
    app.session.tools.current_preset = None;
    app.ui.brushes_panel.view = view;
    app.run("window.panel.brushes", json!({})).expect("the Brushes panel shows");
    let mut h = app_harness(app);
    h.run_steps(4);
    h
}

/// Kit: Ink, Chalk, Pencil, Wash.
fn app(view: PresetView) -> H {
    app_with(view, &[("Ink", "Kit"), ("Chalk", "Kit"), ("Pencil", "Kit"), ("Wash", "Kit")])
}

fn names(h: &H) -> Vec<&str> {
    h.state().session.tools.presets.iter().map(|p| p.name.as_str()).collect()
}

/// The middle of the first row called `label`.
fn row(h: &H, label: &str) -> Pos2 {
    let panel = crate::panel_docking::probe::group_rect(h, "brushes").expect("the Brushes panel is drawn");
    h.query_all(egui_kittest::kittest::by().label(label))
        .map(|node| node.rect())
        .find(|rect| panel.contains(rect.center()))
        .unwrap_or_else(|| panic!("the Brushes panel lists {label}"))
        .center()
}

/// The presets shown selected, in the panel's order.
fn selected(h: &H) -> Vec<String> {
    h.query_all(egui_kittest::kittest::by())
        .filter(|node| node.accesskit_node().is_selected() == Some(true))
        .filter_map(|node| node.accesskit_node().label())
        .filter_map(|label| label.strip_suffix(", 20 px").map(str::to_owned))
        .collect()
}

fn click_at(h: &mut H, at: Pos2, button: PointerButton, modifiers: Modifiers) {
    h.event(egui::Event::ModifiersChanged(modifiers));
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button, pressed, modifiers });
        h.run_steps(1);
    }
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

fn click(h: &mut H, name: &str, modifiers: Modifiers) {
    let at = row(h, &format!("{name}, 20 px"));
    click_at(h, at, PointerButton::Primary, modifiers);
}

/// Right-clicks `name` and runs Delete from its menu.
fn menu_delete(h: &mut H, name: &str) {
    let at = row(h, &format!("{name}, 20 px"));
    click_at(h, at, PointerButton::Secondary, Modifiers::NONE);
    let item = h.get_by_role_and_label(Role::MenuItem, "Delete").rect().center();
    click_at(h, item, PointerButton::Primary, Modifiers::NONE);
}

fn ran(h: &H, id: &str) -> usize {
    h.state().session.journal.iter().filter(|(ran, _)| ran == id).count()
}

#[test]
fn modified_clicks_select_several_presets_and_load_none() {
    for view in VIEWS {
        let mut h = app(view);
        let states = h.state().session.active().expect("the document").history.past_len();
        click(&mut h, "Ink", Modifiers::NONE);
        click(&mut h, "Pencil", Modifiers::COMMAND);
        assert_eq!(selected(&h), ["Ink", "Pencil"], "{view:?}: a Ctrl click adds");
        click(&mut h, "Ink", Modifiers::COMMAND);
        assert_eq!(selected(&h), ["Pencil"], "{view:?}: a Ctrl click on a selected preset takes it out");

        click(&mut h, "Ink", Modifiers::NONE);
        click(&mut h, "Pencil", Modifiers::SHIFT);
        assert_eq!(selected(&h), ["Ink", "Chalk", "Pencil"], "{view:?}: a Shift click selects the range");
        assert_eq!(h.state().session.tools.current_preset.as_deref(), Some("Ink"), "{view:?}: the plain click's preset stays loaded");

        click(&mut h, "Wash", Modifiers::NONE);
        assert_eq!(selected(&h), ["Wash"], "{view:?}: a plain click selects one preset");
        assert_eq!(h.state().session.tools.current_preset.as_deref(), Some("Wash"), "{view:?}: and loads it");
        assert_eq!(h.state().session.active().expect("the document").history.past_len(), states, "{view:?}: no history state");
    }
}

/// The stroke takes much of a list row, so a modified click on it selects as one on the name does.
#[test]
fn modified_clicks_on_a_stroke_in_the_list_select_several_presets() {
    for (modifiers, both) in [(Modifiers::COMMAND, &["Ink", "Pencil"][..]), (Modifiers::SHIFT, &["Ink", "Chalk", "Pencil"][..])] {
        let mut h = app(PresetView::List);
        let left = crate::panel_docking::probe::group_rect(&h, "brushes").expect("the Brushes panel is drawn").left();
        for (name, modifiers) in [("Ink", Modifiers::NONE), ("Pencil", modifiers)] {
            let at = Pos2::new(left + 90.0, row(&h, &format!("{name}, 20 px")).y);
            click_at(&mut h, at, PointerButton::Primary, modifiers);
        }
        assert_eq!(selected(&h), both, "{modifiers:?}");
        assert_eq!(h.state().session.tools.current_preset.as_deref(), Some("Ink"), "{modifiers:?}: the plain click's preset stays loaded");
    }
}

#[test]
fn delete_on_a_selected_preset_asks_once_and_deletes_every_selected_one() {
    for view in VIEWS {
        for (answer, left) in [(Key::Escape, &["Ink", "Chalk", "Pencil", "Wash"][..]), (Key::Enter, &["Chalk", "Wash"][..])] {
            let mut h = app(view);
            click(&mut h, "Ink", Modifiers::NONE);
            click(&mut h, "Pencil", Modifiers::COMMAND);
            menu_delete(&mut h, "Pencil");
            assert_eq!(names(&h).len(), 4, "{view:?}: nothing goes before the answer");
            let dialog = h.get_by_role_and_label(Role::Dialog, "Delete Brush Presets");
            assert!(dialog.query_by_label_contains("2 selected brush presets").is_some(), "{view:?}: the question says how many");
            tap(&mut h, answer, Modifiers::NONE);
            assert!(h.state().framework.dialogs.is_empty(), "{view:?}: one question for all");
            assert_eq!(names(&h), left, "{view:?}: {answer:?}");
        }
    }
}

#[test]
fn a_right_click_beside_the_selection_acts_on_that_preset_alone() {
    let mut h = app(PresetView::List);
    click(&mut h, "Ink", Modifiers::NONE);
    click(&mut h, "Chalk", Modifiers::COMMAND);
    menu_delete(&mut h, "Wash");
    assert_eq!(names(&h), ["Ink", "Chalk", "Pencil"], "only the preset the menu was opened on goes, with no question");
}

#[test]
fn the_footer_deletes_every_selected_preset() {
    let mut h = app(PresetView::List);
    click(&mut h, "Chalk", Modifiers::NONE);
    click(&mut h, "Wash", Modifiers::SHIFT);
    let at = row(&h, "Delete");
    click_at(&mut h, at, PointerButton::Primary, Modifiers::NONE);
    tap(&mut h, Key::Enter, Modifiers::NONE);
    assert_eq!(names(&h), ["Ink"]);
}

#[test]
fn deleting_presets_that_share_a_name_keeps_the_ones_not_selected() {
    let mut h = app_with(PresetView::List, &[("Twin", "One"), ("Twin", "Two"), ("Twin", "Three"), ("Ink", "Three")]);
    let rows = twins(&h);
    click_at(&mut h, rows[0], PointerButton::Primary, Modifiers::NONE);
    click_at(&mut h, rows[1], PointerButton::Primary, Modifiers::COMMAND);
    let at = row(&h, "Delete");
    click_at(&mut h, at, PointerButton::Primary, Modifiers::NONE);
    tap(&mut h, Key::Enter, Modifiers::NONE);
    let left: Vec<_> = h.state().session.tools.presets.iter().map(|p| (p.name.as_str(), p.group.as_str())).collect();
    assert_eq!(left, [("Twin", "Three"), ("Ink", "Three")]);
}

#[test]
fn select_all_with_the_panel_focused_stays_the_documents() {
    let mut h = app(PresetView::List);
    click(&mut h, "Ink", Modifiers::NONE);
    tap(&mut h, Key::A, Modifiers::COMMAND);
    assert_eq!(selected(&h), ["Ink"]);
    assert!(h.state().session.active().expect("the document").doc.selection.is_some(), "Select All selects the canvas");
}

/// Drags the preset row at `from` to `to`.
fn drag(h: &mut H, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.run_steps(2);
    h.drag_at(from);
    h.run_steps(2);
    for k in 1..=4 {
        h.hover_at(from + (to - from) * (k as f32 / 4.0));
        h.run_steps(2);
    }
    h.drop_at(to);
    h.run_steps(4);
}

/// Gives each preset a spacing of its own, its place in the library, which tells namesakes apart wherever they go.
fn mark(h: &mut H) {
    for (n, p) in Arc::make_mut(&mut *h.state_mut().session.tools.presets).iter_mut().enumerate() {
        p.brush.spacing = 1.0 + n as f32;
    }
    h.run_steps(4);
}

/// The marks of the presets in `group` that [`mark`] gave them, in the panel's order.
fn marks(h: &H, group: &str) -> Vec<usize> {
    let presets = h.state().session.tools.presets.as_slice();
    panel_layout(presets).into_iter().map(|i| &presets[i]).filter(|p| p.group == group).map(|p| p.brush.spacing as usize - 1).collect()
}

/// Selects the first two of three presets called Twin, each in a group of its own.
fn two_twins_of_three() -> H {
    let mut h = app_with(PresetView::List, &[("Twin", "One"), ("Twin", "Two"), ("Twin", "Three")]);
    mark(&mut h);
    let twins = twins(&h);
    click_at(&mut h, twins[0], PointerButton::Primary, Modifiers::NONE);
    click_at(&mut h, twins[1], PointerButton::Primary, Modifiers::COMMAND);
    h
}

/// The rows called Twin, from the top.
fn twins(h: &H) -> Vec<Pos2> {
    let mut twins: Vec<Pos2> = h.query_all_by_label("Twin, 20 px").map(|node| node.rect().center()).collect();
    twins.sort_by(|a, b| a.y.total_cmp(&b.y));
    twins
}

fn footer_delete(h: &mut H) {
    let at = row(h, "Delete");
    click_at(h, at, PointerButton::Primary, Modifiers::NONE);
    tap(h, Key::Enter, Modifiers::NONE);
}

#[test]
fn delete_after_a_drag_past_a_namesake_deletes_the_dragged_presets() {
    let mut h = two_twins_of_three();
    let rows = twins(&h);
    drag(&mut h, rows[1], rows[2] + egui::vec2(0.0, 8.0));
    assert_eq!(marks(&h, "Three"), [2, 0, 1], "the dragged ones follow the one they were dropped after");
    assert_eq!(selected(&h).len(), 2, "both stay selected");
    footer_delete(&mut h);
    let left: Vec<usize> = ["One", "Two", "Three"].iter().flat_map(|group| marks(&h, group)).collect();
    assert_eq!(left, [2], "the one that was not selected is left");
}

/// The control channel's edits, a group's move and a namesake's deletion, change occurrences as a drag does.
#[test]
fn delete_after_a_library_edit_deletes_the_selected_presets() {
    for (id, params, left) in [
        ("brush.presets.moveGroup", json!({"group": "Three", "index": 0}), &[2][..]),
        ("brush.presets.delete", json!({"name": "Twin"}), &[2][..]),
        ("brush.presets.move", json!({"name": "Twin", "occurrence": 2, "group": "One", "index": 0}), &[2][..]),
    ] {
        let mut h = two_twins_of_three();
        h.state_mut().run(id, params).expect("the edit runs");
        h.run_steps(4);
        footer_delete(&mut h);
        let kept: Vec<usize> = ["One", "Two", "Three"].iter().flat_map(|group| marks(&h, group)).collect();
        assert_eq!(kept, left, "{id}");
    }
}

/// A preset selected without being loaded is in no recent row, and still stays selected under its new name.
#[test]
fn a_preset_renamed_outside_the_panel_stays_selected() {
    for (id, params) in [
        ("brush.presets.rename", json!({"name": "Pencil", "newName": "Graphite"})),
        ("edit.presets.presetManager", json!({"kind": "brushes", "action": "rename", "name": "Pencil", "newName": "Graphite"})),
    ] {
        let mut h = app(PresetView::List);
        click(&mut h, "Ink", Modifiers::NONE);
        click(&mut h, "Pencil", Modifiers::COMMAND);
        h.state_mut().run(id, params).expect("the rename runs");
        h.run_steps(4);
        assert_eq!(selected(&h), ["Ink", "Graphite"], "{id}");
    }
}

#[test]
fn a_drag_of_several_selected_presets_moves_them_all_in_order() {
    let mut h = app_with(PresetView::List, &[("Ink", "Kit"), ("Chalk", "Kit"), ("Pencil", "Kit"), ("Twin", "Kit"), ("Twin", "Dry"), ("Rake", "Dry")]);
    mark(&mut h);
    click(&mut h, "Chalk", Modifiers::NONE);
    click(&mut h, "Twin", Modifiers::SHIFT);
    assert_eq!(selected(&h), ["Chalk", "Pencil", "Twin"]);
    let (from, to) = (row(&h, "Pencil, 20 px"), row(&h, "Dry, 2 presets"));
    drag(&mut h, from, to);
    assert_eq!(marks(&h, "Dry"), [1, 2, 3, 4, 5], "the Twin from Kit comes before the one that was there");
    let presets = h.state().session.tools.presets.as_slice();
    let dry: Vec<_> = panel_layout(presets).into_iter().map(|i| &presets[i]).filter(|p| p.group == "Dry").map(|p| p.name.as_str()).collect();
    assert_eq!(dry, ["Chalk", "Pencil", "Twin", "Twin", "Rake"], "the dragged presets lead the group, in their order");
    assert_eq!(ran(&h, "brush.presets.move"), 3, "one move for each");
}

/// Inside one group each move shifts the places of the presets around it: dragged down, those still to move sit above
/// the ones already moved; dragged up, below them.
#[test]
fn a_drag_of_several_presets_within_one_group_keeps_their_order() {
    let presets = ["Ink", "Chalk", "Pencil", "Wash", "Rake", "Sponge"].map(|name| (name, "Kit"));
    for (picked, after, order) in [
        (["Ink", "Chalk", "Pencil"], "Rake", [3, 4, 0, 1, 2, 5]),
        (["Wash", "Rake", "Sponge"], "Ink", [0, 3, 4, 5, 1, 2]),
        // Some above the drop and some below it.
        (["Ink", "Pencil", "Sponge"], "Wash", [1, 3, 0, 2, 5, 4]),
    ] {
        let mut h = app_with(PresetView::List, &presets);
        mark(&mut h);
        click(&mut h, picked[0], Modifiers::NONE);
        click(&mut h, picked[1], Modifiers::COMMAND);
        click(&mut h, picked[2], Modifiers::COMMAND);
        let from = row(&h, &format!("{}, 20 px", picked[1]));
        let to = row(&h, &format!("{after}, 20 px")) + egui::vec2(0.0, 8.0);
        drag(&mut h, from, to);
        assert_eq!(marks(&h, "Kit"), order, "{picked:?} after {after}");
        assert_eq!(selected(&h), picked, "{picked:?} after {after}: they stay selected");
        assert_eq!(ran(&h, "brush.presets.move"), 3, "{picked:?} after {after}: one move for each");
    }
}

/// Position and name of the last one alone would hide that the others moved too.
#[test]
fn a_move_of_several_presets_announces_how_many_and_where() {
    let mut h = app_with(PresetView::List, &[("Ink", "Kit"), ("Chalk", "Kit"), ("Rake", "Dry")]);
    let folder = |group: &str| BrushKey::Folder { group: group.into(), folder: Vec::new() };
    let keys = vec![BrushKey::preset("Ink", 0), BrushKey::preset("Chalk", 0)];
    let rows = [folder("Kit"), keys[0].clone(), keys[1].clone(), folder("Dry"), BrushKey::preset("Rake", 0)];
    let mv = ReorderMove::new(keys[0].clone(), keys, 2, false).in_group(Some(folder("Dry")));
    let _ = take_output(&h.ctx);
    apply_event(h.state_mut(), PresetEvent::Reorder(EditEvent::commit(GestureId::new(1), Mixed::Same(mv.clone()), mv)), &rows).expect("the presets move");
    let said = take_output(&h.ctx).announcements;
    assert!(names(&h).len() == 3 && h.state().session.tools.presets.iter().all(|p| p.group == "Dry"), "both moved");
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("2 brush presets") && said[0].contains("Dry"), "{said:?}");
}

/// The engine refuses a preset without a name, so the second move fails.
#[test]
fn a_move_that_stops_part_way_says_how_many_presets_moved() {
    let mut h = app_with(PresetView::List, &[("Ink", "Kit"), ("", "Kit"), ("Rake", "Dry")]);
    let folder = |group: &str| BrushKey::Folder { group: group.into(), folder: Vec::new() };
    let keys = vec![BrushKey::preset("Ink", 0), BrushKey::preset("", 0)];
    let rows = [folder("Kit"), keys[0].clone(), keys[1].clone(), folder("Dry"), BrushKey::preset("Rake", 0)];
    let mv = ReorderMove::new(keys[0].clone(), keys, 2, false).in_group(Some(folder("Dry")));
    let _ = take_output(&h.ctx);
    let moved = apply_event(h.state_mut(), PresetEvent::Reorder(EditEvent::commit(GestureId::new(1), Mixed::Same(mv.clone()), mv)), &rows);
    assert!(moved.is_err(), "the second move is refused");
    let said = take_output(&h.ctx).announcements;
    assert!(said.len() == 1 && said[0].contains("1 brush preset moved"), "{said:?}");
    let status = &h.state().ui.status;
    assert!(status.contains("1 brush preset was moved"), "{status}");
}

/// The engine refuses a preset without a name, so the second deletion fails.
#[test]
fn a_deletion_that_stops_part_way_says_how_many_presets_went() {
    let mut h = app_with(PresetView::List, &[("Ink", "Kit"), ("", "Kit"), ("Wash", "Kit")]);
    let keys = ["Ink", ""].map(|name| BrushKey::preset(name, 0)).to_vec();
    crate::dialogs::delete_brush_group_alert::ask_presets(h.state_mut(), keys);
    h.run_steps(4);
    tap(&mut h, Key::Enter, Modifiers::NONE);
    assert_eq!(names(&h), ["", "Wash"]);
    let ui = &h.state().ui;
    assert!(ui.status_error && ui.status.contains("1 brush preset was deleted"), "{}", ui.status);
}

/// Kit holds Ink and the folder Dry with Chalk, Pencil and Wash; Other holds Rake.
fn app_with_a_folder() -> H {
    let mut h = app_with(PresetView::List, &[("Ink", "Kit"), ("Chalk", "Kit"), ("Pencil", "Kit"), ("Wash", "Kit"), ("Rake", "Other")]);
    for p in Arc::make_mut(&mut *h.state_mut().session.tools.presets).iter_mut().filter(|p| p.group == "Kit" && p.name != "Ink") {
        p.folder = vec!["Dry".into()];
    }
    h.run_steps(4);
    h
}

fn folder_row(group: &str, folder: &[&str]) -> BrushKey {
    BrushKey::Folder { group: group.into(), folder: folder.iter().map(|part| (*part).to_owned()).collect() }
}

/// The rows of [`app_with_a_folder`] in the panel's order.
fn folder_rows() -> Vec<BrushKey> {
    let mut rows = vec![folder_row("Kit", &[]), BrushKey::preset("Ink", 0), folder_row("Kit", &["Dry"])];
    rows.extend(["Chalk", "Pencil", "Wash"].map(|name| BrushKey::preset(name, 0)));
    rows.extend([folder_row("Other", &[]), BrushKey::preset("Rake", 0)]);
    rows
}

/// A Shift range from Ink across the header of Dry to Chalk holds the header too. The bin asks about the two presets
/// only: the folder and the presets in it that were not selected stay, whatever the answer.
#[test]
fn a_range_across_a_folders_header_deletes_only_the_selected_presets() {
    for (answer, left) in [(Key::Escape, &["Ink", "Chalk", "Pencil", "Wash", "Rake"][..]), (Key::Enter, &["Pencil", "Wash", "Rake"][..])] {
        let mut h = app_with_a_folder();
        let picks = vec![
            BrushPick::List(PresetEvent::Delete(BrushKey::preset("Ink", 0))),
            BrushPick::List(PresetEvent::Delete(folder_row("Kit", &["Dry"]))),
            BrushPick::List(PresetEvent::Delete(BrushKey::preset("Chalk", 0))),
        ];
        run_picks(h.state_mut(), picks, &folder_rows());
        h.run_steps(4);
        assert_eq!(names(&h).len(), 5, "nothing goes before the answer");
        let dialog = h.get_by_role_and_label(Role::Dialog, "Delete Brush Presets");
        assert!(dialog.query_by_label_contains("2 selected brush presets").is_some(), "the question names the presets");
        tap(&mut h, answer, Modifiers::NONE);
        assert!(h.state().framework.dialogs.is_empty(), "{answer:?}: one question only");
        assert_eq!(names(&h), left, "{answer:?}");
    }
}

/// Dragging that range onto another group moves the presets of the range and leaves the folder's other presets.
#[test]
fn a_drag_of_a_range_across_a_folders_header_moves_its_presets() {
    let mut h = app_with_a_folder();
    let keys = vec![BrushKey::preset("Ink", 0), folder_row("Kit", &["Dry"]), BrushKey::preset("Chalk", 0)];
    let mv = ReorderMove::new(keys[0].clone(), keys, 2, false).in_group(Some(folder_row("Other", &[])));
    apply_event(h.state_mut(), PresetEvent::Reorder(EditEvent::commit(GestureId::new(1), Mixed::Same(mv.clone()), mv)), &folder_rows())
        .expect("the presets move");
    let place = |name: &str| h.state().session.tools.presets.iter().find(|p| p.name == name).map(|p| (p.group.clone(), p.folder.clone())).expect("the preset");
    assert_eq!(place("Ink"), ("Other".to_owned(), Vec::new()));
    assert_eq!(place("Chalk"), ("Other".to_owned(), Vec::new()));
    for name in ["Pencil", "Wash"] {
        assert_eq!(place(name), ("Kit".to_owned(), vec!["Dry".to_owned()]), "{name} stays in the folder");
    }
}

/// Every row shown selected, headers included, in the panel's order.
fn selected_rows(h: &H) -> Vec<String> {
    h.query_all(egui_kittest::kittest::by())
        .filter(|node| node.accesskit_node().is_selected() == Some(true))
        .filter_map(|node| node.accesskit_node().label())
        .collect()
}

/// A Shift click from a preset to a preset across a folder's header selects the presets alone, as before headers could
/// be selected: the bin asks about them, Cancel keeps everything, and the range drags onto a preset row as it does
/// onto a header.
#[test]
fn a_shift_range_across_a_folders_header_leaves_the_header_unselected() {
    let mut h = app_with_a_folder();
    click(&mut h, "Ink", Modifiers::NONE);
    click(&mut h, "Chalk", Modifiers::SHIFT);
    let rows = selected_rows(&h);
    assert!(!rows.iter().any(|label| label.starts_with("Dry") || label.starts_with("Kit")), "{rows:?}: no header");
    assert_eq!(selected(&h), ["Ink", "Chalk"]);

    let at = row(&h, "Delete");
    click_at(&mut h, at, PointerButton::Primary, Modifiers::NONE);
    let dialog = h.get_by_role_and_label(Role::Dialog, "Delete Brush Presets");
    assert!(dialog.query_by_label_contains("2 selected brush presets").is_some(), "the question names the presets");
    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert_eq!(names(&h).len(), 5, "Cancel keeps every preset");
    assert!(h.state().framework.dialogs.is_empty(), "one question only");

    let (from, to) = (row(&h, "Ink, 20 px"), row(&h, "Rake, 20 px"));
    drag(&mut h, from, to);
    let place = |name: &str| h.state().session.tools.presets.iter().find(|p| p.name == name).map(|p| (p.group.clone(), p.folder.clone())).expect("the preset");
    for name in ["Ink", "Chalk"] {
        assert_eq!(place(name), ("Other".to_owned(), Vec::new()), "{name} moved beside Rake");
    }
    for name in ["Pencil", "Wash"] {
        assert_eq!(place(name), ("Kit".to_owned(), vec!["Dry".to_owned()]), "{name} stays in the folder");
    }
}

/// A range that grows over a header step by step, by the mouse or the arrow keys, ends on the presets alone: the
/// header it paused on is not a pick of it, so the range drags onto a preset row as one made in a single click does.
#[test]
fn a_range_extended_over_a_folders_header_step_by_step_leaves_the_header_unselected() {
    for by_keys in [false, true] {
        let mut h = app_with_a_folder();
        click(&mut h, "Ink", Modifiers::NONE);
        if by_keys {
            tap(&mut h, Key::ArrowDown, Modifiers::SHIFT);
        } else {
            let at = row(&h, "Dry, 3 presets");
            click_at(&mut h, at, PointerButton::Primary, Modifiers::SHIFT);
        }
        let rows = selected_rows(&h);
        assert!(rows.iter().any(|label| label.starts_with("Dry")), "by keys {by_keys}: the range ends on the header: {rows:?}");
        if by_keys {
            tap(&mut h, Key::ArrowDown, Modifiers::SHIFT);
        } else {
            click(&mut h, "Chalk", Modifiers::SHIFT);
        }
        let rows = selected_rows(&h);
        assert!(!rows.iter().any(|label| label.starts_with("Dry") || label.starts_with("Kit")), "by keys {by_keys}: no header: {rows:?}");
        assert_eq!(selected(&h), ["Ink", "Chalk"], "by keys {by_keys}");

        let (from, to) = (row(&h, "Ink, 20 px"), row(&h, "Rake, 20 px"));
        drag(&mut h, from, to);
        let place = |name: &str| h.state().session.tools.presets.iter().find(|p| p.name == name).map(|p| p.group.clone()).expect("the preset");
        for name in ["Ink", "Chalk"] {
            assert_eq!(place(name), "Other", "by keys {by_keys}: {name} moved beside Rake");
        }
    }
}

/// A Shift range from Ink over the header of Dry to the header of Other holds both headers and the presets of Dry. A
/// later range to a preset (Chalk by the mouse, Rake by Shift+Down) takes both headers out again, and Dry stays clear
/// of the selection, so a drag of the range is a drag of presets.
#[test]
fn a_range_over_two_headers_leaves_no_header_selected_once_it_reaches_a_preset() {
    for by_keys in [false, true] {
        let mut h = app_with_a_folder();
        click(&mut h, "Ink", Modifiers::NONE);
        if by_keys {
            for _ in 0..5 {
                tap(&mut h, Key::ArrowDown, Modifiers::SHIFT);
            }
        } else {
            let at = row(&h, "Other, 1 preset");
            click_at(&mut h, at, PointerButton::Primary, Modifiers::SHIFT);
        }
        let rows = selected_rows(&h);
        assert!(rows.iter().any(|label| label.starts_with("Other")), "by keys {by_keys}: the range ends on the header: {rows:?}");
        if by_keys {
            tap(&mut h, Key::ArrowDown, Modifiers::SHIFT);
        } else {
            click(&mut h, "Chalk", Modifiers::SHIFT);
        }
        let rows = selected_rows(&h);
        assert!(!rows.iter().any(|label| label.starts_with("Dry") || label.starts_with("Other")), "by keys {by_keys}: no header: {rows:?}");
        let names = selected(&h);
        assert!(names.iter().all(|name| ["Ink", "Chalk", "Pencil", "Wash", "Rake"].contains(&name.as_str())), "by keys {by_keys}: {names:?}");
        assert_eq!(h.state().session.tools.presets.len(), 5);
    }
}
