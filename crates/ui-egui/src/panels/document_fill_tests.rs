//! #30104: the Document page's Fill control replaces the Background's fill. On a Background nobody painted on it is a
//! swatch and a dropdown (White, Black, Transparent, Background Color, a separator, Custom…); every choice is one
//! `Replace Background` step of `document.replaceBackground`. After painting it is greyed.
//!
//! The engine command's tests are here too: the issue names this one test file.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::{By, NodeT as _, Queryable as _};
use egui_kittest::{Harness, Node};
use photocraft_doc::{Document, LayerId};
use serde_json::{Value, json};

use super::{FillRow, properties};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const COMMAND: &str = "document.replaceBackground";

/// The five fills as the command names them, with the colour each leaves at a pixel (`None`: no Background).
const FILLS: [(&str, Option<[u8; 3]>); 5] =
    [("white", Some([255; 3])), ("black", Some([0; 3])), ("backgroundColor", Some([32, 96, 160])), ("transparent", None), ("custom", Some([255, 0, 0]))];

fn params(fill: &str) -> Value {
    if fill == "custom" { json!({"fill": fill, "color": "#ff0000"}) } else { json!({"fill": fill}) }
}

/// An 800 x 600 px 8-bit RGB document with a Background of `background`, the toolbox background colour 32, 96, 160.
fn app(background: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "resolution": 72, "background": background})).unwrap();
    app.run("tools.setColors", json!({"background": "#2060a0"})).unwrap();
    app
}

fn show(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(300.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| properties(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn harness() -> H {
    show(app("white"))
}

fn doc(h: &H) -> std::sync::Arc<Document> {
    h.state().session.active().unwrap().doc.clone()
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn last_step(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_owned)
}

/// The bottom layer's pixel as 8-bit RGBA.
fn pixel(doc: &Document, x: i32, y: i32) -> [u8; 4] {
    doc.layers[0].surface().unwrap().rgba(x, y).map(|v| (v * 255.0).round() as u8)
}

/// Three places on the canvas: a whole tile, and the tiles the right and bottom edges cut.
const PLACES: [(i32, i32); 3] = [(3, 3), (799, 300), (400, 599)];

fn all_are(doc: &Document, rgba: [u8; 4]) -> bool {
    PLACES.iter().all(|&(x, y)| pixel(doc, x, y) == rgba)
}

fn dropdown(h: &H) -> Node<'_> {
    h.get_by_role_and_label(Role::ComboBox, "Fill")
}

fn swatch(h: &H) -> Node<'_> {
    h.get_by_role_and_label(Role::ColorWell, "Fill Color")
}

fn shown(h: &H) -> Option<String> {
    dropdown(h).accesskit_node().value()
}

/// The open list's options, top to bottom, each with its row.
fn options(h: &H) -> Vec<(String, egui::Rect)> {
    let mut rows: Vec<(String, egui::Rect)> =
        h.query_all(By::new().role(Role::ListBoxOption)).filter_map(|n| n.accesskit_node().label().map(|l| (l, n.rect()))).collect();
    rows.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    rows
}

/// The open list's options by name, top to bottom.
fn rows(h: &H) -> Vec<String> {
    options(h).into_iter().map(|(name, _)| name).collect()
}

fn open(h: &mut H) {
    dropdown(h).click();
    h.run_steps(4);
}

/// Picks `entry` in the dropdown.
fn pick(h: &mut H, entry: &str) {
    open(h);
    h.get_by_role_and_label(Role::ListBoxOption, entry).click();
    h.run_steps(4);
}

/// A blue square painted on the Background.
fn paint(app: &mut PhotocraftApp) {
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 50, "height": 50})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
}

fn picker(h: &H) -> Option<craft::ui::dialog::DialogId> {
    crate::color_picker_ui::top(h.state())
}

fn picker_rgb(h: &H) -> [u8; 3] {
    let id = picker(h).expect("the colour picker is open");
    crate::color_picker_ui::testing::current(h.state(), id).unwrap().color.to_rgb_array().map(|v| (v * 255.0).round() as u8)
}

#[test]
fn an_unpainted_white_background_enables_fill_and_shows_white() {
    let h = harness();
    assert!(!dropdown(&h).accesskit_node().is_disabled(), "the dropdown is enabled");
    assert!(!swatch(&h).accesskit_node().is_disabled(), "the swatch is enabled");
    assert_eq!(shown(&h).as_deref(), Some("White"));
    assert_eq!(FillRow::of(h.state(), &doc(&h)), FillRow::Unpainted([1.0; 3]), "the swatch is white");
}

#[test]
fn a_black_or_custom_background_shows_its_colour() {
    let mut h = harness();
    for (fill, name, rgb) in
        [("black", "Black", [0.0; 3]), ("custom", "Custom…", [1.0, 0.0, 0.0]), ("backgroundColor", "Custom…", [32.0, 96.0, 160.0].map(|v| v / 255.0))]
    {
        h.state_mut().run(COMMAND, params(fill)).unwrap();
        h.run_steps(4);
        assert_eq!(shown(&h).as_deref(), Some(name), "{fill}");
        assert_eq!(FillRow::of(h.state(), &doc(&h)), FillRow::Unpainted(rgb), "{fill}: the swatch's colour");
        assert!(!dropdown(&h).accesskit_node().is_disabled(), "{fill}: still enabled");
    }
}

#[test]
fn the_dropdown_lists_white_black_transparent_background_color_then_custom() {
    let mut h = harness();
    open(&mut h);
    assert_eq!(rows(&h), ["White", "Black", "Transparent", "Background Color", "Custom…"]);
    // The separator: the rows follow each other directly, except that Custom… starts a separator's height lower.
    let gaps: Vec<f32> = options(&h).windows(2).map(|pair| pair[1].1.top() - pair[0].1.bottom()).collect();
    assert!(gaps[..3].iter().all(|gap| (gap - gaps[0]).abs() < 0.5), "the first four rows are evenly spaced: {gaps:?}");
    assert!(gaps[3] > gaps[0] + 2.0, "a separator stands before Custom…: {gaps:?}");
}

#[test]
fn white_black_and_background_color_fill_the_background() {
    for (first, entry, rgb) in [("black", "White", [255; 3]), ("white", "Black", [0; 3]), ("white", "Background Color", [32, 96, 160])] {
        let mut h = show(app(first));
        let before = doc(&h);
        pick(&mut h, entry);
        let after = doc(&h);
        assert!(all_are(&after, [rgb[0], rgb[1], rgb[2], 255]), "{entry}: {:?}", PLACES.map(|(x, y)| pixel(&after, x, y)));
        assert!(after.is_background(before.layers[0].id), "{entry}: the same layer is still the Background");
        assert_eq!(after.layers.len(), 1, "{entry}");
        assert_eq!(after.layers[0].name, before.layers[0].name, "{entry}");
    }
}

#[test]
fn transparent_replaces_the_background_with_an_empty_layer_1() {
    let mut h = harness();
    pick(&mut h, "Transparent");
    let after = doc(&h);
    assert!(after.background().is_none(), "no Background is left");
    assert_eq!(after.layers.len(), 1);
    let layer = &after.layers[0];
    assert_eq!(layer.name, "Layer 1");
    assert_eq!(layer.locks, photocraft_doc::Locks::default(), "a normal layer, nothing locked");
    assert!(all_are(&after, [0; 4]), "empty: {:?}", PLACES.map(|(x, y)| pixel(&after, x, y)));
    assert!(!layer.surface().unwrap().has_content());
}

#[test]
fn custom_opens_the_picker_at_the_current_colour() {
    let mut h = harness();
    pick(&mut h, "Custom…");
    assert_eq!(picker_rgb(&h), [255; 3], "the picker starts on the Background's white");
    assert_eq!(steps(&h), 0, "opening it changes nothing");
    // From the swatch, on another colour.
    let mut h = show(app("black"));
    swatch(&h).click();
    h.run_steps(4);
    assert_eq!(picker_rgb(&h), [0; 3], "the picker starts on the Background's black");
}

#[test]
fn ok_fills_with_the_picked_colour() {
    let mut h = harness();
    let background = doc(&h).layers[0].id;
    pick(&mut h, "Custom…");
    let id = picker(&h).unwrap();
    crate::color_picker_ui::testing::set_color(h.state_mut(), id, "#ff0000");
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(4);
    let after = doc(&h);
    assert!(all_are(&after, [255, 0, 0, 255]), "{:?}", PLACES.map(|(x, y)| pixel(&after, x, y)));
    assert!(after.is_background(background));
    assert_eq!(shown(&h).as_deref(), Some("Custom…"));
    assert_eq!(FillRow::of(h.state(), &after), FillRow::Unpainted([1.0, 0.0, 0.0]), "the swatch is red");
    assert_eq!((steps(&h), last_step(h.state()).as_deref()), (1, Some("Replace Background")));
}

/// While the dropdown reads Custom…, picking Custom… again asks for another colour, starting from the current one.
#[test]
fn custom_can_be_picked_again_for_another_colour() {
    let mut h = harness();
    h.state_mut().run(COMMAND, params("custom")).unwrap();
    h.run_steps(4);
    assert_eq!(shown(&h).as_deref(), Some("Custom…"));
    pick(&mut h, "Custom…");
    assert_eq!(picker_rgb(&h), [255, 0, 0], "the picker starts on the Background's red");
    let id = picker(&h).unwrap();
    crate::color_picker_ui::testing::set_color(h.state_mut(), id, "#00ff00");
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(4);
    assert!(all_are(&doc(&h), [0, 255, 0, 255]));
}

#[test]
fn cancel_changes_nothing_and_adds_no_step() {
    let mut h = harness();
    let before = doc(&h);
    pick(&mut h, "Custom…");
    let id = picker(&h).unwrap();
    crate::color_picker_ui::testing::set_color(h.state_mut(), id, "#ff0000");
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
    h.run_steps(4);
    assert_eq!(doc(&h), before);
    assert_eq!(steps(&h), 0);
    assert_eq!(shown(&h).as_deref(), Some("White"));
}

#[test]
fn each_choice_is_one_replace_background_step_undone_in_one() {
    for (fill, _) in FILLS {
        let mut app = app("#336699");
        let before = app.session.active().unwrap().doc.clone();
        let past = app.session.active().unwrap().history.past_len();
        app.run(COMMAND, params(fill)).unwrap();
        let st = app.session.active().unwrap();
        assert_ne!(st.doc, before, "{fill}");
        assert_eq!(st.history.past_len(), past + 1, "{fill}: one step");
        assert_eq!(last_step(&app).as_deref(), Some("Replace Background"), "{fill}");
        app.run("edit.undo", json!({})).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(st.doc, before, "{fill}: one undo restores the pixels, the layers and the Background");
        assert!(st.doc.is_background(before.layers[0].id), "{fill}");
    }
    // From the dropdown too: one step per pick.
    let mut h = harness();
    for (n, entry) in ["Black", "Background Color", "Transparent"].into_iter().enumerate() {
        pick(&mut h, entry);
        assert_eq!((steps(&h), last_step(h.state()).as_deref()), (n + 1, Some("Replace Background")), "{entry}");
    }
}

#[test]
fn painting_on_the_background_greys_fill() {
    let mut h = harness();
    paint(h.state_mut());
    h.run_steps(4);
    assert!(dropdown(&h).accesskit_node().is_disabled(), "the dropdown is greyed");
    assert!(swatch(&h).accesskit_node().is_disabled(), "the swatch is greyed");
    assert_eq!(shown(&h).as_deref(), Some("Background Color"));
    let (before, past) = (doc(&h), steps(&h));
    dropdown(&h).click();
    h.run_steps(4);
    assert!(rows(&h).is_empty(), "a greyed dropdown does not open");
    swatch(&h).click();
    h.run_steps(4);
    assert!(picker(&h).is_none(), "a greyed swatch opens no picker");
    assert_eq!((doc(&h), steps(&h)), (before.clone(), past));
    assert_eq!(pixel(&before, 120, 120), [0, 0, 255, 255], "the painted pixels stay");
    assert_eq!(pixel(&before, 3, 3), [255; 4]);
}

/// Paint in a tile the canvas edge cuts counts too, and so does paint of the fill's own colour's neighbour.
#[test]
fn paint_anywhere_on_the_canvas_greys_fill() {
    for (x, y) in [(0, 0), (795, 300), (400, 597), (799, 599)] {
        let mut app = app("white");
        app.run("select.rect", json!({"x": x, "y": y, "width": 1, "height": 1})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#fffffe"})).unwrap();
        let doc = app.session.active().unwrap().doc.clone();
        assert_eq!(photocraft_engine::background_cmds::background_fill(&doc), None, "one pixel at {x}, {y}");
        assert!(matches!(FillRow::of(&app, &doc), FillRow::Painted(_)), "{x}, {y}");
        assert!(!app.session.is_enabled(COMMAND), "{x}, {y}");
    }
}

#[test]
fn the_command_does_the_same_without_the_gui() {
    for (fill, rgb) in FILLS {
        let mut app = app("black");
        let background = app.session.active().unwrap().doc.layers[0].id;
        let out = app.run(COMMAND, params(fill)).unwrap();
        let doc = app.session.active().unwrap().doc.clone();
        assert_eq!(out["fill"], fill);
        assert_eq!(out["layer"].as_u64(), Some(doc.layers[0].id.0), "{fill}: the layer it left");
        match rgb {
            Some([r, g, b]) => {
                assert!(all_are(&doc, [r, g, b, 255]), "{fill}: {:?}", PLACES.map(|(x, y)| pixel(&doc, x, y)));
                assert!(doc.is_background(background), "{fill}: it stays the Background");
            }
            None => {
                assert!(doc.background().is_none() && doc.layers[0].name == "Layer 1" && all_are(&doc, [0; 4]), "{fill}");
                assert_ne!(doc.layers[0].id, background, "a new layer");
                assert_eq!(app.session.active().unwrap().active_layer, Some(doc.layers[0].id), "the new layer is the active one");
            }
        }
    }
    // A colour as numbers, and layers above the Background stay where they are.
    let mut app = app("white");
    let above = app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap()["layer"].as_u64().unwrap();
    app.run(COMMAND, json!({"fill": "custom", "color": [0.0, 1.0, 0.0]})).unwrap();
    assert!(all_are(&app.session.active().unwrap().doc, [0, 255, 0, 255]));
    app.run(COMMAND, json!({"fill": "transparent"})).unwrap();
    let st = app.session.active().unwrap();
    let names: Vec<&str> = st.doc.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Layer 2", "Layer 1"], "the next free name, below the other layer");
    assert_eq!(st.active_layer, Some(LayerId(above)), "the active layer stays active");
}

#[test]
fn the_command_refuses_with_a_reason_where_the_control_is_greyed() {
    let refused = |app: &mut PhotocraftApp, why: &str| {
        let before = app.session.active().map(|st| (st.doc.clone(), st.history.past_len()));
        for (fill, _) in FILLS {
            let e = app.run(COMMAND, params(fill)).unwrap_err();
            assert!(e.contains(why), "{fill}: {e}");
        }
        assert_eq!(app.session.active().map(|st| (st.doc.clone(), st.history.past_len())), before, "{why}: nothing changed");
        assert!(!app.session.is_enabled(COMMAND), "{why}");
    };
    let mut painted = app("white");
    paint(&mut painted);
    refused(&mut painted, "painted");
    refused(&mut app("transparent"), "no Background");
    let mut none = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    refused(&mut none, "no document");
    // Not measured (#30104): other modes and depths keep the greyed control, so the command refuses there.
    for new in [json!({"mode": "gray"}), json!({"depth": 16}), json!({"mode": "cmyk"})] {
        let mut other = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        other.run("file.new", new).unwrap();
        refused(&mut other, "8-bit RGB");
    }
}

#[test]
fn bad_params_are_refused_and_change_nothing() {
    let mut app = app("white");
    let before = app.session.active().unwrap().doc.clone();
    for bad in [
        json!({}),
        json!(null),
        json!(7),
        json!("white"),
        json!([]),
        json!({"fill": "pink"}),
        json!({"fill": 7}),
        json!({"fill": null}),
        json!({"fill": ["white"]}),
        json!({"fill": "custom"}),
        json!({"fill": "custom", "color": null}),
        json!({"fill": "custom", "color": "red"}),
        json!({"fill": "custom", "color": "#ff00"}),
        json!({"fill": "custom", "color": "#ff0000ff"}),
        json!({"fill": "custom", "color": "##ff0000"}),
        json!({"fill": "custom", "color": [1, 0]}),
        json!({"fill": "custom", "color": [1, 0, 0, 1]}),
        json!({"fill": "custom", "color": [2, 0, 0]}),
        json!({"fill": "custom", "color": ["a", 0, 0]}),
        json!({"fill": "custom", "color": 255}),
        json!({"fill": "white", "color": "#ff0000"}),
        json!({"fill": "white", "colour": "#ff0000"}),
    ] {
        let e = app.run(COMMAND, bad.clone());
        assert!(e.is_err(), "{bad} ran: {e:?}");
        let st = app.session.active().unwrap();
        assert_eq!((&st.doc, st.history.past_len()), (&before, 0), "{bad}: nothing changed");
    }
}

/// Not measured in the reference; what this implementation does. "Painted" is read from the pixels: the Background
/// holds more than one colour. So undoing the paint enables Fill again.
#[test]
fn undoing_the_paint_enables_fill_again() {
    let mut h = harness();
    paint(h.state_mut());
    h.run_steps(4);
    assert!(dropdown(&h).accesskit_node().is_disabled());
    for _ in 0..3 {
        h.state_mut().run("edit.undo", json!({})).unwrap();
    }
    h.run_steps(4);
    assert!(!dropdown(&h).accesskit_node().is_disabled());
    assert_eq!(shown(&h).as_deref(), Some("White"));
}

#[test]
fn fill_works_by_keyboard_and_has_translated_names() {
    // The dropdown: Enter opens it, the arrows move, Enter picks.
    let mut h = harness();
    dropdown(&h).focus();
    h.run_steps(4);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(!rows(&h).is_empty(), "Enter opens the list");
    h.key_press(Key::ArrowDown);
    h.run_steps(4);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(all_are(&doc(&h), [0, 0, 0, 255]), "the entry after White is Black");
    assert_eq!(shown(&h).as_deref(), Some("Black"));
    // The swatch: Enter and Space open the picker.
    for key in [Key::Enter, Key::Space] {
        let mut h = harness();
        swatch(&h).focus();
        h.run_steps(4);
        assert!(swatch(&h).is_focused(), "the swatch takes the focus");
        h.key_press(key);
        h.run_steps(4);
        assert!(picker(&h).is_some(), "{key:?} on the swatch opens the picker");
    }
    // Both are reached by Tab, the swatch before the dropdown.
    let mut h = harness();
    h.get_by_role_and_label(Role::ComboBox, "Depth").focus();
    h.run_steps(4);
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert!(swatch(&h).is_focused(), "Tab from Depth reaches the swatch");
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert!(dropdown(&h).is_focused(), "and then the dropdown");
    // Translated names and value; the greyed state is exposed on both.
    use crate::i18n::{fixture_lang, with_language};
    let catalog = "\tFill\tFüllung\n\tFill Color\tFüllfarbe\n\tWhite\tWeiß\n\tBackground Color\tHintergrundfarbe\n";
    with_language(fixture_lang("de", catalog), || {
        let mut h = harness();
        let dropdown = h.get_by_role_and_label(Role::ComboBox, "Füllung");
        assert_eq!(dropdown.accesskit_node().value().as_deref(), Some("Weiß"));
        assert!(!dropdown.accesskit_node().is_disabled());
        assert!(!h.get_by_role_and_label(Role::ColorWell, "Füllfarbe").accesskit_node().is_disabled());
        paint(h.state_mut());
        h.run_steps(4);
        let dropdown = h.get_by_role_and_label(Role::ComboBox, "Füllung");
        assert_eq!(dropdown.accesskit_node().value().as_deref(), Some("Hintergrundfarbe"));
        assert!(dropdown.accesskit_node().is_disabled());
        assert!(h.get_by_role_and_label(Role::ColorWell, "Füllfarbe").accesskit_node().is_disabled());
    });
}

/// Not measured, so as before this change: without a Background the row is enabled, has the one entry Background Color
/// and no swatch, and picking it runs nothing.
#[test]
fn a_document_without_a_background_keeps_todays_fill_row() {
    let mut h = show(app("transparent"));
    let before = doc(&h);
    assert!(!dropdown(&h).accesskit_node().is_disabled());
    assert_eq!(shown(&h).as_deref(), Some("Background Color"));
    assert!(h.query_by_role_and_label(Role::ColorWell, "Fill Color").is_none(), "no swatch");
    open(&mut h);
    assert_eq!(rows(&h), ["Background Color"]);
    h.get_by_role_and_label(Role::ListBoxOption, "Background Color").click();
    h.run_steps(4);
    assert_eq!((doc(&h), steps(&h)), (before, 0));
}

/// Not measured, so as before this change: a Background in a document that is not 8-bit RGB keeps the greyed row.
#[test]
fn other_modes_and_depths_keep_the_greyed_fill_row() {
    for new in [json!({"mode": "gray"}), json!({"depth": 16})] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", new.clone()).unwrap();
        let h = show(app);
        assert!(dropdown(&h).accesskit_node().is_disabled(), "{new}");
        assert_eq!(shown(&h).as_deref(), Some("Background Color"), "{new}");
        assert!(h.query_by_role_and_label(Role::ColorWell, "Fill Color").is_none(), "{new}: no swatch");
    }
}

/// The panel asks every frame, and the last answer is kept for its state of the pixels: a different state is read
/// again, and asking about the first again after the other gives the first's answer (the reuse itself is
/// `asking_again_reads_no_pixel_until_they_change` in engine-core).
#[test]
fn the_kept_colour_follows_the_pixels_not_the_last_question() {
    use photocraft_engine::background_cmds::background_fill;
    let mut app = app("white");
    let unpainted = app.session.active().unwrap().doc.clone();
    let first = background_fill(&unpainted);
    assert_eq!(first, Some([1.0; 4]));
    assert_eq!(background_fill(&unpainted), first, "asked again");
    paint(&mut app);
    let painted = app.session.active().unwrap().doc.clone();
    assert_eq!(background_fill(&painted), None, "the painted pixels are not one colour");
    assert_eq!(background_fill(&unpainted), first, "the unpainted state gives its own answer again");
    assert_eq!(background_fill(&painted), None);
}

/// A picker opened on one document does not fill another that became active while it was open (an OS Open event).
#[test]
fn ok_after_another_document_became_active_changes_neither() {
    let mut h = harness();
    let first = doc(&h);
    pick(&mut h, "Custom…");
    let id = picker(&h).unwrap();
    crate::color_picker_ui::testing::set_color(h.state_mut(), id, "#ff0000");
    h.state_mut().run("file.new", json!({"width": 800, "height": 600, "resolution": 72, "background": "white"})).unwrap();
    let second = doc(&h);
    let past = steps(&h);
    assert_eq!(picker(&h), Some(id), "the picker is still open on the first document");
    let _ = crate::dialogs::testing::confirm(h.state_mut(), id);
    h.run_steps(4);
    assert_eq!((doc(&h), steps(&h)), (second, past), "the active document is left alone");
    assert_eq!(h.state().session.documents().iter().find(|st| st.doc.id == first.id).map(|st| st.doc.clone()), Some(first), "and so is the first");
}
