//! #30282: a double-click on a glyph while no text is edited leaves the document alone and only makes the glyph
//! recent, as in the reference application.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::app::framework::BuildApp;
use crate::{PhotocraftApp, Services};

fn name(glyph: char) -> String {
    format!("{glyph}, U+{:04X}", glyph as u32)
}

fn double_click(h: &mut Harness<'static, Box<PhotocraftApp>>, glyph: char) {
    // Off the middle, which the corner button of a cell with alternates covers.
    let at = h.get_by_label(&name(glyph)).rect().lerp_inside(egui::vec2(0.1, 0.9));
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false, true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

#[test]
fn a_double_click_inserts_only_during_a_text_edit() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    let pixels = app.session.active().unwrap().active_layer.unwrap().0;
    let layer = app.run("type.create", json!({"x": 10, "y": 60, "text": "ab", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    app.ui.tool = crate::state::Tool::Move;
    app.ui.type_panels.glyph_settings.category = "Currency".into();
    app.sync_views();
    let mut h = Harness::builder()
        .with_size(egui::vec2(420.0, 600.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .build_app(|ui, app: &mut PhotocraftApp| crate::panels::region_versions::show_panel(app, ui, "glyphs"), app);
    h.run_steps(4);
    let text = |h: &Harness<'static, Box<PhotocraftApp>>| match &h.state().session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.text.clone(),
        other => panic!("not type: {other:?}"),
    };
    let entries = |h: &Harness<'static, Box<PhotocraftApp>>| h.state().session.active().unwrap().history.entries();

    for (active, glyph) in [(layer, '$'), (pixels, '¢')] {
        h.state_mut().run("layer.select", json!({"layer": active, "mode": "replace"})).unwrap();
        h.run_steps(4);
        let before = entries(&h);
        double_click(&mut h, glyph);
        assert_eq!(text(&h), "ab", "{glyph}: the text stays");
        assert_eq!(entries(&h), before, "{glyph}: no history state");
        assert_eq!(h.state().ui.type_panels.glyph_settings.recent.first().map(|r| r.glyph.clone()), Some(glyph.to_string()), "{glyph} is the most recent");
        assert_eq!(h.query_all_by_label(&name(glyph)).count(), 2, "{glyph} shows in the grid and in the recent row");
    }

    let app = h.state_mut();
    app.run("layer.select", json!({"layer": layer, "mode": "replace"})).unwrap();
    let ctx = crate::canvas::testing::ctx(app);
    crate::type_tool::edit_active(app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("the edit starts");
    (ed.anchor, ed.caret) = (0, 1);
    h.run_steps(4);
    double_click(&mut h, '£');
    assert_eq!(text(&h), "£b", "during an edit the glyph replaces the range");
}
