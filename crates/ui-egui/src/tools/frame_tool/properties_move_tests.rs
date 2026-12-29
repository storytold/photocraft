//! #31341: on the frame page a new X or Y moves the picture inside the frame by the same distance, in one "Edit Frame"
//! step; W and H change the frame alone; an empty or hidden frame moves as before.

use super::*;
use crate::i18n::Lang;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

type PageHarness = Harness<'static, Box<PhotocraftApp>>;

/// The frame page of a 100 × 80 frame at 20,20 holding a 60 × 40 picture at 30,30 (the picture sticks out of the frame).
fn page(filled: bool) -> (PageHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    let red = app
        .session
        .edit("Red", |doc, active| {
            let mut layer = Layer::raster("Red", doc.pixel_format());
            layer.surface_mut().unwrap().fill_rect(Rect::new(30, 30, 90, 70), &[1., 0., 0., 1.]);
            let id = layer.id;
            doc.layers.push(layer);
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    let id = LayerId(app.run("layer.new.frame", json!({"x": 20, "y": 20, "width": 100, "height": 80})).unwrap()["layer"].as_u64().unwrap());
    if filled {
        app.run("layer.frame.setContent", json!({"layer": id.0, "content": red.0})).unwrap();
    }
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(400.0, 600.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            let _language = crate::i18n::language_scope(Lang::EN);
            let layer = app.session.active().and_then(|st| st.doc.layer(id)).cloned();
            if let Some(layer) = layer {
                properties(app, ui, &layer);
            }
        },
        app,
    );
    h.run_steps(3);
    (h, id)
}

fn type_into(h: &mut PageHarness, name: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_role_and_label(Role::SpinButton, name).type_text(text);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

fn steps(h: &PageHarness) -> Vec<String> {
    h.state().session.active().unwrap().history.entries().iter().map(|e| e.to_string()).collect()
}

/// The frame's x, y and the picture's bounds as `[x0, y0, x1, y1]`.
fn read(h: &PageHarness, id: LayerId) -> ([f64; 2], Option<[i32; 4]>) {
    let doc = &h.state().session.active().unwrap().doc;
    let frame = doc.layer(id).unwrap();
    let t = frame.frame.as_ref().unwrap().transform.m;
    let picture = frame.children().and_then(|c| c.first()).and_then(photocraft_engine::layer_multi_cmds::layer_bounds).map(|r| [r.x0, r.y0, r.x1, r.y1]);
    ([t[4], t[5]], picture)
}

#[test]
fn x_and_y_move_the_frame_and_the_picture_in_one_step_and_undo_takes_both_back() {
    let (mut h, id) = page(true);
    let (start, picture) = read(&h, id);
    assert_eq!(start, [20., 20.]);
    assert_eq!(picture, Some([30, 30, 90, 70]));
    let before = steps(&h).len();
    type_into(&mut h, "X", "-100");
    assert_eq!(read(&h, id), ([-100., 20.], Some([-90, 30, -30, 70])), "X moved both by -120");
    type_into(&mut h, "Y", "50");
    assert_eq!(read(&h, id), ([-100., 50.], Some([-90, 60, -30, 100])), "Y moved both by 30");
    let after = steps(&h);
    assert_eq!(after.len(), before + 2, "one step per field");
    assert!(after[before..].iter().all(|s| s == "Edit Frame"), "{after:?}");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(read(&h, id), (start, picture), "undo puts the frame and the picture back");
}

#[test]
fn w_and_h_change_the_frame_alone() {
    let (mut h, id) = page(true);
    let (_, picture) = read(&h, id);
    type_into(&mut h, "Width", "150");
    type_into(&mut h, "Height", "60");
    let (pos, now) = read(&h, id);
    assert_eq!(pos, [20., 20.], "the left and top edges stay");
    assert_eq!(now, picture, "the picture is neither moved nor scaled");
}

#[test]
fn an_empty_frame_moves_as_before() {
    let (mut h, id) = page(false);
    type_into(&mut h, "X", "60");
    assert_eq!(read(&h, id), ([60., 20.], None));
}

#[test]
fn a_hidden_frame_keeps_moving_alone() {
    let (mut h, id) = page(true);
    h.state_mut().run("layer.hideLayers", json!({"layer": id.0})).unwrap();
    let (_, picture) = read(&h, id);
    h.run_steps(3);
    type_into(&mut h, "X", "60");
    assert_eq!(read(&h, id), ([60., 20.], picture), "not measured: unchanged behaviour");
}

#[test]
fn move_content_is_refused_outside_an_edit_frame_step() {
    let (mut h, id) = page(true);
    let app = h.state_mut();
    assert!(app.run("layer.frame.set", json!({"layer": id.0, "transform": [100., 0., 0., 80., 40., 20.], "moveContent": true})).is_err());
    assert!(
        app.run("layer.frame.set", json!({"layer": id.0, "transform": [100., 0., 0., 80., 40., 20.], "moveContent": "yes", "historyName": "Edit Frame"}))
            .is_err()
    );
}

#[test]
fn a_position_locked_picture_stays_and_the_frame_still_moves() {
    let (mut h, id) = page(true);
    h.state_mut()
        .session
        .edit("Lock", |doc, _| {
            let content = doc.layer(id).and_then(|l| l.children()).and_then(|c| c.first()).map(|c| c.id).unwrap();
            doc.layer_mut(content).unwrap().locks.position = true;
            Ok(())
        })
        .unwrap();
    let (_, picture) = read(&h, id);
    h.run_steps(3);
    type_into(&mut h, "X", "60");
    assert_eq!(read(&h, id), ([60., 20.], picture), "the frame moves alone, as before #31341");
    assert_eq!(steps(&h).last().map(String::as_str), Some("Edit Frame"));
}

/// The frame's transform with its position at `x`, `y` (the page's 100 × 80 frame).
fn edit_frame(h: &mut PageHarness, id: LayerId, x: f64, y: f64, coalesce: Option<&str>) -> Result<Value, String> {
    let mut p = json!({"layer": id.0, "transform": [100., 0., 0., 80., x, y], "historyName": "Edit Frame", "moveContent": true});
    if let Some(key) = coalesce {
        p["coalesce"] = json!(key);
    }
    h.state_mut().run("layer.frame.set", p).map_err(|e| e.to_string())
}

/// A scrub of X in fractions of a pixel moves the picture as one edit from start to end would, and back where it was
/// when the scrub comes back.
#[test]
fn a_scrub_moves_the_picture_by_the_rounded_position() {
    let (mut h, id) = page(true);
    for x in [20.4, 20.8, 21.2] {
        edit_frame(&mut h, id, x, 20., Some("scrub")).unwrap();
    }
    assert_eq!(read(&h, id), ([21.2, 20.], Some([31, 30, 91, 70])), "as one edit from 20 to 21.2");
    for x in [20.8, 20.4, 20.] {
        edit_frame(&mut h, id, x, 20., Some("scrub")).unwrap();
    }
    assert_eq!(read(&h, id), ([20., 20.], Some([30, 30, 90, 70])), "back where it was");
}

/// A move between two positions a frame takes, however far apart, takes the picture along; a position past them is
/// refused whole, the picture included.
#[test]
fn a_far_move_takes_the_picture_along() {
    let (mut h, id) = page(true);
    edit_frame(&mut h, id, -400_000., 20., None).unwrap();
    assert_eq!(read(&h, id), ([-400_000., 20.], Some([-399_990, 30, -399_930, 70])));
    edit_frame(&mut h, id, 300_000., 20., None).unwrap();
    assert_eq!(read(&h, id), ([300_000., 20.], Some([300_010, 30, 300_070, 70])), "700000 px to the right");
    let before = read(&h, id);
    assert!(edit_frame(&mut h, id, 700_000., 20., None).is_err());
    assert_eq!(read(&h, id), before, "nothing moved");
}
