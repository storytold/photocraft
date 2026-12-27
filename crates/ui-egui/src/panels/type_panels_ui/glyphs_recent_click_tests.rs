//! #30284: one click on a recently used glyph only highlights it; a double-click inserts it once and moves it to the
//! front of the row, as in the reference application.

use std::{cell::RefCell, rc::Rc};

use craft::font_manager::glyphs::RecentGlyph;
use craft::ui::testing::{Fixture, Room};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::panels::type_panels_ui::glyphs::body;
use crate::{PhotocraftApp, Services};

fn name(c: char) -> String {
    format!("{c}, U+{:04X}", c as u32)
}

fn text(app: &PhotocraftApp, layer: u64) -> String {
    match &app.session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.text.clone(),
        other => panic!("not type: {other:?}"),
    }
}

/// The characters of the recent row, most recent first.
fn recent(app: &PhotocraftApp) -> Vec<String> {
    app.ui.type_panels.glyph_settings.recent.iter().map(|r| r.glyph.clone()).collect()
}

#[test]
fn a_recent_glyph_is_selected_by_a_click_and_inserted_once_by_a_double_click() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 60, "text": "ab"})).unwrap();
    app.sync_views();
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer,
        document: None,
        caret: 2,
        anchor: 2,
        session: "glyphs".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });
    app.ui.type_panels.glyph_settings.recent = ["$", "%"].map(RecentGlyph::from).to_vec();
    let app = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&app);
    let mut fx = Fixture::new(move |ui| body(shown.borrow_mut().as_mut(), ui));
    fx.in_room(Room::Window).settle();

    // The row stands over the grid, so the cell of the row is found first.
    let cell = fx.by_label(&name('%')).expect("the second recent glyph");
    let row = fx.by_label("Recently Used").expect("the recent row");
    assert!(row.rect.contains_rect(cell.rect), "the cell {:?} is in the row {:?}", cell.rect, row.rect);
    let selected = |fx: &Fixture| fx.by_label(&name('%')).is_some_and(|c| fx.tree().selected_of(c.node).unwrap_or(false));

    fx.click(&cell);
    assert!(selected(&fx), "a click highlights the cell");
    assert_eq!(text(&app.borrow(), layer), "ab", "a click changes no text");
    assert_eq!(recent(&app.borrow()), ["$", "%"], "a click keeps the order");

    // The second click of the double-click.
    fx.click(&cell).settle();
    assert_eq!(text(&app.borrow(), layer), "ab%", "a double-click inserts the glyph once");
    assert_eq!(recent(&app.borrow()), ["%", "$"], "the glyph moves to the front, without a duplicate");
}
