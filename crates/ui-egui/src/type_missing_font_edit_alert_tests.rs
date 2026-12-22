//! #21057: a Type tool click into type set in a font that is not installed asks first. Replace, an edit and a commit
//! give one history step named "Edit Type Layer", as in the reference application; Manage opens the Manage Missing
//! Fonts dialog, and Escape there changes nothing. Cancel (the default, for Enter and Escape) changes nothing, type in
//! installed fonts edits without asking, and the engine commands never ask.

use craft::ui::dialog::{DialogId, StackDialog, StandardPrompt};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::Modifiers;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::dialogs::alerts;
use crate::dialogs::manage_missing_fonts::{self as manage, ALL, KEEP, USE};
use crate::tools::type_tool::missing_font_alert::MissingFontEdit;

const MISSING: &str = "No Such Font Family";
const OTHER_MISSING: &str = "Another Absent Family";
/// A point on the glyphs of the first layer.
const ON_FIRST: (f64, f64) = (50.0, 95.0);

/// Two type layers set in fonts that are not installed (`MISSING` on the first, `OTHER_MISSING` on the second, which
/// is the active one), the Type tool picked.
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
    assert_eq!(crate::type_tool::hit_layer(&mut app, ON_FIRST.0, ON_FIRST.1), Some(first), "the click lands on the first layer");
    (app, first, second)
}

/// A press and release of the primary button through the canvas's tool events.
fn click(app: &mut PhotocraftApp, (x, y): (f64, f64)) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x, y }, Modifiers::NONE);
}

/// The family of the first character of layer `id`.
fn family(app: &PhotocraftApp, id: LayerId) -> String {
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("not a type layer") };
    t.char_runs().first().map(|r| r.style.font_family.clone()).unwrap()
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

/// The open missing-font question.
fn question(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<MissingFontEdit>(app)
}

/// Answers the open question with `choice` (`proceed` is Replace, `alternate` Manage) as automation would.
fn answer(app: &mut PhotocraftApp, choice: &str) {
    let ctx = app.ctx().clone();
    let id = question(app).expect("the question is open");
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// The open Manage Missing Fonts dialog.
fn manage_dialog(app: &PhotocraftApp) -> Option<DialogId> {
    let dialogs = &app.framework.dialogs;
    dialogs.stack().ids().find(|id| dialogs.get_by_id::<HostedParamDialog>(*id).and_then(StackDialog::key) == Some(manage::KEY))
}

/// The dialog row of `family`: rows come sorted by family name.
fn row_of(family: &str) -> String {
    let mut families = [MISSING, OTHER_MISSING];
    families.sort();
    manage::row_key(families.iter().position(|f| *f == family).unwrap())
}

#[test]
fn the_question_defaults_to_cancel_and_holds_the_edit_back() {
    let (mut app, first, _) = app();
    let before = history(&app);
    click(&mut app, ON_FIRST);
    assert!(question(&app).is_some(), "a click into type with a missing font asks");
    assert!(app.ui.text_edit.is_none(), "no edit starts while it is open");
    let fields = app.framework.dialogs.get::<StandardPrompt>().unwrap().json_fields().unwrap();
    assert_eq!(fields["choice"], json!("cancel"), "Cancel is the default button");
    assert_eq!(history(&app), before);
    assert_eq!(family(&app, first), MISSING);
}

#[test]
fn enter_and_escape_cancel_without_a_change() {
    for escape in [false, true] {
        let (mut app, first, second) = app();
        let before = history(&app);
        click(&mut app, ON_FIRST);
        let ctx = app.ctx().clone();
        let id = question(&app).unwrap();
        if escape {
            crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
        } else {
            crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        }
        assert!(question(&app).is_none(), "the question closes");
        assert!(app.ui.text_edit.is_none(), "no edit");
        assert_eq!(history(&app), before, "no history step");
        assert_eq!(family(&app, first), MISSING, "the font is kept");
        assert_eq!(app.session.active().unwrap().active_layer, Some(second), "the selection stays where it was");
    }
}

/// Done when: Replace, an edit and a commit give one history step named "Edit Type Layer".
#[test]
fn replace_an_edit_and_a_commit_give_one_edit_type_layer_step() {
    let (mut app, first, second) = app();
    let at = crate::type_tool::offset_at(&mut app, first, ON_FIRST.0, ON_FIRST.1);
    let before = history(&app);
    click(&mut app, ON_FIRST);
    answer(&mut app, "proceed");
    let edit = app.ui.text_edit.clone().expect("Replace starts editing");
    assert_eq!(edit.layer, first.0, "the clicked layer is edited");
    assert_eq!((edit.caret, edit.anchor), (at, at), "a bare caret where the click landed");
    assert_eq!(app.session.active().unwrap().active_layer, Some(first), "the clicked layer is selected");
    assert_ne!(family(&app, first), MISSING, "this layer's missing font is replaced");
    assert_eq!(family(&app, second), OTHER_MISSING, "another layer keeps its missing font");
    // Typing, as the editor sends it, then the commit.
    app.run("type.edit", json!({"layer": first.0, "replace": {"start": 0, "end": 0, "text": "!"}, "coalesce": edit.session})).unwrap();
    crate::type_tool::commit(&mut app);
    let after = history(&app);
    assert_eq!(after.len(), before.len() + 1, "one history step, in {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Edit Type Layer"));
    // One undo takes the replacement back with the typing.
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(family(&app, first), MISSING);
}

/// Done when: Manage opens the Manage Missing Fonts dialog, and pressing Escape there changes nothing.
#[test]
fn manage_opens_manage_missing_fonts_and_escape_there_changes_nothing() {
    let (mut app, first, second) = app();
    let before = history(&app);
    click(&mut app, ON_FIRST);
    answer(&mut app, "alternate");
    assert!(app.ui.text_edit.is_none(), "Manage starts no edit");
    let id = manage_dialog(&app).expect("Manage opens the dialog");
    crate::dialogs::testing::show(&mut app);
    let fields = crate::new_layer_ui::testing::fields(&app, id);
    for family in [MISSING, OTHER_MISSING] {
        assert_eq!(fields.text(&row_of(family)), Some(KEEP), "{family}: every missing family of the document has a row at Don't Replace");
    }
    assert_eq!(fields.bool(ALL), Some(false), "the check box opens unticked");
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    assert!(manage_dialog(&app).is_none(), "Escape closes the dialog");
    assert_eq!(history(&app), before, "no history step");
    assert_eq!((family(&app, first), family(&app, second)), (MISSING.to_owned(), OTHER_MISSING.to_owned()), "no font changed");
}

#[test]
fn manage_ok_replaces_only_the_chosen_family_in_one_step() {
    let (mut app, first, second) = app();
    click(&mut app, ON_FIRST);
    answer(&mut app, "alternate");
    let id = manage_dialog(&app).unwrap();
    let before = history(&app);
    let default = photocraft_text::fonts::DEFAULT_FAMILY;
    crate::new_layer_ui::testing::set(&mut app, id, &row_of(MISSING), json!(format!("{USE}{default}"))).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(history(&app).len(), before.len() + 1, "one history step");
    assert_eq!(family(&app, first), default, "the chosen family is replaced");
    assert_eq!(family(&app, second), OTHER_MISSING, "a family left at Don't Replace is kept");
}

#[test]
fn manage_ok_with_nothing_chosen_changes_nothing_and_the_box_replaces_everything() {
    let (mut app, first, second) = app();
    click(&mut app, ON_FIRST);
    answer(&mut app, "alternate");
    let id = manage_dialog(&app).unwrap();
    let before = history(&app);
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(history(&app), before, "every row at Don't Replace: no history step");
    assert_eq!(family(&app, first), MISSING);

    click(&mut app, ON_FIRST);
    answer(&mut app, "alternate");
    let id = manage_dialog(&app).unwrap();
    crate::dialogs::testing::show(&mut app);
    assert_eq!(crate::new_layer_ui::testing::fields(&app, id).bool(ALL), Some(false), "the box is unticked again on the next open");
    crate::new_layer_ui::testing::set(&mut app, id, ALL, json!(true)).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(history(&app).len(), before.len() + 1, "one history step");
    let default = photocraft_text::fonts::DEFAULT_FAMILY;
    assert_eq!((family(&app, first), family(&app, second)), (default.to_owned(), default.to_owned()), "every missing font is replaced");
}

/// A run whose PostScript face is installed is not missing, but its stored family label (a PSD's guessed family) is not
/// installed: the dialog must not offer that label, which would replace a missing font with another missing one.
#[test]
fn manage_offers_no_family_label_the_font_database_lacks() {
    const GUESSED: &str = "Imported Wrong Family";
    let (mut app, first, _) = app();
    app.run("type.create", json!({"text": "Guess", "size": 24, "x": 40, "y": 260, "font": GUESSED, "postscriptName": "Inter-SemiBold"})).unwrap();
    let missing = photocraft_engine::type_extra_cmds::missing_fonts(&app.session.active().unwrap().doc);
    assert!(!missing.iter().any(|f| f == GUESSED), "the guessed label's run is not missing: {missing:?}");
    click(&mut app, ON_FIRST);
    answer(&mut app, "alternate");
    let id = manage_dialog(&app).expect("Manage opens the dialog");
    crate::dialogs::testing::show(&mut app);
    let before = history(&app);
    assert!(
        crate::new_layer_ui::testing::set(&mut app, id, &row_of(MISSING), json!(format!("{USE}{GUESSED}"))).is_err(),
        "the uninstalled label is not offered"
    );
    let default = photocraft_text::fonts::DEFAULT_FAMILY;
    crate::new_layer_ui::testing::set(&mut app, id, &row_of(MISSING), json!(format!("{USE}{default}"))).expect("the default font is offered");
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(history(&app).len(), before.len() + 1, "one history step");
    assert_eq!(family(&app, first), default);
}

#[test]
fn installed_fonts_edit_without_asking() {
    let (mut app, first, _) = app();
    app.run("type.setStyle", json!({"layer": first.0, "font": photocraft_text::fonts::DEFAULT_FAMILY})).unwrap();
    click(&mut app, ON_FIRST);
    assert!(question(&app).is_none());
    assert_eq!(app.ui.text_edit.as_ref().map(|e| e.layer), Some(first.0));
}

#[test]
fn engine_commands_never_ask() {
    let (mut app, first, _) = app();
    app.run("type.edit", json!({"layer": first.0, "text": "Changed"})).unwrap();
    assert!(question(&app).is_none());
    assert!(manage_dialog(&app).is_none());
}

#[test]
fn replace_on_a_layer_locked_meanwhile_starts_no_edit() {
    let (mut app, first, _) = app();
    click(&mut app, ON_FIRST);
    let _ = app.session.select_layer(first);
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let before = history(&app);
    answer(&mut app, "proceed");
    assert!(app.ui.text_edit.is_none(), "no edit of a locked layer");
    assert_eq!(history(&app), before);
    assert_eq!(family(&app, first), MISSING);
}

/// The edit's history step records the clicked layer as active, so undo, redo and cancel keep it active.
#[test]
fn undo_redo_and_cancel_after_replace_keep_the_clicked_layer_active() {
    let active = |app: &PhotocraftApp| app.session.active().unwrap().active_layer;
    for commit in [true, false] {
        let (mut app, first, second) = app();
        assert_eq!(active(&app), Some(second), "the other layer is active before the click");
        click(&mut app, ON_FIRST);
        answer(&mut app, "proceed");
        let edit = app.ui.text_edit.clone().expect("Replace starts editing");
        assert_eq!(active(&app), Some(first));
        if commit {
            app.run("type.edit", json!({"layer": first.0, "replace": {"start": 0, "end": 0, "text": "!"}, "coalesce": edit.session})).unwrap();
            crate::type_tool::commit(&mut app);
            app.run("edit.undo", json!({})).unwrap();
            assert_eq!(family(&app, first), MISSING);
            assert_eq!(active(&app), Some(first), "undo keeps the clicked layer active");
            app.run("edit.redo", json!({})).unwrap();
            assert_eq!(active(&app), Some(first), "redo keeps the clicked layer active");
        } else {
            crate::type_tool::cancel(&mut app);
            assert_eq!(family(&app, first), MISSING, "cancel takes the replacement back");
            assert_eq!(active(&app), Some(first), "cancel keeps the clicked layer active");
        }
    }
}

/// A run whose stored label is not installed but whose PostScript face is draws in that installed family, so the
/// dialog offers it.
#[test]
fn manage_offers_the_installed_family_a_postscript_face_resolves_to() {
    const GUESSED: &str = "Imported Wrong Family";
    let (mut app, first, _) = app();
    app.run("type.create", json!({"text": "Guess", "size": 24, "x": 40, "y": 260, "font": GUESSED, "postscriptName": "JetBrainsMono-Regular"})).unwrap();
    click(&mut app, ON_FIRST);
    answer(&mut app, "alternate");
    let id = manage_dialog(&app).expect("Manage opens the dialog");
    crate::dialogs::testing::show(&mut app);
    crate::new_layer_ui::testing::set(&mut app, id, &row_of(MISSING), json!(format!("{USE}JetBrains Mono"))).expect("the resolved installed family is offered");
    assert!(
        crate::new_layer_ui::testing::set(&mut app, id, &row_of(MISSING), json!(format!("{USE}{GUESSED}"))).is_err(),
        "the uninstalled label is still not offered"
    );
    crate::new_layer_ui::testing::set(&mut app, id, &row_of(MISSING), json!(format!("{USE}JetBrains Mono"))).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(family(&app, first), "JetBrains Mono");
}

/// A run that shares a missing family label but draws in an installed PostScript face still offers that face's family,
/// although the label itself is missing because of another run.
#[test]
fn manage_offers_the_face_family_of_a_run_sharing_a_missing_label() {
    let (mut app, first, _) = app();
    app.run("type.create", json!({"text": "Shared", "size": 24, "x": 40, "y": 260, "font": MISSING, "postscriptName": "JetBrainsMono-Regular"})).unwrap();
    let missing = photocraft_engine::type_extra_cmds::missing_fonts(&app.session.active().unwrap().doc);
    assert!(missing.iter().any(|f| f == MISSING), "the first layer keeps the label missing: {missing:?}");
    click(&mut app, ON_FIRST);
    answer(&mut app, "alternate");
    let id = manage_dialog(&app).expect("Manage opens the dialog");
    crate::dialogs::testing::show(&mut app);
    crate::new_layer_ui::testing::set(&mut app, id, &row_of(MISSING), json!(format!("{USE}JetBrains Mono")))
        .expect("the installed family the shared-label run draws in is offered");
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(family(&app, first), "JetBrains Mono");
}

/// An exact PostScript face wins over an installed stored family label, as in layout: the dialog offers the family the
/// text draws in, not the label.
#[test]
fn manage_offers_the_family_an_exact_face_draws_in_over_an_installed_label() {
    let default = photocraft_text::fonts::DEFAULT_FAMILY;
    let (mut app, first, _) = app();
    app.run("type.create", json!({"text": "Exact", "size": 24, "x": 40, "y": 260, "font": default, "postscriptName": "JetBrainsMono-Regular"})).unwrap();
    click(&mut app, ON_FIRST);
    answer(&mut app, "alternate");
    let id = manage_dialog(&app).expect("Manage opens the dialog");
    crate::dialogs::testing::show(&mut app);
    crate::new_layer_ui::testing::set(&mut app, id, &row_of(MISSING), json!(format!("{USE}JetBrains Mono")))
        .expect("the family the exact face draws in is offered");
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(family(&app, first), "JetBrains Mono");
}

/// A run with no stored family label but an installed PostScript face draws in that face's family, as in layout, so the
/// dialog offers it.
#[test]
fn manage_offers_the_face_family_of_a_run_with_no_family_label() {
    let (mut app, first, _) = app();
    let id = app.run("type.create", json!({"text": "Unlabelled", "size": 24, "x": 40, "y": 260, "postscriptName": "JetBrainsMono-Regular"})).unwrap()["layer"]
        .as_u64()
        .unwrap();
    {
        let doc = std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
        let LayerContent::Text(t) = &mut doc.layer_mut(LayerId(id)).unwrap().content else { panic!("not a type layer") };
        t.font_family.clear();
        for run in &mut t.runs {
            run.style.font_family.clear();
        }
        assert!(t.char_runs().iter().all(|r| r.style.font_family.is_empty()), "the run has no family label");
    }
    click(&mut app, ON_FIRST);
    answer(&mut app, "alternate");
    let dialog = manage_dialog(&app).expect("Manage opens the dialog");
    crate::dialogs::testing::show(&mut app);
    crate::new_layer_ui::testing::set(&mut app, dialog, &row_of(MISSING), json!(format!("{USE}JetBrains Mono")))
        .expect("the installed family the unlabelled run draws in is offered");
    assert!(crate::new_layer_ui::testing::set(&mut app, dialog, &row_of(MISSING), json!(USE)).is_err(), "an empty family is never offered");
    crate::new_layer_ui::testing::set(&mut app, dialog, &row_of(MISSING), json!(format!("{USE}JetBrains Mono"))).unwrap();
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    assert_eq!(family(&app, first), "JetBrains Mono");
}
