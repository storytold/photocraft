//! #31354: with several artboards selected, Properties shows the lowest selected board in the
//! layer stack and applies W, H, X, Y, preset (in the lowest board's orientation) and background
//! to every selected board in one `Edit Artboards` undo step.

use super::*;
use crate::i18n::Lang;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{ArtboardBackground, LayerId};
use photocraft_geom::Rect;

type Page = Harness<'static, Box<PhotocraftApp>>;

const LOW_RECT: Rect = Rect { x0: 100, y0: 200, x1: 500, y1: 800 }; // 400 x 600 (portrait)
const HIGH_RECT: Rect = Rect { x0: 700, y0: 250, x1: 1100, y1: 550 }; // 400 x 300 (landscape)

/// Builds a 1600 x 1000 document with `low` (below in stack) and `high` (above in stack), selects
/// both in `order`, and mounts `artboard_ui::properties` on the active layer (as `panels/properties`
/// does).
fn two_boards(low_rect: Rect, high_rect: Rect, select_high_first: bool) -> (Page, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1600, "height": 1000, "background": "white"})).unwrap();
    let low = LayerId(
        app.run("layer.new.artboard", json!({"rect": [low_rect.x0, low_rect.y0, low_rect.width(), low_rect.height()], "name": "Low", "background": "white"}))
            .unwrap()["layer"]
            .as_u64()
            .unwrap(),
    );
    let high = LayerId(
        app.run(
            "layer.new.artboard",
            json!({"rect": [high_rect.x0, high_rect.y0, high_rect.width(), high_rect.height()], "name": "High", "background": "black"}),
        )
        .unwrap()["layer"]
            .as_u64()
            .unwrap(),
    );
    let ids = if select_high_first { vec![high.0, low.0] } else { vec![low.0, high.0] };
    app.run("layer.select", json!({"layers": ids})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(400.0, 600.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            let _language = crate::i18n::language_scope(Lang::EN);
            let active = app.session.active().and_then(|st| st.active_layer.and_then(|id| st.doc.layer(id))).cloned();
            if let Some(layer) = active {
                properties(app, ui, &layer);
            }
        },
        app,
    );
    h.run_steps(3);
    (h, low, high)
}

fn shown(h: &Page, name: &str) -> f64 {
    let text = h.get_by_role_and_label(Role::SpinButton, name).accesskit_node().value().unwrap();
    text.trim_end_matches(|c: char| !c.is_ascii_digit()).replace(',', "").parse().unwrap()
}

fn type_into(h: &mut Page, name: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_role_and_label(Role::SpinButton, name).type_text(text);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

fn pick_combo(h: &mut Page, combo: &str, choice: &str) {
    h.get_by_role_and_label(Role::ComboBox, combo).click();
    h.run_steps(2);
    h.get_by_label(choice).click();
    h.run_steps(4);
}

fn doc(h: &Page) -> std::sync::Arc<Document> {
    h.state().session.active().unwrap().doc.clone()
}

fn board(h: &Page, id: LayerId) -> photocraft_doc::Artboard {
    doc(h).layer(id).unwrap().artboard().unwrap().clone()
}

fn last_history(h: &Page) -> Option<String> {
    h.state().session.active().unwrap().history.entries().last().cloned()
}

#[test]
fn fields_show_the_lowest_selected_board_regardless_of_selection_order() {
    for select_high_first in [false, true] {
        let (h, _, _) = two_boards(LOW_RECT, HIGH_RECT, select_high_first);
        assert_eq!(shown(&h, "Width"), 400.0, "select_high_first={select_high_first}");
        assert_eq!(shown(&h, "Height"), 600.0, "shows lowest board's height, not 300");
        assert_eq!(shown(&h, "X"), 100.0, "shows lowest board's X, not 700");
        assert_eq!(shown(&h, "Y"), 200.0, "shows lowest board's Y, not 250");
        let bg = h.get_by_role_and_label(Role::ComboBox, "Background").accesskit_node().value().unwrap();
        assert_eq!(bg, "White", "shows lowest board's background, not Black");
    }
}

#[test]
fn width_height_x_y_and_background_apply_one_value_to_all_boards_in_one_step() {
    let (mut h, low, high) = two_boards(LOW_RECT, HIGH_RECT, false);

    // W 450: 400x600 and 400x300 become 450x600 and 450x300, keeping X, Y, H untouched.
    type_into(&mut h, "Width", "450");
    assert_eq!(board(&h, low).rect, Rect::new(100, 200, 550, 800));
    assert_eq!(board(&h, high).rect, Rect::new(700, 250, 1150, 550));
    assert_eq!(last_history(&h).as_deref(), Some("Edit Artboards"));
    assert!(h.state_mut().session.undo());
    h.run_steps(3);
    assert_eq!((board(&h, low).rect, board(&h, high).rect), (LOW_RECT, HIGH_RECT));

    // H 500: keeps widths and corners untouched.
    type_into(&mut h, "Height", "500");
    assert_eq!(board(&h, low).rect, Rect::new(100, 200, 500, 700));
    assert_eq!(board(&h, high).rect, Rect::new(700, 250, 1100, 750));
    assert_eq!(last_history(&h).as_deref(), Some("Edit Artboards"));
    assert!(h.state_mut().session.undo());
    h.run_steps(3);
    assert_eq!((board(&h, low).rect, board(&h, high).rect), (LOW_RECT, HIGH_RECT));

    // X 300: puts both boards at X 300, keeping Y and sizes untouched.
    type_into(&mut h, "X", "300");
    assert_eq!(board(&h, low).rect, Rect::new(300, 200, 700, 800));
    assert_eq!(board(&h, high).rect, Rect::new(300, 250, 700, 550));
    assert_eq!(last_history(&h).as_deref(), Some("Edit Artboards"));
    assert!(h.state_mut().session.undo());
    h.run_steps(3);
    assert_eq!((board(&h, low).rect, board(&h, high).rect), (LOW_RECT, HIGH_RECT));

    // Y 150: puts both boards at Y 150, keeping X and sizes untouched.
    type_into(&mut h, "Y", "150");
    assert_eq!(board(&h, low).rect, Rect::new(100, 150, 500, 750));
    assert_eq!(board(&h, high).rect, Rect::new(700, 150, 1100, 450));
    assert_eq!(last_history(&h).as_deref(), Some("Edit Artboards"));
    assert!(h.state_mut().session.undo());
    h.run_steps(3);
    assert_eq!((board(&h, low).rect, board(&h, high).rect), (LOW_RECT, HIGH_RECT));

    // Background Black: applies to both boards in one Edit Artboards step.
    pick_combo(&mut h, "Background", "Black");
    assert_eq!((board(&h, low).background, board(&h, high).background), (ArtboardBackground::Black, ArtboardBackground::Black));
    assert_eq!(last_history(&h).as_deref(), Some("Edit Artboards"));
    assert!(h.state_mut().session.undo());
    h.run_steps(3);
    assert_eq!((board(&h, low).background, board(&h, high).background), (ArtboardBackground::White, ArtboardBackground::Black));

    // Negative X shifts canvas origin so both boards align at shown X = -50, and one undo restores canvas + boards.
    let size_before = doc(&h).size;
    type_into(&mut h, "X", "-50");
    assert_eq!(shown(&h, "X"), -50.0);
    assert_eq!(board(&h, low).rect.x0, board(&h, high).rect.x0, "both boards align at the new X");
    assert_eq!(last_history(&h).as_deref(), Some("Edit Artboards"));
    assert!(h.state_mut().session.undo());
    h.run_steps(3);
    assert_eq!((doc(&h).size, board(&h, low).rect, board(&h, high).rect), (size_before, LOW_RECT, HIGH_RECT));
}

/// Like one board's edit, an edit of several boards that changes them switches the Move tool to the Artboard tool,
/// and one that leaves them as they were keeps it.
#[test]
fn an_edit_of_several_boards_switches_the_move_tool_only_when_it_changes_them() {
    let (mut h, low, high) = two_boards(LOW_RECT, HIGH_RECT, false);
    let to_move = |h: &mut Page| {
        crate::tool_memory::select(h.state_mut(), crate::state::Tool::Move);
        h.run_steps(2);
        assert!(h.state().ui.tool == crate::state::Tool::Move);
    };
    to_move(&mut h);
    type_into(&mut h, "Width", "400.1");
    assert_eq!((board(&h, low).rect, board(&h, high).rect), (LOW_RECT, HIGH_RECT), "400.1 rounds back to the width");
    assert!(h.state().ui.tool == crate::state::Tool::Move, "an edit that changes no board keeps the tool");

    type_into(&mut h, "Width", "450");
    assert_eq!(board(&h, high).rect, Rect::new(700, 250, 1150, 550));
    assert!(h.state().ui.tool == crate::state::Tool::Artboard, "a Width edit");

    to_move(&mut h);
    pick_combo(&mut h, "Background", "Black");
    assert_eq!(board(&h, low).background, ArtboardBackground::Black);
    assert!(h.state().ui.tool == crate::state::Tool::Artboard, "a background edit");

    to_move(&mut h);
    pick_combo(&mut h, "Size", "iPhone 8/7/6");
    assert!(h.state().ui.tool == crate::state::Tool::Artboard, "a preset edit");

    // Past the left edge the canvas shifts, so the boards can be stored at the numbers they had: still a change.
    to_move(&mut h);
    type_into(&mut h, "X", "-50");
    assert_eq!(shown(&h, "X"), -50.0);
    assert!(h.state().ui.tool == crate::state::Tool::Artboard, "an X edit past the left edge");
}

#[test]
fn preset_uses_the_orientation_of_the_lowest_selected_board_for_all() {
    // Portrait lowest (400x600) + landscape higher (400x300) -> both become 750 x 1334.
    let (mut h, low, high) = two_boards(LOW_RECT, HIGH_RECT, false);
    pick_combo(&mut h, "Size", "iPhone 8/7/6");
    assert_eq!((board(&h, low).rect.width(), board(&h, low).rect.height()), (750, 1334));
    assert_eq!((board(&h, high).rect.width(), board(&h, high).rect.height()), (750, 1334));
    assert_eq!(last_history(&h).as_deref(), Some("Edit Artboards"));
    assert!(h.state_mut().session.undo());
    h.run_steps(3);
    assert_eq!((board(&h, low).rect, board(&h, high).rect), (LOW_RECT, HIGH_RECT));

    // Landscape lowest (400x300) + portrait higher (400x600) -> both become 1334 x 750.
    let (mut h, low, high) = two_boards(HIGH_RECT, LOW_RECT, true);
    pick_combo(&mut h, "Size", "iPhone 8/7/6");
    assert_eq!((board(&h, low).rect.width(), board(&h, low).rect.height()), (1334, 750));
    assert_eq!((board(&h, high).rect.width(), board(&h, high).rect.height()), (1334, 750));
    assert_eq!(last_history(&h).as_deref(), Some("Edit Artboards"));

    // Square lowest (400x400) has no orientation to keep -> keeps preset's own landscape 1920 x 1080 size.
    let square = Rect::new(100, 200, 500, 600);
    let (mut h, low, high) = two_boards(square, LOW_RECT, false);
    pick_combo(&mut h, "Size", "Web 1920");
    assert_eq!((board(&h, low).rect.width(), board(&h, low).rect.height()), (1920, 1080));
    assert_eq!((board(&h, high).rect.width(), board(&h, high).rect.height()), (1920, 1080));
    assert_eq!(last_history(&h).as_deref(), Some("Edit Artboards"));
}

#[test]
fn command_with_layers_supports_x_y_preset_contents_and_atomic_refusal() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 1600, "height": 1000, "background": "white"})).unwrap();
    let low = LayerId(s.execute("layer.new.artboard", json!({"rect": [100, 200, 400, 600], "name": "Low"})).unwrap()["layer"].as_u64().unwrap());
    let low_child = LayerId(s.execute("layer.new.layer", json!({"name": "InLow"})).unwrap()["layer"].as_u64().unwrap());
    s.edit("paint", |doc, _| {
        doc.layer_mut(low_child).unwrap().surface_mut().unwrap().fill_rect(Rect::new(110, 210, 130, 230), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let high = LayerId(s.execute("layer.new.artboard", json!({"rect": [700, 250, 400, 300], "name": "High"})).unwrap()["layer"].as_u64().unwrap());

    // Moving X with `layers` moves both boards and translates each board's contents by its own dx.
    s.execute("layer.artboard.set", json!({"layers": [high.0, low.0], "x": 300})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(low).unwrap().artboard().unwrap().rect, Rect::new(300, 200, 700, 800));
    assert_eq!(st.doc.layer(high).unwrap().artboard().unwrap().rect, Rect::new(300, 250, 700, 550));
    assert_eq!(st.doc.layer(low_child).unwrap().surface().unwrap().content_bounds().x0, 310, "child shifted by +200");
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Edit Artboards"));

    // Preset uses lowest board in stack even when `layers` lists `[high, low]`.
    s.execute("layer.artboard.set", json!({"layers": [high.0, low.0], "preset": "iPhone 8/7/6"})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(low).unwrap().artboard().unwrap().rect.width(), 750);
    assert_eq!(st.doc.layer(low).unwrap().artboard().unwrap().rect.height(), 1334);
    assert_eq!(st.doc.layer(high).unwrap().artboard().unwrap().rect.width(), 750);
    assert_eq!(st.doc.layer(high).unwrap().artboard().unwrap().rect.height(), 1334);

    // Moving with moveContents: false moves the boards without moving their children.
    let child_x_before = s.active().unwrap().doc.layer(low_child).unwrap().surface().unwrap().content_bounds().x0;
    s.execute("layer.artboard.set", json!({"layers": [low.0, high.0], "x": 400, "moveContents": false})).unwrap();
    let st = s.active().unwrap();
    assert_eq!((st.doc.layer(low).unwrap().artboard().unwrap().rect.x0, st.doc.layer(high).unwrap().artboard().unwrap().rect.x0), (400, 400));
    assert_eq!(st.doc.layer(low_child).unwrap().surface().unwrap().content_bounds().x0, child_x_before);

    // Unknown preset fails atomically without changing either board.
    let n = s.active().unwrap().history.entries().len();
    assert!(s.execute("layer.artboard.set", json!({"layers": [low.0, high.0], "preset": "No Such Preset", "background": "black"})).is_err());
    assert_eq!(s.active().unwrap().history.entries().len(), n);

    // Moving contents whose translated pixel bounds would pass i32::MAX refuses atomically (both multi-board and single-board).
    s.edit("paint-right", |doc, _| {
        doc.layer_mut(low_child).unwrap().surface_mut().unwrap().fill_rect(Rect::new(450, 210, 460, 230), &[0.0, 1.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let n = s.active().unwrap().history.entries().len();
    let low_rect_before = s.active().unwrap().doc.layer(low).unwrap().artboard().unwrap().rect;
    let high_rect_before = s.active().unwrap().doc.layer(high).unwrap().artboard().unwrap().rect;
    let child_bounds_before = s.active().unwrap().doc.layer(low_child).unwrap().surface().unwrap().content_bounds();
    let far_x = i64::from(i32::MAX) - 10;
    assert!(s.execute("layer.artboard.set", json!({"layers": [high.0, low.0], "x": far_x, "width": 10, "resizeLayers": true})).is_err());
    assert!(s.execute("layer.artboard.set", json!({"layer": low.0, "x": far_x, "width": 10})).is_err());
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(low).unwrap().artboard().unwrap().rect, low_rect_before);
    assert_eq!(st.doc.layer(high).unwrap().artboard().unwrap().rect, high_rect_before);
    assert_eq!(st.doc.layer(low_child).unwrap().surface().unwrap().content_bounds(), child_bounds_before);
    assert_eq!(st.history.entries().len(), n);
}

#[test]
fn locked_board_above_lowest_keeps_single_board_behaviour() {
    let (mut h, low, high) = two_boards(LOW_RECT, HIGH_RECT, false);
    h.state_mut().run("layer.select", json!({"layer": high.0})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": low.0, "mode": "add"})).unwrap();
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(low));
    h.state_mut()
        .session
        .edit("lock", |doc, _| {
            doc.layer_mut(high).unwrap().locks.position = true;
            Ok(())
        })
        .unwrap();
    h.run_steps(3);

    // Active layer is `low`; `high` above it is position-locked, so Properties falls back to
    // single-board editing and leaves the locked `high` board unchanged.
    type_into(&mut h, "Width", "450");
    assert_eq!(board(&h, low).rect, Rect::new(100, 200, 550, 800));
    assert_eq!(board(&h, high).rect, HIGH_RECT, "locked higher board must stay unchanged");
    assert_eq!(last_history(&h).as_deref(), Some("Edit Artboard"));

    // Likewise, when the lowest board is position-locked and an unlocked board above it is active,
    // Properties falls back to single-board editing and leaves the locked lowest board unchanged.
    let (mut h, low, high) = two_boards(LOW_RECT, HIGH_RECT, false);
    h.state_mut().run("layer.select", json!({"layer": low.0})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": high.0, "mode": "add"})).unwrap();
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(high));
    h.state_mut()
        .session
        .edit("lock-low", |doc, _| {
            doc.layer_mut(low).unwrap().locks.position = true;
            Ok(())
        })
        .unwrap();
    h.run_steps(3);
    type_into(&mut h, "X", "300");
    assert_eq!(board(&h, high).rect, Rect::new(300, 250, 700, 550));
    assert_eq!(board(&h, low).rect, LOW_RECT, "locked lowest board must stay unchanged");
    assert_eq!(last_history(&h).as_deref(), Some("Edit Artboard"));
}
