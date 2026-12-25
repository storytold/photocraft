//! #28589: Ctrl+H (⌘H) in a type edit hides the text's selection highlight and the line under it, not View › Extras.

use craft::text::ui::editor::TextEditorHost as _;
use egui::{Key, Modifiers, Rect, Shape};
use egui_kittest::Harness;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::tools::type_tool::LayerHost;

type H = Harness<'static, Box<PhotocraftApp>>;

fn boxes(shape: &Shape, out: &mut Vec<Rect>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| boxes(shape, out)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| boxes(&clipped.shape, out)),
        shape => out.push(shape.visual_bounding_rect()),
    }
}

/// Whether the last frame painted the highlight of a selection that covers a part of the edited line, and the line
/// under the text.
fn marks(h: &mut H) -> (bool, bool) {
    let layer = LayerId(h.state().ui.text_edit.as_ref().expect("the edit is open").layer);
    let line = LayerHost::new(h.state_mut(), layer).lines().remove(0).rect;
    let view = crate::canvas::testing::view(h.state()).expect("the canvas is shown");
    let screen = |p: egui::Pos2| view.to_screen(craft::behavior::kurbo::Point::new(f64::from(p.x), f64::from(p.y)));
    let line = Rect::from_two_pos(screen(line.min), screen(line.max));
    let mut painted = Vec::new();
    h.output().shapes.iter().for_each(|clipped| boxes(&clipped.shape, &mut painted));
    painted.retain(|b| line.expand(4.0).contains_rect(*b));
    let highlight = painted.iter().any(|b| b.height() > line.height() * 0.8 && b.width() > 12.0 && b.width() < line.width() - 8.0);
    let under = painted.iter().any(|b| b.height() < line.height() * 0.3 && b.width() > line.width() * 0.9);
    (highlight, under)
}

fn press(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(3);
}

fn select(h: &mut H, anchor: usize, caret: usize) {
    let edit = h.state_mut().ui.text_edit.as_mut().expect("the edit is open");
    (edit.anchor, edit.caret) = (anchor, caret);
    h.run_steps(2);
}

#[test]
fn the_extras_key_hides_the_marks_of_the_open_edit() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 640, "height": 360})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h: H = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_context(ctx.clone()).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(4);
    h.state_mut().run("type.create", json!({"text": "One Two", "x": 50, "y": 100, "size": 48})).unwrap();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    let extras = h.state().ui.view.extras;
    let layer = LayerId(h.state().ui.text_edit.as_ref().expect("the edit is open").layer);
    let command = Modifiers::CTRL | Modifiers::COMMAND;
    let selection = |h: &H| h.state().ui.text_edit.as_ref().map(|edit| (edit.anchor, edit.caret));

    select(&mut h, 0, 3);
    assert_eq!(marks(&mut h), (true, true), "a new edit shows both");
    press(&mut h, command, Key::H);
    assert_eq!(marks(&mut h), (false, false), "hidden");
    press(&mut h, command, Key::H);
    assert_eq!(marks(&mut h), (true, true), "shown again");
    press(&mut h, command, Key::H);
    press(&mut h, command | Modifiers::SHIFT, Key::B);
    assert_eq!(marks(&mut h), (false, false), "formatting keeps them hidden");
    assert_eq!(selection(&h), Some((0, 3)));
    press(&mut h, Modifiers::SHIFT, Key::ArrowRight);
    assert_eq!(marks(&mut h), (true, false), "the longer selection shows its highlight, not the line");
    h.event(egui::Event::Text("Four ".into()));
    h.run_steps(3);
    assert_eq!(selection(&h), Some((5, 5)), "typing replaces the selection");
    assert_eq!(marks(&mut h), (false, true), "typing shows the line");

    press(&mut h, command, Key::H);
    assert_eq!(marks(&mut h), (false, false), "with a bare caret the line goes");
    let text = |h: &H| h.state().session.active().and_then(|st| st.doc.layer(layer)).map(|l| format!("{:?}", l.content));
    let typed = text(&h);
    crate::menus::invoke(h.state_mut(), &ctx, "edit.undo", json!({})).unwrap();
    h.run_steps(3);
    assert_ne!(text(&h), typed, "Undo took the typing back");
    assert_eq!(marks(&mut h), (false, true), "a text change by Undo shows the line");
    press(&mut h, command, Key::H);
    assert_eq!(marks(&mut h), (false, false), "hidden again");
    crate::menus::invoke(h.state_mut(), &ctx, "edit.redo", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(marks(&mut h), (false, true), "a text change by Redo shows the line");
    press(&mut h, command, Key::H);
    assert_eq!(marks(&mut h), (false, false), "hidden before a request pair");
    crate::menus::invoke(h.state_mut(), &ctx, "edit.undo", json!({})).unwrap();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, "view.extras", json!({})).unwrap();
    assert_eq!(reply, json!({"typeEditMarks": false}), "a text change shows the marks before the next toggle reads them");
    h.run_steps(3);
    assert_eq!(marks(&mut h), (false, false), "and that toggle hides them");
    crate::menus::invoke(h.state_mut(), &ctx, "edit.redo", json!({})).unwrap();
    h.run_steps(3);
    crate::type_tool::commit(h.state_mut());
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    select(&mut h, 0, 4);
    assert_eq!(marks(&mut h), (true, true), "the next edit shows both");
    assert_eq!(h.state().ui.view.extras, extras, "View › Extras stays as it was");
}
