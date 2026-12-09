//! #18328: a Type tool click into type with a missing font asks before editing, with Cancel (the default, for Enter
//! and Escape), Replace and Manage. Cancel changes nothing, Replace edits with this layer's missing fonts swapped for
//! the default font in the session's one history step, and Manage starts no edit. Installed fonts edit as before, and
//! the engine commands show no alert.

use craft::ui::dialog::{StackDialog, StandardPrompt};
use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::dialogs::alerts;
use crate::tools::type_tool::missing_font_alert::MissingFontEdit;

const MISSING: &str = "No Such Font Family";
const OTHER_MISSING: &str = "Another Absent Family";
/// A point on the glyphs of the first layer.
const ON_FIRST: (f64, f64) = (50.0, 95.0);

/// Two type layers set in missing fonts (`MISSING` at the top, `OTHER_MISSING` below), the Type tool picked.
fn app() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    let mut make = |text: &str, y: u32, font: &str| {
        let id = app.run("type.create", json!({"text": text, "size": 24, "x": 40, "y": y})).unwrap()["layer"].as_u64().unwrap();
        app.run("type.setStyle", json!({"layer": id, "font": font})).unwrap();
        LayerId(id)
    };
    let first = make("Hello", 100, MISSING);
    let second = make("World", 180, OTHER_MISSING);
    app.ui.tool = crate::state::Tool::Type;
    (app, first, second)
}

fn click(app: &mut PhotocraftApp, (x, y): (f64, f64)) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x, y }, Modifiers::NONE);
}

fn family(app: &PhotocraftApp, id: LayerId) -> String {
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("not a type layer") };
    t.char_runs().first().map(|r| r.style.font_family.clone()).unwrap()
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

fn question(app: &PhotocraftApp) -> Option<craft::ui::dialog::DialogId> {
    alerts::prompt_tagged::<MissingFontEdit>(app)
}

fn answer(app: &mut PhotocraftApp, choice: &str) {
    let ctx = app.ctx().clone();
    let id = question(app).expect("the alert is open");
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

#[test]
fn the_alert_lists_the_missing_family_and_defaults_to_cancel() {
    let (mut app, first, _) = app();
    let before = history(&app);
    click(&mut app, ON_FIRST);
    assert!(question(&app).is_some(), "a click into type with a missing font asks");
    assert!(app.ui.text_edit.is_none(), "no edit starts while it is open");
    let fields = app.framework.dialogs.get::<StandardPrompt>().unwrap().json_fields().unwrap();
    assert_eq!(fields["choice"], json!("cancel"), "Cancel is the default button");
    let mut harness = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 700.0))
        .with_max_steps(64)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&harness.ctx, Default::default());
    harness.run_steps(4);
    let _ = harness.get_by_label_contains(MISSING);
    assert!(harness.query_by_label_contains(OTHER_MISSING).is_none(), "only this layer's families are listed");
    for button in ["Cancel", "Replace", "Manage"] {
        let _ = harness.get_by_role_and_label(Role::Button, button);
    }
    let app = harness.state_mut();
    assert_eq!(history(app), before);
    assert_eq!(family(app, first), MISSING);
}

#[test]
fn enter_and_escape_cancel_without_a_change() {
    for escape in [false, true] {
        let (mut app, first, _) = app();
        let before = history(&app);
        click(&mut app, ON_FIRST);
        let ctx = app.ctx().clone();
        let id = question(&app).unwrap();
        if escape {
            crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
        } else {
            crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        }
        assert!(question(&app).is_none(), "the alert closes");
        assert!(app.ui.text_edit.is_none(), "no text editing");
        assert_eq!(history(&app), before, "no history step");
        assert_eq!(family(&app, first), MISSING, "the font is kept");
    }
}

#[test]
fn replace_edits_at_the_click_with_the_default_font_in_one_step() {
    let (mut app, first, second) = app();
    let before = history(&app);
    click(&mut app, ON_FIRST);
    answer(&mut app, "proceed");
    let edit = app.ui.text_edit.clone().expect("editing starts");
    assert_eq!(edit.layer, first.0);
    assert_eq!(edit.caret, edit.anchor, "a bare caret");
    assert_eq!(edit.caret, crate::type_tool::offset_at(&mut app, first, ON_FIRST.0, ON_FIRST.1), "the caret is at the click");
    assert_ne!(family(&app, first), MISSING, "this layer's missing font is replaced");
    assert_eq!(family(&app, second), OTHER_MISSING, "another layer keeps its missing font");
    app.run("type.edit", json!({"layer": first.0, "replace": {"start": 0, "end": 0, "text": "!"}, "coalesce": edit.session})).unwrap();
    crate::type_tool::commit(&mut app);
    let after = history(&app);
    assert_eq!(after.len(), before.len() + 1, "one history step, in {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Edit Type"));
    assert_eq!(family(&app, second), OTHER_MISSING);
}

#[test]
fn manage_starts_no_edit_and_changes_nothing() {
    let (mut app, first, _) = app();
    let before = history(&app);
    click(&mut app, ON_FIRST);
    answer(&mut app, "alternate");
    assert!(app.ui.text_edit.is_none());
    assert_eq!(history(&app), before);
    assert_eq!(family(&app, first), MISSING);
}

#[test]
fn installed_fonts_edit_without_an_alert() {
    let (mut app, first, _) = app();
    app.run("type.setStyle", json!({"layer": first.0, "font": photocraft_text::fonts::DEFAULT_FAMILY})).unwrap();
    click(&mut app, ON_FIRST);
    assert!(question(&app).is_none());
    assert_eq!(app.ui.text_edit.as_ref().map(|e| e.layer), Some(first.0));
}

#[test]
fn engine_commands_never_show_the_alert() {
    let (mut app, first, _) = app();
    app.run("type.edit", json!({"layer": first.0, "text": "Changed"})).unwrap();
    assert!(question(&app).is_none());
    assert!(!app.dialog_open());
}

#[test]
fn cancel_leaves_the_selection_where_it_was() {
    let (mut app, first, second) = app();
    let selected = app.session.active().unwrap().active_layer;
    assert_eq!(selected, Some(second), "the last layer made is the selected one");
    click(&mut app, ON_FIRST);
    assert_eq!(app.session.active().unwrap().active_layer, selected, "asking does not select the clicked layer");
    answer(&mut app, "cancel");
    assert_eq!(app.session.active().unwrap().active_layer, selected, "Cancel changes nothing");
    assert_ne!(selected, Some(first));
}

#[test]
fn replace_selects_the_clicked_layer_and_keeps_the_caret_where_the_click_landed() {
    let (mut app, first, _) = app();
    let at = crate::type_tool::offset_at(&mut app, first, ON_FIRST.0, ON_FIRST.1);
    click(&mut app, ON_FIRST);
    answer(&mut app, "proceed");
    assert_eq!(app.session.active().unwrap().active_layer, Some(first));
    assert_eq!(app.ui.text_edit.as_ref().map(|e| e.caret), Some(at), "the offset of the click in the layout it was made on");
}

#[test]
fn manage_says_what_is_missing_instead_of_closing_silently() {
    let (mut app, _, _) = app();
    click(&mut app, ON_FIRST);
    answer(&mut app, "alternate");
    let shown = alerts::alerts(&app);
    assert_eq!(shown.len(), 1, "an alert follows Manage");
}

#[test]
fn a_refused_replace_starts_no_edit() {
    let (mut app, first, _) = app();
    click(&mut app, ON_FIRST);
    // The layer is locked while the alert is up: the replacement is refused, and so is the edit.
    let _ = app.session.select_layer(first);
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let before = history(&app);
    answer(&mut app, "proceed");
    assert!(app.ui.text_edit.is_none(), "no editor over a refused replacement");
    assert_eq!(history(&app), before);
    assert_eq!(family(&app, first), MISSING);
}

#[test]
fn manage_after_switching_documents_does_not_list_the_other_documents_fonts() {
    let (mut app, _, _) = app();
    click(&mut app, ON_FIRST);
    // Another document becomes active while the alert is up: Manage was asked about the first one.
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.sync_views();
    answer(&mut app, "alternate");
    assert!(alerts::alerts(&app).is_empty(), "no list of the active document's fonts for the clicked document's question");
    assert!(app.ui.text_edit.is_none());
}

#[test]
fn replace_on_a_layer_locked_meanwhile_starts_no_editor_even_when_nothing_is_missing_now() {
    let (mut app, first, _) = app();
    click(&mut app, ON_FIRST);
    // While the alert is up the font is fixed elsewhere (nothing left to replace) and the layer is locked.
    app.run("type.setStyle", json!({"layer": first.0, "font": photocraft_text::fonts::DEFAULT_FAMILY})).unwrap();
    let _ = app.session.select_layer(first);
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let before = history(&app);
    answer(&mut app, "proceed");
    assert!(app.ui.text_edit.is_none(), "no editor over a locked layer");
    assert_eq!(alerts::alerts(&app).len(), 1, "the Lock All alert says why");
    assert_eq!(history(&app), before);
}
