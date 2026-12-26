use super::*;
use crate::dialogs::testing::{cancel, show};

#[test]
fn command_click_asks_for_a_spot_channel_before_changing_anything() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    let click = |app: &mut PhotocraftApp| apply_footer(app, &ctx, ChannelsFooterButton::New, &[], Mods::CMD);
    click(&mut app);
    assert!(app.framework.dialogs.is_empty());
    app.run("file.new", json!({"width":16,"height":16})).unwrap();
    let past = app.session.active().unwrap().history.past_len();
    click(&mut app);
    show(&mut app);
    let id = app.framework.dialogs.open_dialogs().last().unwrap().id;
    let fields = crate::dialogs::new_layer_ui::testing::fields(&app, id);
    assert!(fields.text("name").unwrap().starts_with("Spot Color"));
    cancel(&mut app, id).unwrap();
    assert!(app.session.active().unwrap().doc.channels.is_empty());
    assert_eq!(app.session.active().unwrap().history.past_len(), past);
}
