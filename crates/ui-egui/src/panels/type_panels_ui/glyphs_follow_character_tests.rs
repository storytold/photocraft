//! #30305: the Glyphs panel highlights the glyph of the one character selected in the text being edited.

use std::hash::BuildHasher as _;

use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_geom::Point;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The canvas with "1$ 1 word" in edit mode, beside the Glyphs panel.
fn editing() -> (H, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1600, "height": 900})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    let made = app.run("type.create", json!({"text": "1$ 1 word", "size": 120, "x": 300, "y": 420})).unwrap();
    let ctx = app.ctx().clone();
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    let mut h = Harness::builder().allow_missing_glyphs().with_step_dt(1.0 / 60.0).with_context(ctx).with_size(vec2(1500.0, 800.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::Panel::right("glyphs").exact_size(320.0).show(ui, |ui| super::body(app, ui));
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    (h, LayerId(made["layer"].as_u64().unwrap()))
}

/// Drags the mouse over characters `from` to `to` (inclusive).
fn drag_over(h: &mut H, id: LayerId, from: usize, to: usize) {
    let mut at = |i: usize, f: f32| -> Pos2 {
        let app = h.state_mut();
        let (l, aff, _) = crate::type_tool::layout(app, id).unwrap();
        // The text is ASCII: a character's index is its byte.
        let c = l.clusters.iter().find(|c| c.range.start == i).unwrap();
        let line = &l.lines[c.line];
        let p = aff.apply(Point::new(f64::from(c.x + c.advance * f), f64::from(line.baseline - line.ascent * 0.35)));
        crate::canvas::testing::to_screen(app, [p.x, p.y])
    };
    let (a, b) = (at(from, 0.15), at(to, 0.85));
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.hover_at(a);
    h.run_steps(1);
    h.event(button(a, true));
    h.run_steps(1);
    for k in 1..=12 {
        h.hover_at(a + (b - a) * (k as f32 / 12.0));
        h.run_steps(1);
    }
    // The docked panel is drawn anew only when its key changes.
    let hasher = std::hash::RandomState::new();
    let dragging = hasher.hash_one(super::panel_key(h.state()));
    h.event(button(b, false));
    h.run_steps(4);
    assert_ne!(hasher.hash_one(super::panel_key(h.state())), dragging, "the end of the drag redraws the panel");
    let ed = h.state().ui.text_edit.as_ref().expect("the edit stays open");
    assert_eq!([ed.anchor.min(ed.caret), ed.anchor.max(ed.caret)], [from, to + 1], "the drag selected its characters");
}

fn name(c: char) -> String {
    format!("{c}, U+{:04X}", c as u32)
}

/// Whether `c`'s cell is in view and highlighted.
fn highlighted(h: &H, c: char) -> bool {
    h.query_all_by_label(&name(c)).any(|cell| cell.accesskit_node().is_selected() == Some(true))
}

#[test]
fn the_highlight_follows_one_selected_character() {
    let (mut h, id) = editing();
    assert!(h.query_all_by_label(&name('d')).next().is_none(), "d starts out of view");
    drag_over(&mut h, id, 8, 8);
    assert!(highlighted(&h, 'd'));

    drag_over(&mut h, id, 5, 7);
    assert!(highlighted(&h, 'd'), "several characters leave the highlight, also the first one the drag went over");

    // The grid still moves it, and the same character selected at another place takes it back.
    drag_over(&mut h, id, 0, 0);
    assert!(highlighted(&h, '1'));
    h.get_by_label(&name('2')).click();
    h.run_steps(3);
    assert!(highlighted(&h, '2'));
    h.key_press(Key::ArrowRight);
    h.run_steps(3);
    assert!(highlighted(&h, '3') && !highlighted(&h, '1'));
    drag_over(&mut h, id, 3, 3);
    assert!(highlighted(&h, '1'));
}
