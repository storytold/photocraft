//! A double-clicked glyph goes into the text in the font the Glyphs panel shows (#30288).

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerContent;
use photocraft_doc::text::CharStyle;
use photocraft_engine::color_cmds::ColorExt;
use serde_json::json;

use crate::app::framework::BuildApp;
use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

/// Selects characters `anchor..caret` of the active type layer in a text edit and double-clicks the panel's `$`.
fn insert_dollar(h: &mut H, anchor: usize, caret: usize) {
    let app = h.state_mut();
    if app.ui.text_edit.is_none() {
        let ctx = crate::canvas::testing::ctx(app);
        crate::type_tool::edit_active(app, &ctx).unwrap();
    }
    let ed = app.ui.text_edit.as_mut().expect("the edit starts");
    (ed.anchor, ed.caret) = (anchor, caret);
    // Off the cell: its tooltip has the same label.
    h.hover_at(egui::Pos2::ZERO);
    // Longer than the double-click delay, so that the clicks don't add up with those of the glyph before.
    h.run_steps(40);
    // The grid's cell; the recent row above it shows the glyph as well once it was used, and so does the tooltip.
    // Off the middle, which the corner button of a cell with alternates covers.
    let cells = h.get_all_by_role_and_label(egui::accesskit::Role::ListItem, "$, U+0024");
    let at = cells.last().expect("the panel lists the glyph").rect().lerp_inside(egui::vec2(0.1, 0.9));
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false, true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// The text and style of each run of the active type layer.
fn runs(h: &H) -> Vec<(String, CharStyle)> {
    let st = h.state().session.active().unwrap();
    let Some(LayerContent::Text(t)) = st.active_layer.and_then(|id| st.doc.layer(id)).map(|l| &l.content) else { panic!("not a type layer") };
    let mut rest = t.text.as_str();
    t.char_runs()
        .into_iter()
        .map(|run| {
            let (text, after) = rest.split_at(run.len);
            rest = after;
            (text.to_string(), run.style)
        })
        .collect()
}

#[test]
fn a_glyph_goes_in_with_the_font_the_panel_shows() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 60, "text": "ab", "size": 12, "font": "Text Probe"})).unwrap();
    app.run("type.setStyle", json!({"range": [1, 2], "font": "Inter", "variations": {"wght": 650}})).unwrap();
    app.ui.type_panels.glyph_settings.category = "Currency".into();
    app.sync_views();
    let mut h: H = Harness::builder()
        .with_size(egui::vec2(420.0, 600.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .build_app(|ui, app: &mut PhotocraftApp| crate::panels::region_versions::show_panel(app, ui, "glyphs"), app);
    let before = runs(&h);
    let [(_, a), (_, b)] = before.as_slice() else { panic!("two fonts: {before:?}") };
    let (a, b) = (a.clone(), b.clone());

    // Nothing picked: the panel shows the font at the caret, and the glyph takes it with its weight slider value.
    insert_dollar(&mut h, 2, 2);
    assert_eq!(runs(&h), [("a".to_string(), a.clone()), ("b$".to_string(), b.clone())]);
    h.state_mut().run("edit.undo", json!({})).unwrap();

    // A font picked in the panel: a run of its own, and one history state for the text and its font.
    let session = h.state().ui.text_edit.as_ref().expect("the edit runs").session.clone();
    h.state_mut().ui.type_panels.glyph_edit_face = Some((session, ("Inter".into(), "Bold".into())));
    insert_dollar(&mut h, 1, 1);
    let after = runs(&h);
    assert_eq!(after.iter().map(|(text, _)| text.as_str()).collect::<Vec<_>>(), ["a", "$", "b"]);
    assert_eq!((&after[0].1, &after[2].1), (&a, &b), "the text around the glyph keeps its font");
    let glyph = &after[1].1;
    assert_eq!((glyph.font_family.as_str(), glyph.font_style.as_str(), glyph.weight), ("Inter", "Bold", 700));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(runs(&h), before);

    // Over a selection with several fonts the glyph takes the first one, as before.
    insert_dollar(&mut h, 0, 2);
    assert_eq!(runs(&h), [("$".to_string(), a)]);
}

/// An app with the caret at the end of a new type layer "ab"; its layer.
fn app_with_edit() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    let layer = app.run("type.create", json!({"x": 10, "y": 60, "text": "ab", "size": 12})).unwrap()["layer"].as_u64().expect("the new layer");
    app.sync_views();
    let ctx = crate::canvas::testing::ctx(&app);
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("the edit starts");
    (ed.anchor, ed.caret) = (2, 2);
    (app, layer)
}

fn layer_runs(app: &PhotocraftApp, layer: u64) -> Vec<CharStyle> {
    let st = app.session.active().unwrap();
    let Some(LayerContent::Text(t)) = st.doc.layer(photocraft_doc::LayerId(layer)).map(|l| &l.content) else { panic!("not a type layer") };
    t.char_runs().into_iter().map(|run| run.style).collect()
}

#[test]
fn a_glyph_takes_the_settings_waiting_at_the_caret() {
    let (mut app, layer) = app_with_edit();
    crate::type_tool::toggle_char_style(&mut app, crate::type_tool::CharToggle::Underline);
    crate::type_tool::step_char_metric(&mut app, "baselineShiftBy", 5.0);
    crate::type_tool::step_bare_caret_size(&mut app, "type.increaseSizeMore");
    let waiting = crate::type_tool::styles_at(&app).expect("the caret has a style").0;
    let typed = layer_runs(&app, layer).remove(0);
    assert!(waiting.underline && waiting.size_pt > typed.size_pt && waiting.baseline_shift_pt > typed.baseline_shift_pt);

    assert!(super::insert(&mut app, "→"));
    let runs = layer_runs(&app, layer);
    assert_eq!(runs.len(), 2, "the glyph is a run of its own");
    assert_eq!(runs[0], typed);
    assert_eq!((runs[1].underline, runs[1].size_pt, runs[1].baseline_shift_pt), (true, waiting.size_pt, waiting.baseline_shift_pt));
}

/// The active document can have a type layer with the edited layer's id: the glyph must not go there.
#[test]
fn a_glyph_is_refused_while_the_edit_is_in_another_document() {
    let (mut app, layer) = app_with_edit();
    let edit = app.ui.text_edit.clone().expect("the edit runs");
    assert!(edit.document.is_some());
    // The same file opened twice: both documents have the layer.
    let twin = app.session.active().unwrap().doc.as_ref().clone();
    app.session.open_document(twin, None);
    assert_ne!(app.session.active().map(|st| st.doc.id.0), edit.document, "the other document is active");
    app.ui.text_edit = Some(edit);
    let before = app.session.active().unwrap().history.entries();
    assert!(!super::can_insert(&app));
    assert!(!super::insert(&mut app, "→"));
    assert_eq!(app.session.active().unwrap().history.entries(), before);
    assert_eq!(layer_runs(&app, layer).len(), 1);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| ed.caret), Some(2), "the edit's caret stays");
}

/// The names a font has can change between two lookups (the font engine busy, then free): the panel's font and the
/// caret's are compared on the first answer.
#[test]
fn a_font_is_named_once_for_the_comparison() {
    let mut asked = 0;
    let mut name = super::resolved_once(|st: &CharStyle| {
        asked += 1;
        (st.font_family.clone(), format!("answer {asked}"))
    });
    let named = CharStyle { font_family: "Inter".into(), postscript_name: Some("Inter-Bold".into()), ..Default::default() };
    // What a text style says besides its font does not tell fonts apart.
    let bigger = CharStyle { size_pt: 99.0, ..named.clone() };
    let other = CharStyle { postscript_name: None, ..named.clone() };
    let first = name(&named);
    assert_eq!(name(&bigger), first);
    assert_eq!(name(&named), first);
    assert_ne!(name(&other), first);
}
