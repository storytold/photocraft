//! #26510: with a dithered GIF, Save for Web's 4-Up encodes its two lower panes with the current settings and the
//! same settings without dither, as the reference application shows them.

use std::sync::Arc;

use craft::ui::patterns::form_dialogs::{Dither, WebFormat, WebView};
use photocraft_engine::web_cmds::Optimized;

use super::tests::{app, pass, set_option};
use super::*;

/// The indexed encode the preview of pane `index` keeps (0 is the current settings, 1 and 2 the lower panes).
fn encoded(app: &PhotocraftApp, index: usize) -> Arc<Optimized> {
    let doc_id = app.session.active().unwrap().doc.id.0;
    app.ctx().data(|d| d.get_temp::<(String, Arc<Optimized>)>(pane_key(doc_id, index).with("indexed-source"))).expect("the pane was encoded").1
}

#[test]
fn four_up_encodes_a_dithered_gif_as_the_current_settings_and_without_dither() {
    let mut app = app();
    // A gradient with more colours than the palette keeps, so the dither changes the encoded pixels.
    app.run("paint.gradient", json!({"from": [0, 0], "to": [119, 0], "colors": ["#ff0000", "#00ff00", "#0000ff"]})).unwrap();
    let id = open_web(&mut app).expect("an open document");
    set_option(&mut app, id, "format", json!(WebFormat::Gif));
    set_option(&mut app, id, "colors", json!(8));
    set_option(&mut app, id, "dither", json!(Dither::Diffusion));
    set_option(&mut app, id, "ditherAmount", json!(88));
    set_option(&mut app, id, "view", json!(WebView::FourUp));
    pass(&mut app);
    let ctx = app.ctx().clone();
    take(&mut app, &ctx);
    let (current, bottom_left, bottom_right) = (encoded(&app, 0), encoded(&app, 1), encoded(&app, 2));
    assert_eq!(bottom_left.preview, current.preview, "the bottom left pane encodes the current settings");
    assert_ne!(bottom_right.preview, current.preview, "dither changes this gradient");

    set_option(&mut app, id, "ditherAmount", json!(0));
    pass(&mut app);
    take(&mut app, &ctx);
    assert_eq!(bottom_right.preview, encoded(&app, 0).preview, "the bottom right pane matches the current settings with zero dither");
}
