//! #29184: the Clipping Path dialog chooses its path. Path lists None and every saved path; the dialog opens on the
//! clipping path, else on the targeted saved path, else on None; None removes the clipping path.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use super::tests::{dialog_open, hosted, open_here, try_confirm_hosted};
use super::{NO_PATH, choose, pen_dialogs};
use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn set_path(app: &mut PhotocraftApp, name: &str, saved: bool, closed: bool, knots: serde_json::Value) {
    app.run("path.set", json!({"name": name, "saved": saved, "path": {"subpaths": [{"closed": closed, "knots": knots}]}})).unwrap();
}

/// 400 x 300 with the saved paths Rect, Ellipse, Open and Two, and a Work Path. Nothing is targeted, and the Work Path
/// is put away.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    set_path(&mut app, "Rect", true, true, json!([[100, 100], [300, 100], [300, 200], [100, 200]]));
    set_path(&mut app, "Ellipse", true, true, json!([[200, 50], [300, 150], [200, 250], [100, 150]]));
    set_path(&mut app, "Open", true, false, json!([[20, 280], [380, 280]]));
    set_path(&mut app, "Two", true, true, json!([[320, 20], [380, 20], [380, 80], [320, 80]]));
    set_path(&mut app, "work", false, true, json!([[10, 10], [60, 10], [60, 60]]));
    app.ui.tool = Tool::PathSelection;
    target(&mut app, None);
    app
}

/// Targets the Paths panel row `name` ("work" is the Work Path), or nothing.
fn target(app: &mut PhotocraftApp, name: Option<&str>) {
    match name {
        Some(name) => app.ui.selected_path = Some(name.into()),
        None => {
            app.ui.selected_path = None;
            crate::vector_ui::deselect_loaded_path(app, "work");
        }
    }
    assert_eq!(crate::vector_ui::active_path_name(app).as_deref(), name, "the targeted path");
}

/// The document's clipping path and its flatness.
fn clip(app: &PhotocraftApp) -> Option<(String, f32)> {
    app.session.active().unwrap().doc.clipping_path.as_ref().map(|c| (c.name.clone(), c.flatness))
}

fn set_clip(app: &mut PhotocraftApp, name: &str, flatness: f64) {
    app.run("path.clippingPath.set", json!({"name": name, "flatness": flatness})).unwrap();
}

fn steps(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries().iter().map(|e| e.to_string()).collect()
}

/// Right-clicks with the Path Selection tool and chooses Clipping Path….
fn choose_row(app: &mut PhotocraftApp, tool: Tool) {
    app.ui.tool = tool;
    assert!(open_here(app, tool, [350.0, 250.0]));
    let ctx = app.ctx().clone();
    choose(app, &ctx, "path.clippingPath.set");
}

/// The path the open dialog shows: the empty string is None.
fn shown_path(app: &mut PhotocraftApp) -> String {
    hosted(app).fields().text("path").expect("the dialog has a Path row").to_string()
}

/// The dialog the menu row opens, and what its Path row shows.
fn opened_on(app: &mut PhotocraftApp) -> String {
    choose_row(app, Tool::PathSelection);
    assert!(dialog_open(app), "Clipping Path… opened its dialog: {}", app.ui.status);
    shown_path(app)
}

fn draw(ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>) {
    crate::dialogs::run(app, ui);
}

/// The drawn dialog, opened from the Path Selection tool's menu.
fn dialog(mut app: Box<PhotocraftApp>) -> H {
    choose_row(&mut app, Tool::PathSelection);
    assert!(dialog_open(&app), "Clipping Path… opened its dialog: {}", app.ui.status);
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).with_context(ctx).build_ui_state(draw, app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn path_list<'h>(h: &'h H) -> egui_kittest::Node<'h> {
    h.query_all_by_role(Role::ComboBox).next().expect("the Path dropdown")
}

/// Picks the entry `label` of the Path dropdown.
fn pick(h: &mut H, label: &str) {
    path_list(h).click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ListBoxOption, label).click();
    h.run_steps(4);
}

/// The Flatness field: whether it takes input, and the text it shows.
fn flatness_field(h: &H) -> (bool, String) {
    let fields: Vec<_> = h.query_all_by_label("Flatness").filter(|n| matches!(n.accesskit_node().role(), Role::SpinButton | Role::TextInput)).collect();
    assert_eq!(fields.len(), 1, "one Flatness field is shown");
    let node = fields[0].accesskit_node();
    (!node.is_disabled(), node.value().unwrap_or_default())
}

fn ok(h: &mut H) {
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(!dialog_open(h.state()), "OK closed the dialog: {}", h.state().ui.status);
}

/// Opens the dialog again on the running app.
fn reopen(h: &mut H) {
    choose_row(h.state_mut(), Tool::PathSelection);
    assert!(dialog_open(h.state()));
    h.run_steps(4);
}

#[test]
fn the_path_list_is_none_then_every_saved_path_in_panel_order() {
    let mut h = dialog(app());
    assert!(h.state().session.active().unwrap().doc.work_path.is_some(), "the document has a Work Path");
    path_list(&h).click();
    h.run_steps(4);
    let mut options: Vec<(f32, String)> =
        h.query_all_by_role(Role::ListBoxOption).map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default())).collect();
    options.sort_by(|a, b| a.0.total_cmp(&b.0));
    let labels: Vec<&str> = options.iter().map(|(_, label)| label.as_str()).collect();
    assert_eq!(labels, ["None", "Rect", "Ellipse", "Open", "Two"]);
}

#[test]
fn it_opens_on_the_clipping_path_even_when_another_path_is_targeted() {
    let mut app = app();
    set_clip(&mut app, "Rect", 3.0);
    target(&mut app, Some("Ellipse"));
    let h = dialog(app);
    assert_eq!(path_list(&h).accesskit_node().value().as_deref(), Some("Rect"));
    assert_eq!(flatness_field(&h), (true, "3".into()), "the clipping path's flatness");
}

#[test]
fn without_a_clipping_path_it_opens_on_the_targeted_saved_path() {
    let mut app = app();
    target(&mut app, Some("Ellipse"));
    let h = dialog(app);
    assert_eq!(path_list(&h).accesskit_node().value().as_deref(), Some("Ellipse"));
    assert!(flatness_field(&h).0, "Flatness takes input");
}

#[test]
fn with_nothing_or_the_work_path_targeted_it_opens_on_none() {
    for targeted in [None, Some("work")] {
        let mut app = app();
        target(&mut app, targeted);
        let h = dialog(app);
        assert_eq!(path_list(&h).accesskit_node().value().as_deref(), Some("None"), "{targeted:?}");
        assert_eq!(flatness_field(&h), (false, String::new()), "{targeted:?}: Flatness is greyed and blank");
    }
}

#[test]
fn path_selection_menu_without_a_targeted_path_opens_the_dialog_on_none() {
    let mut app = app();
    assert_eq!(opened_on(&mut app), "");
    assert!(!app.ui.status_error, "no error: {}", app.ui.status);
    let ctx = app.ctx().clone();
    try_confirm_hosted(&mut app, &ctx).expect("OK with None is accepted");
    assert_eq!(clip(&app), None);
}

#[test]
fn path_selection_menu_with_the_work_path_targeted_opens_on_none_and_ok_succeeds() {
    let mut app = app();
    target(&mut app, Some("work"));
    assert_eq!(opened_on(&mut app), "");
    let ctx = app.ctx().clone();
    try_confirm_hosted(&mut app, &ctx).expect("OK never fails with `no saved path named \"work\"`");
    assert_eq!(clip(&app), None);
    assert!(!app.ui.status_error, "no error: {}", app.ui.status);

    // With a clipping path it opens on that one, and OK keeps it.
    set_clip(&mut app, "Two", 4.0);
    assert_eq!(opened_on(&mut app), "Two");
    try_confirm_hosted(&mut app, &ctx).expect("OK is accepted");
    assert_eq!(clip(&app), Some(("Two".into(), 4.0)));
}

/// The Pen's row opens the same dialog with no path targeted (#27723 showed an error there). The row is live there
/// only without a Work Path, as before.
#[test]
fn the_pens_menu_without_a_targeted_path_opens_the_dialog_on_none() {
    let mut app = app();
    app.run("path.delete", json!({"name": "work"})).unwrap();
    choose_row(&mut app, Tool::Pen);
    assert!(dialog_open(&app), "{}", app.ui.status);
    assert_eq!(shown_path(&mut app), "");
}

#[test]
fn choosing_none_greys_and_blanks_flatness_and_a_path_brings_8_back() {
    let mut app = app();
    set_clip(&mut app, "Rect", 8.0);
    let mut h = dialog(app);
    assert_eq!(flatness_field(&h), (true, "8".into()));
    pick(&mut h, "None");
    assert_eq!(flatness_field(&h), (false, String::new()), "None greys and blanks Flatness");
    pick(&mut h, "Rect");
    assert_eq!(flatness_field(&h), (true, "8".into()), "the number is back");
    pick(&mut h, "Ellipse");
    assert_eq!(flatness_field(&h), (true, "8".into()), "another path keeps the number");
    ok(&mut h);
    assert_eq!(clip(h.state()), Some(("Ellipse".into(), 8.0)));
}

#[test]
fn ok_with_none_removes_the_clipping_path_as_clipping_path() {
    let mut app = app();
    set_clip(&mut app, "Rect", 8.0);
    let mut h = dialog(app);
    let before = steps(h.state());
    pick(&mut h, "None");
    ok(&mut h);
    assert_eq!(clip(h.state()), None);
    let after = steps(h.state());
    assert_eq!(after.len(), before.len() + 1, "one step: {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Clipping Path"));
}

#[test]
fn ok_with_none_and_no_clipping_path_adds_clipping_path_without_an_error() {
    let mut h = dialog(app());
    let before = steps(h.state());
    ok(&mut h);
    assert_eq!(clip(h.state()), None);
    assert!(!h.state().ui.status_error, "no error: {}", h.state().ui.status);
    let after = steps(h.state());
    assert_eq!(after.len(), before.len() + 1, "OK without a change adds the state: {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Clipping Path"));
}

#[test]
fn ok_with_another_path_moves_the_clipping_path() {
    let mut app = app();
    set_clip(&mut app, "Rect", 8.0);
    let mut h = dialog(app);
    pick(&mut h, "Two");
    ok(&mut h);
    assert_eq!(clip(h.state()), Some(("Two".into(), 8.0)), "Two clips now, and Rect is a normal path again");
    assert_eq!(h.state().session.active().unwrap().doc.paths.len(), 4, "every path is still there");

    // OK without a change adds a Clipping Path state too.
    let before = steps(h.state());
    reopen(&mut h);
    ok(&mut h);
    let after = steps(h.state());
    assert_eq!(clip(h.state()), Some(("Two".into(), 8.0)));
    assert_eq!((after.len(), after.last().map(String::as_str)), (before.len() + 1, Some("Clipping Path")));
}

#[test]
fn undo_after_set_change_and_remove_restores_the_previous_clipping_path_and_flatness() {
    let mut app = app();
    target(&mut app, Some("Rect"));
    let mut h = dialog(app);
    // Set: Rect at the 0 the dialog opens with.
    ok(&mut h);
    assert_eq!(clip(h.state()), Some(("Rect".into(), 0.0)));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(clip(h.state()), None, "Undo after a set");

    set_clip(h.state_mut(), "Rect", 8.0);
    // Change: to Ellipse.
    reopen(&mut h);
    pick(&mut h, "Ellipse");
    ok(&mut h);
    assert_eq!(clip(h.state()), Some(("Ellipse".into(), 8.0)));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(clip(h.state()), Some(("Rect".into(), 8.0)), "Undo after a change");

    // Remove.
    reopen(&mut h);
    pick(&mut h, "None");
    ok(&mut h);
    assert_eq!(clip(h.state()), None);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(clip(h.state()), Some(("Rect".into(), 8.0)), "Undo after a remove");
}

#[test]
fn paths_named_none_work_and_layer_can_be_chosen() {
    for name in ["None", "work", "layer"] {
        let mut app = app();
        // No command names a saved path "work"; an opened file can. The path gets its name in the document, as there.
        set_path(&mut app, "Last", true, true, json!([[30, 30], [90, 30], [90, 90]]));
        let doc = std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
        doc.paths.last_mut().unwrap().name = name.into();
        target(&mut app, None);
        let mut h = dialog(app);
        // The saved path is the last entry; the None entry is the first.
        path_list(&h).click();
        h.run_steps(4);
        let last = h.query_all_by_role(Role::ListBoxOption).max_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).expect("the list is open");
        assert_eq!(last.accesskit_node().label().as_deref(), Some(name));
        last.click();
        h.run_steps(4);
        assert!(flatness_field(&h).0, "{name}: a path, so Flatness takes input");
        ok(&mut h);
        assert_eq!(clip(h.state()).map(|c| c.0).as_deref(), Some(name), "{name} is the clipping path");

        // The None entry still removes it.
        reopen(&mut h);
        path_list(&h).click();
        h.run_steps(4);
        let first = h.query_all_by_role(Role::ListBoxOption).min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).expect("the list is open");
        first.click();
        h.run_steps(4);
        ok(&mut h);
        assert_eq!(clip(h.state()), None, "{name}: None removes it");
    }
}

#[test]
fn cancel_changes_nothing_and_adds_no_state() {
    let mut app = app();
    set_clip(&mut app, "Rect", 8.0);
    let mut h = dialog(app);
    let before = steps(h.state());
    pick(&mut h, "None");
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!dialog_open(h.state()));
    assert_eq!(clip(h.state()), Some(("Rect".into(), 8.0)));
    assert_eq!(steps(h.state()), before);
}

/// Not measured, so as before: a shape layer's own path targeted opens no dialog.
#[test]
fn a_targeted_shape_layers_path_still_opens_no_dialog() {
    let mut app = app();
    app.run("shape.create", json!({"kind": "rect", "rect": [20, 20, 80, 80], "fill": "#2050c0"})).unwrap();
    app.ui.selected_path = None;
    assert_eq!(crate::vector_ui::active_path_name(&app).as_deref(), Some("layer"));
    choose_row(&mut app, Tool::PathSelection);
    assert_eq!((app.ui.status_error, app.ui.status.as_str()), (true, NO_PATH));
    assert!(!dialog_open(&app));
}

/// The Paths panel's opener keeps its signature: it opens on the path it names when that is a saved one.
#[test]
fn the_named_opener_starts_on_a_saved_path_and_on_none_for_the_work_path() {
    for (name, shown) in [("Open", "Open"), ("work", ""), ("", ""), ("gone", "")] {
        let mut app = app();
        pen_dialogs::open(&mut app, "path.clippingPath.set", name);
        assert_eq!(shown_path(&mut app), shown, "{name:?}");
    }
}

/// `path.clippingPath.clear` never fails for want of a clipping path: it adds its Clipping Path step either way.
/// Params it does not take are refused before it runs, with an error and no step.
#[test]
fn the_clear_command_needs_no_clipping_path_and_refuses_junk_params_without_a_step() {
    let mut cleared = app();
    set_clip(&mut cleared, "Rect", 2.0);
    for removes in [true, false] {
        let before = steps(&cleared).len();
        cleared.run("path.clippingPath.clear", json!({})).unwrap_or_else(|e| panic!("{removes}: {e}"));
        assert_eq!(clip(&cleared), None);
        let after = steps(&cleared);
        assert_eq!((after.len(), after.last().map(String::as_str)), (before + 1, Some("Clipping Path")), "{removes}");
    }
    for params in [json!([]), json!("x"), json!(7), json!({"name": 5})] {
        let mut app = app();
        set_clip(&mut app, "Rect", 2.0);
        let before = steps(&app);
        assert!(app.run("path.clippingPath.clear", params.clone()).is_err(), "{params}");
        assert_eq!((clip(&app), steps(&app)), (Some(("Rect".into(), 2.0)), before), "{params}");
    }
}
