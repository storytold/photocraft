//! #14291: OK in Define Custom Shape with an empty or spaces-only name shows the alert "You must specify a name for
//! the shape." titled "Shape Name"; the dialog stays open and nothing is stored. A name with spaces around it is
//! stored as typed. Both openers (the Pen's canvas menu and the Edit menu) share the dialog key, so both are checked.

use craft::ui::dialog::{HostedAlert, StackDialog};
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::super::tests::{choose_open, dialog_open};
use crate::PhotocraftApp;
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let knots = json!([[100, 100], [300, 100], [200, 250]]);
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    app.ui.tool = Tool::Pen;
    app
}

fn draw(ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>) {
    crate::dialogs::run(app, ui);
}

fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).with_context(ctx).build_ui_state(draw, app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

/// Sets the dialog's `key` row to `text`.
fn set(h: &mut Harness<'static, Box<PhotocraftApp>>, key: &str, text: &str) {
    let app = h.state_mut();
    let id = app.framework.dialogs.stack().ids().find(|id| app.framework.dialogs.get_by_id::<HostedParamDialog>(*id).is_some()).unwrap();
    app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).unwrap().set_field(key, FieldValue::Text(text.into()));
    h.run_steps(2);
}

/// Types `name` into the dialog and presses OK.
fn ok_with(h: &mut Harness<'static, Box<PhotocraftApp>>, name: &str) {
    set(h, "name", name);
    h.get_by_label("OK").click();
    h.run_steps(6);
}

fn alert_message(app: &PhotocraftApp) -> Option<String> {
    let fields = app.framework.dialogs.get::<HostedAlert>()?.json_fields()?;
    fields.get("message").and_then(Value::as_str).map(str::to_owned)
}

fn stored(app: &PhotocraftApp) -> Vec<String> {
    photocraft_engine::edit_menu_cmds::custom_shapes(&app.session).iter().map(|c| c.name.clone()).collect()
}

fn refuses_then_stores(mut h: Harness<'static, Box<PhotocraftApp>>) {
    for typed in ["", "   "] {
        ok_with(&mut h, typed);
        assert!(h.query_all_by_label("Shape Name").next().is_some(), "{typed:?}: the alert is titled Shape Name");
        let app = h.state();
        assert_eq!(alert_message(app).as_deref(), Some("You must specify a name for the shape."), "{typed:?}");
        assert!(dialog_open(app), "{typed:?}: the name dialog stays open");
        assert!(stored(app).is_empty(), "{typed:?}: nothing is stored");
        let dialogs = &mut h.state_mut().framework.dialogs;
        let alert = dialogs.get::<HostedAlert>().map(StackDialog::id).unwrap();
        dialogs.close_by_id(alert);
        h.run_steps(3);
    }
    ok_with(&mut h, "  RectA  ");
    let app = h.state();
    assert!(alert_message(app).is_none());
    assert!(!dialog_open(app), "a name closes the dialog");
    assert_eq!(stored(app), ["  RectA  "]);
}

#[test]
fn the_pen_menu_dialog_refuses_an_empty_name_with_the_alert() {
    let mut app = app();
    choose_open(&mut app, "edit.defineCustomShape");
    assert!(dialog_open(&app));
    refuses_then_stores(harness(app));
}

#[test]
fn the_edit_menu_dialog_refuses_an_empty_name_with_the_alert() {
    let mut app = app();
    crate::filter_dialog::open(&mut app, "edit.defineCustomShape").unwrap();
    assert!(dialog_open(&app));
    let mut h = harness(app);
    // The Path row names the Work Path: without it this dialog fails with "no such path" on main (#14284).
    set(&mut h, "path", "work");
    refuses_then_stores(h);
}

/// Defining a second shape of a taken name gives both shapes group and position keys: the new shape goes after the selected
/// first one, and the Shapes panel's selection and the Custom Shape tool's shape go to it (#31932).
#[test]
fn defining_a_taken_name_selects_the_new_shape() {
    use crate::panels::preset_browser::{SHAPES, shape_at, shape_keys};
    use photocraft_engine::presets::shapes::all_groups;
    let mut app = app();
    app.run("edit.defineCustomShape", json!({"name": "TriS"})).unwrap();
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), "TriS".into());
    app.ui.presets_ui.custom_shape = "TriS".into();
    crate::filter_dialog::open(&mut app, "edit.defineCustomShape").unwrap();
    let mut h = harness(app);
    set(&mut h, "path", "work");
    ok_with(&mut h, "TriS");
    let app = h.state();
    assert_eq!(stored(app), ["TriS", "TriS"]);
    let groups = all_groups(&app.session);
    let new = (groups.len() - 1, 1);
    let selected = app.ui.presets_ui.selected.get(SHAPES.id).cloned().unwrap();
    assert_eq!(
        selected,
        shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session))[new.0][new.1],
        "the selection has the new TriS's key"
    );
    assert_eq!(
        shape_at(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session), &app.ui.presets_ui.custom_shape),
        Some(new),
        "the tool is on the new TriS"
    );
}

/// The names of the shapes in the first group (Symbols), then of those outside the groups.
fn listed(app: &PhotocraftApp) -> (Vec<String>, Vec<String>) {
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    (groups[0].items.iter().map(|s| s.name.clone()).collect(), stored(app))
}

/// With a shape selected in the Shapes panel, both ways to the dialog put the new shape right after it, in its group,
/// and choose the new one (#31932). With none selected it goes to the end and the tool keeps its shape.
#[test]
fn the_new_shape_goes_after_the_one_selected_in_the_panel() {
    use crate::panels::preset_browser::SHAPES;
    for from_the_pen_menu in [true, false] {
        for selected in [Some("Heart"), Some("Star"), Some("Diamond"), Some("Gone"), None] {
            let mut app = app();
            app.run("edit.defineCustomShape", json!({"name": "A"})).unwrap();
            let (before, _) = listed(&app);
            app.ui.presets_ui.custom_shape = "Star".into();
            if let Some(name) = selected {
                app.ui.presets_ui.selected.insert(SHAPES.id.into(), name.into());
            }
            if from_the_pen_menu {
                choose_open(&mut app, "edit.defineCustomShape");
            } else {
                crate::filter_dialog::open(&mut app, "edit.defineCustomShape").unwrap();
            }
            let mut h = harness(app);
            if !from_the_pen_menu {
                set(&mut h, "path", "work");
            }
            ok_with(&mut h, "Tri");
            let app = h.state();
            let ui = &app.ui.presets_ui;
            let chosen = (ui.selected.get(SHAPES.id).map(String::as_str), ui.custom_shape.as_str());
            let (symbols, outside) = listed(app);
            match selected.and_then(|name| before.iter().position(|n| n == name)) {
                Some(at) => {
                    let mut wanted = before;
                    wanted.insert(at + 1, "Tri".into());
                    assert_eq!((symbols, outside), (wanted, vec!["A".to_string()]), "{selected:?}");
                    assert_eq!(chosen, (Some("Tri"), "Tri"), "{selected:?}");
                }
                None => {
                    assert_eq!((symbols, outside), (before, vec!["A".to_string(), "Tri".to_string()]), "{selected:?}");
                    assert_eq!(chosen, (selected, "Star"), "{selected:?}");
                }
            }
        }
    }
}
