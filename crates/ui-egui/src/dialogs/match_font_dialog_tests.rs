//! Type › Match Font… (#17510) in the desktop app: the menu item's greying, the window's box on
//! the canvas (default place, reset on every opening, corner/side/inside drags, no flip), a row's
//! display-only preview on the selected type layers, OK as one "Set Character Style" state plus the
//! Type tool's default font, Cancel, and the stars as font favourites.

use egui::Modifiers;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use super::*;
use crate::canvas::testing::{clear_of_dialogs, move_to, press, release};

/// A 1000×500 white document with "Handgloves" in `family` inside the default box; returns its layer.
fn app_with(family: &str) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 500, "background": "white"})).unwrap();
    let id = app.run("type.create", json!({"x": 200, "y": 280, "text": "Handgloves", "size": 72, "font": family, "color": "#000000"})).unwrap()["layer"]
        .as_u64()
        .map(LayerId)
        .unwrap();
    (app, id)
}

fn opened(app: &mut PhotocraftApp) -> Value {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, json!({})).unwrap();
    inspect(app).expect("the window is open")
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn family_of(doc: &photocraft_doc::Document, id: LayerId) -> String {
    match &doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.char_runs()[0].style.font_family.clone(),
        _ => panic!("layer {} is not a type layer", id.0),
    }
}

fn shown_box(app: &PhotocraftApp) -> [f64; 4] {
    serde_json::from_value(inspect(app).unwrap()["box"].clone()).unwrap()
}

/// The first result of a family other than `not`.
fn other_family(found: &Value, not: &str) -> Value {
    found["results"].as_array().unwrap().iter().find(|r| r["family"] != not).cloned().unwrap_or_else(|| panic!("no family but {not} in {found}"))
}

/// The window as after a search that found Inter and JetBrains Mono, without running one: a real search compares every
/// installed face and takes seconds (`a_row_previews_on_the_selected_type_layers_and_ok_applies_it_in_one_state` runs it).
fn searched(app: &mut PhotocraftApp) -> Value {
    let found = ["Inter", "JetBrains Mono"].map(|family| FontMatch { family: family.into(), style: "Regular".into(), postscript_name: None, score: 0.0 });
    finish(app, Ok(found.into()));
    inspect(app).expect("the window is open")
}

#[test]
fn the_menu_item_is_greyed_without_a_document_and_while_text_is_edited() {
    let empty = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    assert!(!crate::menus::is_enabled(&empty, COMMAND), "no document");
    let (mut app, id) = app_with("Inter");
    assert!(crate::menus::is_enabled(&app, COMMAND), "a document with a type layer");
    app.run("layer.new.layer", json!({})).unwrap();
    assert!(crate::menus::is_enabled(&app, COMMAND), "a pixel layer active");
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret: 0,
        anchor: 0,
        session: "match-font".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
    assert!(!crate::menus::is_enabled(&app, COMMAND), "text being edited");
    assert!(open(&mut app).is_err(), "the window does not open while text is edited");
    assert!(inspect(&app).is_none());
}

#[test]
fn every_opening_puts_the_box_back_and_keeps_the_type_option() {
    let (mut app, _) = app_with("Inter");
    let first = opened(&mut app);
    assert_eq!(first["box"], json!([100.0, 62.5, 800.0, 375.0]), "centred, 80 % × 75 %");
    assert_eq!(first["script"], "roman", "Roman by default");
    assert_eq!(first["okEnabled"], false, "OK is greyed before the first search");
    set_field(&mut app, "box", json!([10, 10, 200, 100])).unwrap();
    set_field(&mut app, "script", json!("japanese")).unwrap();
    cancel(&mut app);
    let again = opened(&mut app);
    assert_eq!(again["box"], first["box"], "the box is reset on every opening");
    assert_eq!(again["script"], "japanese", "the Type Option is kept for the session");
}

#[test]
fn drags_on_the_canvas_move_and_resize_the_box_without_flipping_it() {
    let (mut app, _) = app_with("Inter");
    opened(&mut app);
    let [x, y, w, h] = shown_box(&app);
    let (x1, y1) = (x + w, y + h);

    // The bottom-right corner: the top-left corner stays.
    press(&mut app, [x1, y1], Modifiers::NONE);
    move_to(&mut app, [x1 + 40.0, y1 + 30.0], Modifiers::NONE);
    release(&mut app, [x1 + 40.0, y1 + 30.0], Modifiers::NONE);
    let [cx, cy, cw, ch] = shown_box(&app);
    assert_eq!([cx, cy], [x, y], "the opposite corner stays");
    assert!(cw > w && ch > h, "the box grew: {:?}", shown_box(&app));
    let after_corner = inspect(&app).unwrap();
    assert!(after_corner["searching"] == true || after_corner["searched"] == true, "a box change searches again: {after_corner}");

    // The left side dragged past the right one stops short of it: no flip.
    let [x, y, w, h] = shown_box(&app);
    press(&mut app, [x, y + h / 2.0], Modifiers::NONE);
    move_to(&mut app, [x + w + 300.0, y + h / 2.0], Modifiers::NONE);
    release(&mut app, [x + w + 300.0, y + h / 2.0], Modifiers::NONE);
    let [sx, sy, sw, sh] = shown_box(&app);
    assert!((sx + sw - (x + w)).abs() < 1e-9, "the right side stays");
    assert!(sw > 0.0 && sw <= MIN_SIDE, "the box keeps a few pixels of width: {sw}");
    assert_eq!([sy, sh], [y, h], "a side drag moves only that side");

    // A drag inside moves the whole box: a box wide enough that the press is clear of its side handles, and the
    // press panned clear of the window, which opens over the middle of the canvas.
    set_field(&mut app, "box", json!([100, 100, 400, 300])).unwrap();
    let before = shown_box(&app);
    let inside = [before[0] + 60.0, before[1] + 150.0];
    clear_of_dialogs(&mut app, inside);
    press(&mut app, inside, Modifiers::NONE);
    move_to(&mut app, [inside[0] + 50.0, inside[1] + 20.0], Modifiers::NONE);
    release(&mut app, [inside[0] + 50.0, inside[1] + 20.0], Modifiers::NONE);
    let moved = shown_box(&app);
    assert_eq!([moved[2], moved[3]], [before[2], before[3]], "a move keeps the size");
    assert!(moved[0] > before[0] && moved[1] > before[1], "{moved:?} moved from {before:?}");
}

#[test]
fn a_row_previews_on_the_selected_type_layers_and_ok_applies_it_in_one_state() {
    let (mut app, first) = app_with("Inter");
    let second = LayerId(app.run("type.create", json!({"x": 40, "y": 450, "text": "Second", "size": 24, "font": "Inter"})).unwrap()["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layers": [first.0, second.0]})).unwrap();
    opened(&mut app);
    let found = command(&mut app, "search").unwrap();
    assert_eq!(found["okEnabled"], true);
    assert_eq!(found["selected"], found["results"][0]["name"], "the first row is highlighted");
    assert_eq!(found["previewing"], Value::Null, "the highlight alone previews nothing");
    let row = other_family(&found, "Inter");
    let family = row["family"].as_str().unwrap().to_string();
    let before = past(&app);

    set_field(&mut app, "font", row["name"].clone()).unwrap();
    let (shown, _) = crate::type_font_preview::display_doc(&mut app, 0).expect("the canvas shows a preview");
    assert_eq!((family_of(&shown, first), family_of(&shown, second)), (family.clone(), family.clone()), "both selected layers are previewed");
    let doc = app.session.active().unwrap().doc.clone();
    assert_eq!(family_of(&doc, first), "Inter", "the preview leaves the document alone");
    assert_eq!(past(&app), before, "a preview adds no History state");

    command(&mut app, "ok").unwrap();
    assert!(inspect(&app).is_none(), "OK closes the window");
    let doc = app.session.active().unwrap().doc.clone();
    assert_eq!((family_of(&doc, first), family_of(&doc, second)), (family.clone(), family.clone()));
    assert_eq!(past(&app), before + 1, "one state for both layers");
    assert_eq!(app.session.active().unwrap().history.entries().last().map(String::as_str), Some("Set Character Style"));
    assert_eq!(app.ui.tool_options.type_font, family, "the face becomes the Type tool's default font");
    assert_eq!(app.ui.tool_options.type_style, row["style"].as_str().unwrap());
}

#[test]
fn cancel_drops_the_preview_and_changes_nothing() {
    let (mut app, id) = app_with("Inter");
    let default_font = app.ui.tool_options.type_font.clone();
    opened(&mut app);
    let found = searched(&mut app);
    let row = other_family(&found, "Inter");
    let before = past(&app);
    set_field(&mut app, "font", row["name"].clone()).unwrap();
    assert!(crate::type_font_preview::shown_family(&app).is_some());
    cancel(&mut app);
    assert!(inspect(&app).is_none());
    assert_eq!(crate::type_font_preview::shown_family(&app), None, "the preview is gone");
    assert_eq!(family_of(&app.session.active().unwrap().doc, id), "Inter");
    assert_eq!(past(&app), before);
    assert_eq!(app.ui.tool_options.type_font, default_font, "the Type tool's default stays");
}

#[test]
fn with_a_pixel_layer_ok_changes_only_the_type_tool_default() {
    let (mut app, id) = app_with("Inter");
    app.run("layer.new.layer", json!({})).unwrap();
    opened(&mut app);
    let found = searched(&mut app);
    let row = other_family(&found, "Inter");
    set_field(&mut app, "font", row["name"].clone()).unwrap();
    assert_eq!(crate::type_font_preview::shown_family(&app), None, "nothing to preview on a pixel layer");
    let before = past(&app);
    command(&mut app, "ok").unwrap();
    assert_eq!(past(&app), before, "no History state");
    assert_eq!(family_of(&app.session.active().unwrap().doc, id), "Inter");
    assert_eq!(app.ui.tool_options.type_font, row["family"].as_str().unwrap());
}

#[test]
fn nothing_found_says_so_and_ok_changes_nothing() {
    let (mut app, id) = app_with("Inter");
    opened(&mut app);
    set_field(&mut app, "box", json!([0, 0, 150, 100])).unwrap();
    let found = command(&mut app, "search").unwrap();
    assert_eq!(found["found"], false, "{found}");
    assert_eq!(found["okEnabled"], true, "OK is enabled once a search has run, even with nothing found");
    let before = past(&app);
    let default_font = app.ui.tool_options.type_font.clone();
    command(&mut app, "ok").unwrap();
    assert!(inspect(&app).is_none());
    assert_eq!(past(&app), before);
    assert_eq!(family_of(&app.session.active().unwrap().doc, id), "Inter");
    assert_eq!(app.ui.tool_options.type_font, default_font);
}

#[test]
fn favorite_buttons_name_their_font_and_report_the_toggled_state() {
    use egui::accesskit::Toggled;
    use egui_kittest::kittest::{NodeT, Queryable};

    let (mut app, _) = app_with("Inter");
    opened(&mut app);
    let found = command(&mut app, "search").unwrap();
    let row = &found["results"][0];
    let label = format!("Favorite: {}", row["name"].as_str().unwrap());
    let mut h =
        egui_kittest::Harness::builder().with_size(egui::vec2(960.0, 660.0)).build_ui_state(|ui, app: &mut Box<PhotocraftApp>| show(app, ui.ctx()), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    for (before, after) in [(Toggled::False, Toggled::True), (Toggled::True, Toggled::False)] {
        let star = h.get_by_label(&label);
        assert_eq!(star.accesskit_node().toggled(), Some(before));
        star.click();
        h.run_steps(3);
        assert_eq!(h.get_by_label(&label).accesskit_node().toggled(), Some(after));
        assert_eq!(inspect(h.state()).unwrap()["selected"], row["name"]);
    }
}

#[test]
fn a_star_toggles_the_font_favourite_and_selects_its_row() {
    let (mut app, _) = app_with("Inter");
    opened(&mut app);
    let found = searched(&mut app);
    let row = other_family(&found, "Inter");
    let family = row["family"].as_str().unwrap().to_string();
    let shown = set_field(&mut app, "favorite", row["name"].clone()).unwrap();
    assert!(photocraft_engine::font_library_cmds::favorite_fonts(&app.session).contains(&family), "the same favourites as the font menu");
    assert_eq!(shown["selected"], row["name"], "the star selects its row too");
    assert!(shown["results"].as_array().unwrap().iter().filter(|r| r["family"] == family.as_str()).all(|r| r["favorite"] == true));
    set_field(&mut app, "favorite", row["name"].clone()).unwrap();
    assert!(!photocraft_engine::font_library_cmds::favorite_fonts(&app.session).contains(&family), "a second click removes it");
}

#[test]
fn bad_control_values_are_refused() {
    let (mut app, _) = app_with("Inter");
    assert!(set_field(&mut app, "script", json!("roman")).is_err(), "closed");
    opened(&mut app);
    for (key, value) in [
        ("script", json!("klingon")),
        ("box", json!([0, 0, 0, 5])),
        ("box", json!("all")),
        ("font", json!("No Such Font Regular")),
        ("favorite", json!(3)),
        ("colour", json!(1)),
    ] {
        assert!(set_field(&mut app, key, value.clone()).is_err(), "{key} = {value}");
    }
    assert!(command(&mut app, "ok").is_err(), "OK before the first search");
    assert!(command(&mut app, "dance").is_err());
}
