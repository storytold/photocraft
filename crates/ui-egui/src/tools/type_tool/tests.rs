use egui::Modifiers;

use super::host::{LayerHost, type_text as insert};
use super::*;
use crate::canvas::{ToolEvent, tool_event};
use craft::text::ui::editor::TextEditorHost as _;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    app
}

/// A plain click with the Type tool, through the canvas's own input path.
fn click(app: &mut PhotocraftApp, x: f64, y: f64, mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x, y }, mods);
}

/// A drag from `from` to `to` in one move, with the button released at `to`.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::NONE);
}

fn bar_pass(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..Default::default() };
    let _ = crate::testing::run_ui(&ctx, input, |ui| crate::type_tool::options_bar(app, ui));
}

/// A lower Recent Fonts cap trims the existing list in the next pass, without waiting for a
/// pick; 0 clears it.
#[test]
fn lowering_the_recent_fonts_cap_applies_at_once() {
    let mut app = app();
    app.ui.recent_fonts = ["C", "B", "A"].map(String::from).to_vec();
    app.run("prefs.set", json!({"path": "type.recentFonts", "value": 2})).unwrap();
    // One pass of the options bar, whose pickers hold the list.
    bar_pass(&mut app);
    assert_eq!(app.ui.recent_fonts, ["C", "B"], "the smaller cap trims the tail without a pick");
    app.run("prefs.set", json!({"path": "type.recentFonts", "value": 0})).unwrap();
    bar_pass(&mut app);
    assert!(app.ui.recent_fonts.is_empty(), "0 clears the list");
}

fn layer_text(app: &PhotocraftApp) -> String {
    let ed = app.ui.text_edit.as_ref().unwrap();
    current_text(app, LayerId(ed.layer)).unwrap()
}

/// A committed type layer reading `s` at the same spot as the others (stacked variants, #4320).
fn stacked_variant(app: &mut PhotocraftApp, s: &str) -> LayerId {
    // A click on the stack's spot would edit the text under it, so the layer is made where the click would.
    app.ui.text_edit = None;
    let mut p = default_style_params(app, &app.ui.tool_options);
    p["text"] = json!(s);
    p["orientation"] = json!("horizontal");
    p["x"] = json!(50.0);
    p["y"] = json!(100.0);
    LayerId(app.run("type.create", p).unwrap()["layer"].as_u64().unwrap())
}

fn hide(app: &mut PhotocraftApp, id: LayerId) {
    app.run("layer.setProps", json!({"layer": id.0, "visible": false})).unwrap();
}

/// Wraps `id` in a new group and returns the group.
fn group_of(app: &mut PhotocraftApp, id: LayerId) -> LayerId {
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    app.run("layer.groupLayers", json!({})).unwrap();
    let doc = &app.session.active().unwrap().doc;
    let path = doc.path_of(id).unwrap();
    doc.layer_at(&path[..path.len() - 1]).unwrap().id
}

/// Three type variants at one spot, bottom to top: A, B, C.
fn variants() -> (Box<PhotocraftApp>, [LayerId; 3]) {
    let mut app = app();
    let ids = ["Variant A", "Variant B", "Variant C"].map(|s| stacked_variant(&mut app, s));
    (app, ids)
}

const ON_TEXT: (f64, f64) = (60.0, 95.0);

/// #4320: variants hidden through their groups above the shown one are not picked.
#[test]
fn type_click_skips_text_in_hidden_groups_above_the_shown_variant() {
    let (mut app, [a, b, c]) = variants();
    for id in [b, c] {
        let g = group_of(&mut app, id);
        hide(&mut app, g);
    }
    assert_eq!(hit_layer(&mut app, ON_TEXT.0, ON_TEXT.1), Some(a));
    app.ui.text_edit = None;
    click(&mut app, ON_TEXT.0, ON_TEXT.1, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|e| e.layer), Some(a.0), "the click edits the shown variant");
}

#[test]
fn type_click_skips_own_hidden_variants_above_and_below() {
    let (mut app, [a, b, c]) = variants();
    hide(&mut app, b);
    hide(&mut app, c);
    assert_eq!(hit_layer(&mut app, ON_TEXT.0, ON_TEXT.1), Some(a), "hidden variants above");
    let (mut app, [a, b, c]) = variants();
    hide(&mut app, a);
    hide(&mut app, b);
    assert_eq!(hit_layer(&mut app, ON_TEXT.0, ON_TEXT.1), Some(c), "hidden variants below");
}

/// Photoshop: a click on existing type edits it; a ⇧-click there starts a new type layer.
#[test]
fn shift_click_on_existing_type_starts_new_text() {
    let mut app = app();
    click(&mut app, 50.0, 100.0, Modifiers::NONE);
    insert(&mut app, "Existing words");
    commit(&mut app);
    let existing = app.session.active().unwrap().doc.layers.last().unwrap().id;
    let layers = app.session.active().unwrap().doc.layers.len();
    let (x, y) = (60.0, 95.0);
    assert_eq!(hit_layer(&mut app, x, y), Some(existing), "the click lands on the existing text");
    click(&mut app, x, y, Modifiers::SHIFT);
    let ed = app.ui.text_edit.clone().expect("⇧-click starts a session");
    assert_ne!(ed.layer, existing.0, "⇧: a new type layer, not the existing one");
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers + 1);
    // Cancel takes the new layer back; committed, its placeholder would sit over the existing text.
    cancel(&mut app);
    click(&mut app, x, y, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|e| e.layer), Some(existing.0), "a plain click edits the existing text");
}

#[test]
fn click_creates_placeholder_selected_and_typing_replaces_it() {
    let mut app = app();
    tool_event(&mut app, ToolEvent::Down { x: 50.0, y: 100.0, pressure: 1.0 }, Modifiers::NONE);
    assert!(app.ui.text_edit.is_none(), "a press alone starts nothing");
    tool_event(&mut app, ToolEvent::Up { x: 50.0, y: 100.0 }, Modifiers::NONE);
    let ed = app.ui.text_edit.clone().unwrap();
    assert_eq!((ed.anchor, ed.caret), (0, PLACEHOLDER.chars().count()));
    insert(&mut app, "Héllo");
    insert(&mut app, " world");
    assert_eq!(layer_text(&app), "Héllo world");
    // Creating and typing share the session key: one step after the initial snapshot.
    let steps = app.session.active().unwrap().history.entries();
    assert_eq!(steps, ["New", "New Type Layer"]);
    commit(&mut app);
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.layers.last().unwrap().name, "Héllo world");
    assert!(app.ui.text_edit.is_none());
}

// Independent perimeter oracle for the rectangle used by the endpoint hit tests.
fn closed_path_endpoint_test_point(s: f64) -> (f64, f64) {
    if s < 200.0 {
        (20.0 + s, 20.0)
    } else if s < 300.0 {
        (220.0, 20.0 + s - 200.0)
    } else if s < 500.0 {
        (220.0 - (s - 300.0), 120.0)
    } else {
        (20.0, 120.0 - (s - 500.0))
    }
}

/// On a closed path, a point 2 px past the last caret maps to the last offset and a point 2 px
/// before the first caret maps to offset 0, for every alignment.
#[test]
fn closed_path_forward_hit_after_last_caret() {
    for align in ["left", "center", "right"] {
        let mut app = app();
        app.ui.tool_options.type_align = align.into();
        let path = photocraft_vector::shapes::rect(20.0, 20.0, 200.0, 100.0);
        app.run("path.set", json!({"path": photocraft_engine::vector_cmds::path_json(&path)})).unwrap();
        app.ui.selected_path = Some("work".into());
        app.ui.selected_path = Some("work".into());
        click(&mut app, 20.0, 45.0, Modifiers::NONE);
        insert(&mut app, "ssssssssssss");
        let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
        let (l, _, _) = layout(&mut app, id).unwrap();
        // The rectangle runs clockwise; the text origin is perimeter distance 575.
        let (last, _, _) = l.caret(12);
        let s = (575.0 + f64::from(last) + 2.0).rem_euclid(600.0);
        let (x, y) = closed_path_endpoint_test_point(s);
        assert_eq!(offset_at(&mut app, id, x, y), 12, "{align}: after the last caret");
        let (first, _, _) = l.caret(0);
        let s = (575.0 + f64::from(first) - 2.0).rem_euclid(600.0);
        let (x, y) = closed_path_endpoint_test_point(s);
        assert_eq!(offset_at(&mut app, id, x, y), 0, "{align}: before the first caret");
    }
}

#[test]
fn open_path_hits_keep_endpoint_clamping() {
    let mut app = app();
    let path = photocraft_doc::vector::Path::new(vec![photocraft_doc::vector::Subpath::polyline(&[(20.0, 100.0), (380.0, 100.0)])]);
    app.run("path.set", json!({"path": photocraft_engine::vector_cmds::path_json(&path)})).unwrap();
    app.ui.selected_path = Some("work".into());
    click(&mut app, 200.0, 100.0, Modifiers::NONE);
    insert(&mut app, "ssss");
    let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    assert_eq!(offset_at(&mut app, id, 198.0, 100.0), 0);
    assert_eq!(offset_at(&mut app, id, 20.0, 100.0), 0);
    assert_eq!(offset_at(&mut app, id, 380.0, 100.0), 4);
}

#[test]
fn closed_path_upstream_caret_rectangle_left_edge_roundtrip() {
    let mut app = app();
    let path = photocraft_vector::shapes::rect(20.0, 20.0, 200.0, 100.0);
    app.run("path.set", json!({"path": photocraft_engine::vector_cmds::path_json(&path)})).unwrap();
    app.ui.selected_path = Some("work".into());
    click(&mut app, 20.0, 45.0, Modifiers::NONE);
    insert(&mut app, "ssssssssssss");
    let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    let (layout, _, _) = layout(&mut app, id).unwrap();
    let shape = text_layer(&app.session.active().unwrap().doc, id).unwrap().shape.clone();
    let photocraft_doc::text::TextShape::Path { start, .. } = shape else {
        assert!(matches!(shape, photocraft_doc::text::TextShape::Path { .. }), "outline click must attach path text");
        return;
    };
    // Independent rectangle perimeter oracle: never use the warp under test to
    // generate expected caret coordinates. Start is 25 px before the top-left seam.
    assert!((f64::from(start) - 575.0).abs() < 0.5);
    let mut tested_after_seam = false;
    for index in [1, 4, 7, 10] {
        let (x, _, _) = layout.caret(index);
        let distance = f64::from(start) + f64::from(x);
        tested_after_seam |= distance > 600.0;
        let s = distance.rem_euclid(600.0);
        let point = if s < 200.0 {
            Point::new(20.0 + s, 20.0)
        } else if s < 300.0 {
            Point::new(220.0, 20.0 + s - 200.0)
        } else if s < 500.0 {
            Point::new(220.0 - (s - 300.0), 120.0)
        } else {
            Point::new(20.0, 120.0 - (s - 500.0))
        };
        // The rectangle oracle already returns document coordinates.
        let doc = point;
        assert_eq!(offset_at(&mut app, id, doc.x, doc.y), index, "caret round trip at {index}");
    }
    assert!(tested_after_seam, "fixture must cross the seam");
}

/// A click in type on a path puts the caret at the glyph there along the curve, not where the
/// straight line would have it.
#[test]
fn caret_hits_type_on_a_path_along_the_curve() {
    let mut app = app();
    app.session
        .edit("path", |doc, _| {
            doc.work_path = Some(photocraft_doc::vector::Path::new(vec![photocraft_doc::vector::Subpath::polyline(&[(300.0, 10.0), (300.0, 195.0)])]));
            Ok(())
        })
        .unwrap();
    app.ui.selected_path = Some("work".into());
    click(&mut app, 300.0, 20.0, Modifiers::NONE);
    insert(&mut app, "ABCDEFGH");
    let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    assert!(matches!(text_layer(&app.session.active().unwrap().doc, id).unwrap().shape, photocraft_doc::text::TextShape::Path { .. }));
    // The type runs down the path: near its start the caret is at the beginning, far down at the end.
    assert_eq!(offset_at(&mut app, id, 300.0, 18.0), 0);
    // (The straight line would put both of these at the start: they are left of its first glyph.)
    let (mid, far) = (offset_at(&mut app, id, 296.0, 60.0), offset_at(&mut app, id, 296.0, 190.0));
    assert!(0 < mid && mid < far, "{mid} {far}");
}

#[test]
fn a_name_from_text_after_blank_lines_keeps_following_the_text() {
    let mut app = app();
    click(&mut app, 50.0, 100.0, Modifiers::NONE);
    insert(&mut app, "\n\nTitle");
    let id = app.ui.text_edit.as_ref().unwrap().layer;
    commit(&mut app);
    let name = |app: &PhotocraftApp| app.session.active().unwrap().doc.layers.last().unwrap().name.clone();
    assert_eq!(name(&app), "Title");
    // Edited later, outside the session that created it (#483).
    app.run("type.edit", json!({"layer": id, "text": "\nSubtitle"})).unwrap();
    assert_eq!(name(&app), "Subtitle");
}

/// #12047: a new type layer keeps the document's generic "Layer N" name while its text is still
/// being edited, and takes a name from the text — of every line of it — only at the first commit.
#[test]
fn a_new_type_layer_is_named_layer_n_until_the_first_commit() {
    let mut app = app();
    let generic = app.session.active().unwrap().doc.next_layer_name("Layer");
    assert_eq!(generic, "Layer 1", "the first new layer of a fresh document");
    click(&mut app, 50.0, 100.0, Modifiers::NONE);
    let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    let name = |app: &PhotocraftApp| app.session.active().unwrap().doc.layer(id).unwrap().name.clone();
    insert(&mut app, "Hello\nB CA");
    assert_eq!(name(&app), generic, "the text is still being edited, so the panel still reads {generic}");
    commit(&mut app);
    assert_eq!(name(&app), "HelloB CA", "the first commit names it after every line of its text");
    // From then on the name follows the text, as any automatic one does.
    app.run("type.edit", json!({"layer": id.0, "text": "Goodbye"})).unwrap();
    assert_eq!(name(&app), "Goodbye");
}

/// Text that reads the same as the provisional name does not make that name an automatic one:
/// typing on after "Layer 1" keeps the row at Layer 1 until the commit names it (#12047).
#[test]
fn text_reading_the_provisional_name_does_not_rename_the_layer_mid_edit() {
    let mut app = app();
    click(&mut app, 50.0, 100.0, Modifiers::NONE);
    let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    let name = |app: &PhotocraftApp| app.session.active().unwrap().doc.layer(id).unwrap().name.clone();
    let provisional = name(&app);
    insert(&mut app, &provisional);
    insert(&mut app, "!");
    assert_eq!(name(&app), provisional, "still being edited, so the provisional name stays");
    commit(&mut app);
    assert_eq!(name(&app), format!("{provisional}!"), "the commit names it after its text");
    app.run("type.edit", json!({"layer": id.0, "text": "Goodbye"})).unwrap();
    assert_eq!(name(&app), "Goodbye", "and from then on the name follows the text");
}

/// A direct command does not take the Layers panel's UI path around the engine's Type lock guard.
#[test]
fn direct_lock_command_keeps_the_engine_type_edit_lock_guard() {
    let mut app = app();
    click(&mut app, 50.0, 100.0, Modifiers::NONE);
    insert(&mut app, "Hi");
    let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    commit(&mut app);
    assert_eq!(name_of(&app, id), "Layer 1", "a direct engine lock does not run the panel-only commit");
    assert!(app.session.active().unwrap().doc.layer(id).unwrap().locks.all, "the requested lock still applies");
    assert!(app.ui.status_error, "the engine refuses the type edit on the locked layer");
    assert!(app.ui.status.contains("locked"), "the existing engine lock message is retained: {}", app.ui.status);
}

/// A deliberate generic-looking name is kept through later text edits, independently of panel locking.
#[test]
fn a_manual_generic_layer_name_remains_deliberate_after_text_edits() {
    let mut app = app();
    let id = stacked_variant(&mut app, "Before");
    app.run("layer.renameLayer", json!({"layer": id.0, "name": "Layer 1"})).unwrap();
    app.run("type.edit", json!({"layer": id.0, "text": "After"})).unwrap();
    assert_eq!(name_of(&app, id), "Layer 1", "the explicit generic label is not inferred to be automatic");
}

/// After a committed Type session is unlocked, the automatically derived layer name follows text edits.
#[test]
fn type_name_follows_later_edits_after_unlock() {
    let mut app = app();
    click(&mut app, 50.0, 100.0, Modifiers::NONE);
    insert(&mut app, "Hi");
    let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    commit(&mut app);
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    app.run("layer.lockLayers", json!({"all": false})).unwrap();
    app.run("type.edit", json!({"layer": id.0, "text": "Again"})).unwrap();
    assert_eq!(name_of(&app, id), "Again", "after unlocking, the committed automatic name follows later text edits");
}
/// The layer's name in the active document.
fn name_of(app: &PhotocraftApp, id: LayerId) -> String {
    app.session.active().unwrap().doc.layer(id).unwrap().name.clone()
}

/// A character toggle is a history state of its own, so the first commit's rename is one too.
/// Undoing back to the provisional "Layer N" must not strand the layer there: its text names it
/// again at the next edit (#12047).
#[test]
fn undoing_the_first_commits_rename_leaves_a_name_that_follows_the_text() {
    let mut app = app();
    click(&mut app, 50.0, 100.0, Modifiers::NONE);
    let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    insert(&mut app, "Hi");
    let ed = app.ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (0, 2);
    toggle_char_style(&mut app, CharToggle::FauxBold);
    commit(&mut app);
    assert_eq!(name_of(&app, id), "Hi");
    app.run("edit.undo", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(name_of(&app, id), "Layer 1", "the states before the commit still hold the provisional name");
    app.run("type.edit", json!({"layer": id.0, "text": "Bye"})).unwrap();
    assert_eq!(name_of(&app, id), "Bye", "the name follows the text again");
}

/// Cancel after a character toggle keeps the typed layer (its latest state is not the session's
/// own), and that layer is named from its text, not left as the provisional "Layer N" (#12047).
#[test]
fn cancel_after_a_character_toggle_names_the_kept_layer_from_its_text() {
    let mut app = app();
    click(&mut app, 50.0, 100.0, Modifiers::NONE);
    let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    insert(&mut app, "Hi");
    let ed = app.ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (0, 2);
    toggle_char_style(&mut app, CharToggle::FauxBold);
    cancel(&mut app);
    assert_eq!(name_of(&app, id), "Hi");
    app.run("type.edit", json!({"layer": id.0, "text": "Bye"})).unwrap();
    assert_eq!(name_of(&app, id), "Bye", "and it follows its text from then on");
}

/// The same after typing on past the toggle: the last state carries the session's key, cancel
/// undoes only that one, and the layer that remains is named from its text too (#12047).
#[test]
fn cancel_after_typing_past_a_character_toggle_names_the_kept_layer_from_its_text() {
    let mut app = app();
    click(&mut app, 50.0, 100.0, Modifiers::NONE);
    let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    insert(&mut app, "Hi");
    let ed = app.ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (0, 2);
    toggle_char_style(&mut app, CharToggle::FauxBold);
    let ed = app.ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (2, 2);
    insert(&mut app, "!");
    cancel(&mut app);
    assert_eq!(name_of(&app, id), "Hi");
    app.run("type.edit", json!({"layer": id.0, "text": "Bye"})).unwrap();
    assert_eq!(name_of(&app, id), "Bye");
}

/// Save a Copy, an automation save and Duplicate Layer's dialog read the layer too: each commits
/// the open edit first (#12047).
#[test]
fn copies_automation_saves_and_the_duplicate_dialog_see_the_committed_name() {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let log = seen.clone();
    let mut app = app();
    app.services.export = Some(Box::new(move |doc, _, _| {
        *log.lock().unwrap() = doc.walk().iter().map(|(_, _, l)| l.name.clone()).collect();
        Ok((vec![1], Vec::new()))
    }));
    app.services.write = Some(Box::new(|_, _| Ok(())));
    app.services.automation_write = Some(Box::new(|_, _| Ok(())));
    let names = || seen.lock().unwrap().clone();
    let open_edit = |app: &mut PhotocraftApp| {
        app.ui.text_edit = None;
        seen.lock().unwrap().clear();
        click(app, 50.0, 100.0, Modifiers::NONE);
        insert(app, "Hi");
        LayerId(app.ui.text_edit.as_ref().unwrap().layer)
    };
    open_edit(&mut app);
    app.save_automation(Some("auto.psd".into())).unwrap();
    assert!(app.ui.text_edit.is_none() && names().iter().any(|n| n == "Hi"), "automation save: {:?}", names());
    app.run("layer.delete", json!({})).unwrap();
    open_edit(&mut app);
    app.replay_save("file.saveACopy", &json!({"path": "copy.psd"})).unwrap();
    assert!(app.ui.text_edit.is_none() && names().iter().any(|n| n == "Hi"), "save a copy: {:?}", names());
    app.run("layer.delete", json!({})).unwrap();
    let id = open_edit(&mut app);
    crate::duplicate_layer_ui::open(&mut app).unwrap();
    assert!(app.ui.text_edit.is_none(), "the dialog ended the edit");
    assert_eq!(name_of(&app, id), "Hi");
}

/// Saving while the new text is still being edited commits it first, so the file holds the layer
/// under its text's name, not the provisional "Layer N" (#12047).
#[test]
fn saving_while_editing_a_new_type_layer_writes_its_text_name() {
    let mut app = app();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let log = seen.clone();
    app.services.export = Some(Box::new(move |doc, _, _| {
        *log.lock().unwrap() = doc.walk().iter().map(|(_, _, l)| l.name.clone()).collect();
        Ok((vec![1], Vec::new()))
    }));
    app.services.write = Some(Box::new(|_, _| Ok(())));
    click(&mut app, 50.0, 100.0, Modifiers::NONE);
    insert(&mut app, "Hi");
    app.save_as(Some("saved.psd".into())).unwrap();
    assert!(app.ui.text_edit.is_none(), "the save ended the edit");
    let names = seen.lock().unwrap().clone();
    assert!(names.iter().any(|n| n == "Hi"), "the file holds the layer named after its text: {names:?}");
    assert!(!names.iter().any(|n| n == "Layer 1"), "and not under the provisional name: {names:?}");
}

/// Duplicate Layer on a new layer still being edited commits the edit first, so the copy is named
/// after the text ("Hi copy") and follows it (#12047).
#[test]
fn duplicating_a_new_type_layer_while_editing_names_the_copy_from_its_text() {
    let mut app = app();
    click(&mut app, 50.0, 100.0, Modifiers::NONE);
    let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    insert(&mut app, "Hi");
    app.run("layer.duplicate", json!({})).unwrap();
    assert_eq!(name_of(&app, id), "Hi");
    let copy = app.session.active().unwrap().active_layer.unwrap();
    assert_ne!(copy, id, "the copy is the active layer");
    assert_eq!(name_of(&app, copy), "Hi copy");
    app.run("type.edit", json!({"layer": copy.0, "text": "Bye"})).unwrap();
    assert_eq!(name_of(&app, copy), "Bye", "the copy's name follows its text");
}

/// Dragging the text frame's corner in a full app frame resizes the paragraph box in one history
/// step, and the edit session survives it.
#[test]
fn dragging_a_box_handle_resizes_the_paragraph_box() {
    let mut app = app();
    drag(&mut app, [10.0, 10.0], [110.0, 60.0]);
    let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    let before = box_shape(&app, id).expect("a drag makes paragraph text");
    let steps = app.session.active().unwrap().history.entries().len();
    // Top-left corner: the box keeps its bottom-right corner.
    tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 10.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 20.0, y: 25.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 30.0, y: 30.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 30.0, y: 30.0 }, Modifiers::NONE);
    let after = box_shape(&app, id).expect("still paragraph text");
    assert!(after.2 < before.2 && after.3 < before.3, "the box shrank: {before:?} -> {after:?}");
    assert_eq!(app.session.active().unwrap().history.entries().len(), steps, "the whole drag is one history step");
    assert!(app.ui.text_edit.is_some(), "the edit session survives the drag");
}

#[test]
fn empty_new_layer_is_deleted_on_commit() {
    let mut app = app();
    click(&mut app, 10.0, 50.0, Modifiers::NONE);
    let n = app.session.active().unwrap().doc.layers.len();
    insert(&mut app, "");
    if let Some(e) = app.ui.text_edit.as_mut() {
        e.anchor = 0;
    }
    insert(&mut app, "");
    commit(&mut app);
    assert_eq!(app.session.active().unwrap().doc.layers.len(), n - 1);
}

#[test]
fn double_click_from_move_tool_restores_move_tool_on_commit_and_cancel() {
    let (mut app, _) = variants();
    let ctx = app.ctx().clone();
    let pick = crate::canvas::document_display::CanvasPick {
        at: craft::behavior::kurbo::Point::new(ON_TEXT.0, ON_TEXT.1),
        zoom: f64::from(app.point_zoom()),
        sampling: crate::canvas::document_display::PictureSampling::Exact,
    };
    app.ui.tool = crate::state::Tool::Move;
    assert!(edit_at(&mut app, &ctx, &pick));
    assert_eq!(app.ui.tool, crate::state::Tool::Type);
    assert_eq!(app.ui.text_edit_return_tool, Some(crate::state::Tool::Move));
    commit(&mut app);
    assert_eq!(app.ui.tool, crate::state::Tool::Move, "commit restores the Move tool");
    assert_eq!(app.ui.text_edit_return_tool, None);

    // Also test cancel
    app.ui.tool = crate::state::Tool::Move;
    assert!(edit_at(&mut app, &ctx, &pick));
    assert_eq!(app.ui.tool, crate::state::Tool::Type);
    cancel(&mut app);
    assert_eq!(app.ui.tool, crate::state::Tool::Move, "cancel restores the Move tool");
    assert_eq!(app.ui.text_edit_return_tool, None);

    // Switching tools mid-edit commits without overriding the newly chosen tool
    app.ui.tool = crate::state::Tool::Move;
    assert!(edit_at(&mut app, &ctx, &pick));
    assert_eq!(app.ui.tool, crate::state::Tool::Type);
    assert_eq!(app.ui.text_edit_return_tool, Some(crate::state::Tool::Move));
    app.ui.tool = crate::state::Tool::Brush;
    commit(&mut app);
    assert_eq!(app.ui.tool, crate::state::Tool::Brush, "switching tools keeps the chosen tool");
    assert_eq!(app.ui.text_edit_return_tool, None);

    // Editing from a Layers thumbnail returns to the tool used before the edit as well.
    app.ui.tool = crate::state::Tool::Move;
    edit_active(&mut app, &ctx).unwrap();
    assert_eq!(app.ui.tool, crate::state::Tool::Type);
    assert_eq!(app.ui.text_edit_return_tool, Some(crate::state::Tool::Move));
    commit(&mut app);
    assert_eq!(app.ui.tool, crate::state::Tool::Move, "Layers-thumbnail edit restores the Move tool");
    assert_eq!(app.ui.text_edit_return_tool, None);
}

/// On an aligned closed path, text reaches negative text coordinates and every cluster still
/// lands on the path, so a selection of all of it highlights every cluster.
#[test]
fn closed_path_aligned_selection_highlights_every_visible_cluster() {
    for align in ["center", "right"] {
        let mut app = app();
        app.ui.tool_options.type_align = align.into();
        let path = photocraft_vector::shapes::rect(20.0, 20.0, 200.0, 100.0);
        app.run("path.set", json!({"path":photocraft_engine::vector_cmds::path_json(&path)})).unwrap();
        app.ui.selected_path = Some("work".into());
        click(&mut app, 20.0, 45.0, Modifiers::NONE);
        insert(&mut app, "ssssssssssss");
        let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
        let (l, _, _) = layout(&mut app, id).unwrap();
        assert!(l.bounds().unwrap()[0] < 0.0, "{align} must exercise negative text coordinates");
        let text_layer = text_layer(&app.session.active().unwrap().doc, id).unwrap();
        let rendered = photocraft_text::render::layout_deform(&l, text_layer).unwrap();
        let visible = l.clusters.iter().filter(|c| rendered.place_glyph(f64::from(c.x + c.advance / 2.0)) != photocraft_text::warp::Placement::Hidden).count();
        assert_eq!(visible, l.clusters.len(), "{align}: every cluster is visible on the path");
        let quads = LayerHost::new(&mut app, id).selection_quads(0..l.clusters.len()).len();
        assert_eq!(quads, visible, "{align}: the selection highlights every visible cluster");
    }
}

/// A selected line break, or a selected empty line, shows as a sliver past the line end; warped type draws it too.
#[test]
fn warped_selection_highlights_a_line_break_and_an_empty_line() {
    use craft::text::ui::editor::TextEditorHost as _;
    for warp in [false, true] {
        let mut app = app();
        let id = LayerId(app.run("type.create", json!({"text": "AB\n\nCD", "size": 40, "x": 50, "y": 100})).unwrap()["layer"].as_u64().unwrap());
        if warp {
            app.run("type.warpText", json!({"style": "arc", "bend": 50})).unwrap();
        }
        let mut host = LayerHost::new(&mut app, id);
        // "AB" and its break, only the break, and only the empty line's break.
        let with_glyphs = host.selection_quads(0..3).len();
        let break_only = host.selection_quads(2..3).len();
        let empty_line = host.selection_quads(3..4).len();
        // Unwarped, a line's selection is one quad; warped, each glyph bends alone and the break is one more.
        assert_eq!(with_glyphs, if warp { 3 } else { 1 }, "warp {warp}: the glyphs and the break are highlighted");
        assert_eq!(break_only, 1, "warp {warp}: a selected break is highlighted");
        assert_eq!(empty_line, 1, "warp {warp}: a selected empty line is highlighted");
    }
}

/// #19136: with `lowerHalf` the break sliver of a lower line is shown or hidden by the lower run's one lap,
/// not the first line's. Right-aligned type ends every line at x 0; a closed path just longer than the
/// first line leaves no room after that line's end, while the short second line has room past its end.
#[test]
fn a_lower_half_line_break_is_highlighted_by_its_own_run() {
    let square = |app: &mut PhotocraftApp, side: f64| {
        let (a, b) = (20.0, 20.0 + side);
        let path = json!({"subpaths": [{"closed": true, "knots": [[a, a], [b, a], [b, b], [a, b]]}]});
        app.run("path.set", json!({"name": "work", "path": path})).unwrap();
    };
    let mut app = app();
    // A path far longer than the text, to measure the right-aligned lines.
    square(&mut app, 1000.0);
    let id =
        LayerId(app.run("type.create", json!({"text": "MMMMMM\nAB\nC", "size": 40, "x": 50, "y": 100, "align": "right"})).unwrap()["layer"].as_u64().unwrap());
    app.run("type.attachToPath", json!({"start": 0})).unwrap();
    let (l, _, _) = layout(&mut app, id).unwrap();
    let first = &l.lines[0];
    assert!(first.x1.abs() < 1e-3 && l.lines[1].x1.abs() < 1e-3, "right-aligned lines end at x 0: {:?}", l.lines);
    let (width, height) = (f64::from(first.x1 - first.x0), f64::from(first.ascent + first.descent));
    // Room for the first line and a quarter of a break sliver past its end.
    app.run("type.detachFromPath", json!({})).unwrap();
    square(&mut app, (width + height / 16.0) / 4.0);
    app.run("type.attachToPath", json!({"start": 0})).unwrap();
    app.run("type.setPathPlacement", json!({"lowerHalf": true})).unwrap();
    let mut host = LayerHost::new(&mut app, id);
    // The first line's own break is past the path's end; the second line's break is well inside its run.
    assert_eq!(host.selection_quads(6..7).len(), 0, "the first line's break has no room on the upper run");
    assert_eq!(host.selection_quads(9..10).len(), 1, "the second line's break shows on the lower run");
}

/// A pasted CRLF is stored as one line break, so the editor's count and the caret stop at the end of what was
/// inserted, not one past it per pair.
#[test]
fn a_crlf_paste_counts_and_places_the_caret_as_stored() {
    let mut app = app();
    click(&mut app, 100.0, 100.0, Modifiers::NONE);
    let layer = LayerId(app.ui.text_edit.as_ref().expect("editing").layer);
    let added = LayerHost::new(&mut app, layer).replace(0..0, "A\r\nB\rC", craft::text::ui::editor::EditKind::Pasted);
    // A new layer holds its placeholder after the insertion point.
    assert!(layer_text(&app).starts_with("A\nB\nC"), "{:?}", layer_text(&app));
    let added = added.expect("the paste is taken");
    assert_eq!(added.range, 0..5, "five characters were stored");
    assert_eq!(added.selection.caret, 5, "the caret goes after them");
    assert_eq!(app.ui.text_edit.as_ref().expect("editing").caret, 5, "the caret ends after the C");
}

#[test]
fn stationary_hover_follows_scratch_recovery_without_an_edit() {
    use super::layout::{HoverLayouts, hover_hit_layer};
    use crate::canvas::document_display::{CanvasPick, PictureSampling};

    let mut app = app();
    let id = stacked_variant(&mut app, "Ink");
    let pick = CanvasPick { at: craft::behavior::kurbo::Point::new(350.5, 180.5), zoom: 1.0, sampling: PictureSampling::Exact };
    let mut hover = HoverLayouts::default();
    assert_eq!(hover_hit_layer(&mut app, &mut hover, &pick), None);

    // Model a recovered tile outside the layout, leaving the document revision unchanged.
    let doc = std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
    let photocraft_doc::LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content else { panic!("expected type layer") };
    let mut cache = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
    cache.fill_rect(photocraft_geom::Rect::new(350, 180, 351, 181), &[1.0; 4]);
    t.cache = Some(cache);
    crate::scratch_reads::tests::simulate_read_error_transition();
    assert_eq!(hover_hit_layer(&mut app, &mut hover, &pick), Some(id));
}
