//! #31362: an artboard's X and Y in Properties keep the typed position when the canvas grows to the left or the top.

use super::*;
use crate::i18n::Lang;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_geom::Rect;

type Page = Harness<'static, Box<PhotocraftApp>>;

const BOARD: Rect = Rect { x0: 100, y0: 200, x1: 500, y1: 800 };
const OTHER: Rect = Rect { x0: 700, y0: 200, x1: 1100, y1: 500 };

/// The Properties page of the first of two boards on a 1600 x 1000 canvas, over a pixel layer.
fn page() -> (Page, [LayerId; 3]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1600, "height": 1000, "background": "white"})).unwrap();
    let mut new = |id: &str, params: Value| LayerId(app.run(id, params).unwrap()["layer"].as_u64().unwrap());
    let pixels = new("layer.new.layer", json!({}));
    let board = |r: Rect| json!({"rect": [r.x0, r.y0, r.width(), r.height()]});
    let (first, other) = (new("layer.new.artboard", board(BOARD)), new("layer.new.artboard", board(OTHER)));
    app.session
        .edit("paint", |doc, _| {
            doc.layer_mut(pixels).unwrap().surface_mut().unwrap().fill_rect(Rect::new(1200, 600, 1300, 700), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(400.0, 600.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            let _language = crate::i18n::language_scope(Lang::EN);
            let layer = app.session.active().and_then(|st| st.doc.layer(first)).cloned();
            if let Some(layer) = layer {
                properties(app, ui, &layer);
            }
        },
        app,
    );
    h.run_steps(3);
    (h, [first, other, pixels])
}

fn shown(h: &Page, name: &str) -> f64 {
    let text = h.get_by_role_and_label(Role::SpinButton, name).accesskit_node().value().unwrap();
    text.trim_end_matches(|c: char| !c.is_ascii_digit()).replace(',', "").parse().unwrap()
}

/// Types `text` into the number field `name` and presses Enter.
fn type_into(h: &mut Page, name: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_role_and_label(Role::SpinButton, name).type_text(text);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

fn doc(h: &Page) -> std::sync::Arc<Document> {
    h.state().session.active().unwrap().doc.clone()
}

fn board(h: &Page, id: LayerId) -> Rect {
    doc(h).layer(id).unwrap().artboard().unwrap().rect
}

#[test]
fn a_position_past_the_canvas_corner_stays_as_typed() {
    for (name, start) in [("X", BOARD.x0), ("Y", BOARD.y0)] {
        let (mut h, [first, other, _]) = page();
        assert_eq!(shown(&h, name), f64::from(start), "{name} counts from the canvas corner");
        let before = doc(&h).size;
        type_into(&mut h, name, "-50");
        assert_eq!(shown(&h, name), -50.0, "{name}");
        let grown = doc(&h).size;
        assert!(grown.width + grown.height > before.width + before.height, "{name}: the canvas grew");
        let distance = |h: &Page| [board(h, other).x0 - board(h, first).x0, board(h, other).y0 - board(h, first).y0];
        let (at, apart) = (board(&h, first), distance(&h));

        type_into(&mut h, name, "-50");
        assert_eq!((board(&h, first), doc(&h).size), (at, grown), "{name}: the same value again moves nothing");
        type_into(&mut h, "Width", "300");
        assert_eq!((board(&h, first).x0, board(&h, first).y0, shown(&h, name)), (at.x0, at.y0, -50.0), "{name}: a new width leaves the corner");
        type_into(&mut h, name, "-60");
        assert_eq!(shown(&h, name), -60.0);
        let moved = distance(&h);
        assert_eq!((moved[0] - apart[0]) + (moved[1] - apart[1]), 10, "{name}: -60 is 10 px further out than -50");
    }
}

#[test]
fn undo_restores_the_canvas_the_board_and_the_value() {
    let (mut h, [first, ..]) = page();
    let before = doc(&h).size;
    type_into(&mut h, "Y", "-50");
    let grown = doc(&h).size;
    assert!(h.state_mut().session.undo());
    h.run_steps(3);
    assert_eq!((doc(&h).size, board(&h, first), shown(&h, "Y")), (before, BOARD, f64::from(BOARD.y0)));
    assert!(h.state_mut().session.redo());
    h.run_steps(3);
    assert_eq!((doc(&h).size, shown(&h, "Y")), (grown, -50.0));
}

/// A pixel layer moves on the canvas with the growth, and the command keeps taking canvas coordinates.
#[test]
fn pixel_layers_and_the_command_keep_canvas_coordinates() {
    let (mut h, [first, _, pixels]) = page();
    let top = |h: &Page| doc(h).layer(pixels).unwrap().surface().unwrap().content_bounds().y0;
    let before = (top(&h), doc(&h).size.height);
    type_into(&mut h, "Y", "-50");
    assert!(top(&h) > before.0, "the pixels moved down on the canvas");
    assert_eq!(top(&h) - before.0, board(&h, first).y0 + 50, "by what the panel leaves out");
    h.state_mut().run("layer.artboard.set", json!({"layer": first.0, "y": 120})).unwrap();
    h.run_steps(3);
    assert_eq!(board(&h, first).y0, 120);
}

/// The canvas also grows to the left and the top when another board or a pixel layer is moved past its corner, or a new
/// board is put there: the board shown keeps its position. Typing the Y already grew the canvas by a whole step, so
/// each action is worked out from where that left things and still reaches past the top edge.
#[test]
fn growth_for_something_else_leaves_the_value() {
    let grow = |h: &mut Page, [_, other, pixels]: [LayerId; 3], what: usize| {
        let translate = |layer: LayerId, dy: i32| json!({"layer": layer.0, "dx": 0, "dy": dy});
        match what {
            0 => {
                let dy = -(board(h, other).y0 + 400);
                h.state_mut().run("layer.translate", translate(other, dy))
            }
            1 => {
                let top = doc(h).layer(pixels).unwrap().surface().unwrap().content_bounds().y0;
                h.state_mut().run("layer.translate", translate(pixels, -(top + 900)))
            }
            2 => h.state_mut().run("layer.new.artboard", json!({"rect": [0, -300, 100, 100]})),
            _ => {
                // Near the top edge, so that a board one gap and one height above it lands past the edge.
                let dy = 10 - board(h, other).y0;
                h.state_mut().run("layer.translate", translate(other, dy)).unwrap();
                h.state_mut().run("layer.artboard.addBeside", json!({"layer": other.0, "side": "top"}))
            }
        }
        .unwrap();
        h.run_steps(3);
    };
    for what in 0..4 {
        let (mut h, ids) = page();
        type_into(&mut h, "Y", "-50");
        let (at, height) = (board(&h, ids[0]).y0, doc(&h).size.height);
        grow(&mut h, ids, what);
        assert!(board(&h, ids[0]).y0 > at && doc(&h).size.height > height, "{what}: the canvas grew at the top");
        assert_eq!(shown(&h, "Y"), -50.0, "{what}");
    }
}

/// With no board left there is no position to keep, so the next one counts from the canvas corner; Undo brings the shift back.
#[test]
fn a_document_left_without_boards_forgets_the_shift() {
    let (mut h, [first, other, _]) = page();
    type_into(&mut h, "Y", "-50");
    let kept = doc(&h).artboard_origin;
    assert_ne!(kept, [0, 0]);
    h.state_mut().run("image.duplicate", json!({"mergedOnly": true})).unwrap();
    assert_eq!(doc(&h).artboard_origin, [0, 0], "a merged copy");
    h.state_mut().session.set_active(0);
    h.state_mut().run("layer.delete", json!({"layer": first.0})).unwrap();
    assert_eq!(doc(&h).artboard_origin, kept, "a board is left");
    h.state_mut().run("layer.delete", json!({"layer": other.0})).unwrap();
    assert_eq!(doc(&h).artboard_origin, [0, 0], "the last board deleted");
    assert!(h.state_mut().session.undo());
    assert_eq!(doc(&h).artboard_origin, kept);
}

/// Scaling, turning, warping, cropping and resizing the canvas were not measured: a board counts from the canvas corner then, as before.
#[test]
fn a_resized_turned_or_cropped_document_counts_from_the_canvas_corner() {
    for (command, params) in [
        ("image.imageSize", json!({"width": 800})),
        ("image.rotation.arbitrary", json!({"angle": 90})),
        ("image.crop", json!({"x": 0, "y": 20, "width": 1600, "height": 900})),
        ("image.canvasSize", json!({"width": 1600, "height": 1200, "anchor": "bottom"})),
        ("image.perspectiveCrop", json!({"corners": [[0, 20], [1600, 20], [1600, 920], [0, 920]], "width": 1600, "height": 900})),
        // A projective warp whose affine fit is the identity.
        ("image.perspectiveCrop", json!({"corners": [[10, 10], [1590, -10], [1610, 910], [-10, 890]], "width": 1600, "height": 900})),
    ] {
        let (mut h, [first, ..]) = page();
        type_into(&mut h, "Y", "-50");
        h.state_mut().run(command, params).unwrap();
        h.run_steps(3);
        assert_eq!(shown(&h, "Y"), f64::from(board(&h, first).y0), "{command}");
    }
}
