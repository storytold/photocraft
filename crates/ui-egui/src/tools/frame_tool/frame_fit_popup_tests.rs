use egui::{Key, Modifiers, Pos2, accesskit::Role};
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_doc::{Layer, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::{PhotocraftApp, Services, state::Tool};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;
const TIP: &str = "Decide how the frame and its content fit in relation to each other";
const ROWS: [&str; 3] = ["Fill Frame Proportionally", "Fit Frame to Content", "Center Content in Frame"];

fn click(h: &mut AppHarness, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    h.drag_at(at);
    h.run_steps(1);
    h.drop_at(at);
    h.run_steps(4);
}

fn open_fit_menu(h: &mut AppHarness) {
    let opener = h.get_by_role_and_label(Role::Button, TIP).rect().center();
    click(h, opener);
    let positions = ROWS.map(|label| h.get_by_role_and_label(Role::MenuItem, label).rect().top());
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn frame_fit_popup_can_cancel_and_apply_to_the_selected_frame() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    let image = app
        .session
        .edit("Image fixture", |doc, _| {
            let mut layer = Layer::raster("Image", doc.pixel_format());
            layer.surface_mut().unwrap().fill_rect(Rect::new(100, 100, 280, 220), &[0.8, 0.2, 0.1, 1.0]);
            let id = layer.id;
            doc.layers.push(layer);
            Ok(id)
        })
        .unwrap();
    let frame = app.run("layer.new.frame", json!({"x":80,"y":80,"width":340,"height":240,"layer":image.0})).unwrap()["layer"].as_u64().unwrap();
    app.ui.tool = Tool::Frame;
    app.ui.panels.context_task_bar = true;
    let mut h = app_harness(app);
    let history = h.state().session.active().unwrap().history.past_len();

    open_fit_menu(&mut h);
    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.query_by_role_and_label(Role::MenuItem, ROWS[2]).is_none());
    let state = h.state().session.active().unwrap();
    assert_eq!(state.history.past_len(), history);
    assert_eq!(state.active_layer, Some(LayerId(frame)));

    open_fit_menu(&mut h);
    let center = h.get_by_role_and_label(Role::MenuItem, ROWS[2]).rect().center();
    click(&mut h, center);
    let state = h.state().session.active().unwrap();
    assert_eq!(state.history.past_len(), history + 1);
    assert_eq!(state.history.undo_label(), Some("Center Content"));
    assert_eq!(state.selected_layers(), [LayerId(frame)]);
    assert_eq!(photocraft_engine::transform_cmds::transform_bounds(&state.doc, state.doc.layer(image).unwrap()), Rect::new(160, 140, 340, 260));
}
