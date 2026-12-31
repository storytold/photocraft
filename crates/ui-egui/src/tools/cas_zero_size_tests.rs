use super::*;
use craft::behavior::{EditEvent, GestureId, Mixed};
use craft::draw::ui::transform::TransformRow;

fn scale_box() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 40, "height": 24})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    app
}

fn field(t: &mut FreeTransform, event: EditEvent<TransformRow>) {
    let mut edit = TransformEdit::Fields(Box::new(event));
    if keep_valid_size(t, &mut edit) {
        t.session.apply(edit, 0.0);
    }
}

#[test]
fn collapsed_fields_keep_the_previous_size_and_allow_the_next_edit() {
    for (width, height) in [(0.0, 1.0), (1.0, 0.0), (0.0, 0.0)] {
        let mut app = scale_box();
        let t = app.ui.transform.as_mut().unwrap();
        let start = TransformRow::new(*t.session.state(), 0.0);
        let mut flat = start;
        let origin = flat.state.quad[0];
        for corner in &mut flat.state.quad {
            corner.x = origin.x + width * (corner.x - origin.x);
            corner.y = origin.y + height * (corner.y - origin.y);
        }
        field(t, EditEvent::set(Mixed::Same(start), flat, "Size".into(), None));
        assert_eq!(box_size(t), [40.0, 24.0]);
        let id = GestureId::new(1);
        field(t, EditEvent::begin(id, Mixed::Same(start), "Size".into(), None));
        let mut valid = start;
        for corner in &mut valid.state.quad {
            corner.x = origin.x + 0.5 * (corner.x - origin.x);
        }
        field(t, EditEvent::update(id, valid));
        field(t, EditEvent::update(id, flat));
        field(t, EditEvent::commit(id, Mixed::Same(start), flat));
        assert_eq!(box_size(t), [20.0, 24.0]);
        assert!(!t.session.dragging());
        let params = params(t, t.content_aware.as_ref().unwrap(), true);
        assert_eq!(params["width"], 20.0);
        assert_eq!(params["height"], 24.0);
        field(t, EditEvent::set(Mixed::Same(valid), start, "Size".into(), None));
        assert_eq!(box_size(t), [40.0, 24.0]);
    }
}

#[test]
fn a_box_already_flat_from_a_handle_drag_can_still_move() {
    let mut app = scale_box();
    let t = app.ui.transform.as_mut().unwrap();
    t.edit_box(|state| {
        state.quad[1] = state.quad[0];
        state.quad[2] = state.quad[3];
    });
    let before = TransformRow::new(*t.session.state(), 0.0);
    let mut moved = before;
    for corner in &mut moved.state.quad {
        corner.x += 5.0;
    }
    field(t, EditEvent::set(Mixed::Same(before), moved, "X".into(), None));
    assert_eq!(t.session.quad(), moved.state.quad);
}
