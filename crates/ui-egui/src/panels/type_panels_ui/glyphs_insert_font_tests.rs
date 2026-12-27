//! A double-clicked glyph goes into the text in the font the Glyphs panel shows (#30288).

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerContent;
use photocraft_doc::text::CharStyle;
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
    h.state_mut().ui.type_panels.glyph_face = Some(("Inter".into(), "Bold".into()));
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
