//! #27246: with every ink of a Multichannel document targeted, as right after the conversion, the
//! Box Blur dialog opens from the menu and its preview blurs every ink, as OK does.

use serde_json::json;

use super::*;

const BOX_BLUR: &str = "filter.blur.boxBlur";

fn channels(doc: &Document) -> Vec<Vec<f32>> {
    doc.channels.iter().map(|c| c.surface.read_region(doc.bounds())).collect()
}

/// The channels of the Box Blur dialog's preview.
fn previewed(app: &mut PhotocraftApp) -> Vec<Vec<f32>> {
    let ctx = app.ctx().clone();
    ensure_filter_preview(app, 0, &ctx).expect("a preview");
    channels(app.filter_preview.as_ref().and_then(|p| p.result.as_deref()).expect("a preview result"))
}

#[test]
fn the_box_blur_preview_shows_every_ink_until_one_channel_is_targeted() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    app.session
        .edit("picture", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(photocraft_geom::Rect::new(8, 8, 24, 24), &[0.1, 0.4, 0.7, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    let sharp = channels(&app.session.active().unwrap().doc);
    assert!(crate::menus::is_enabled(&app, BOX_BLUR), "no click in the Channels panel is needed");
    crate::filter_dialog::open(&mut app, BOX_BLUR).expect("the dialog opens");
    crate::dialogs::testing::show(&mut app);

    let every_ink = previewed(&mut app);
    assert_eq!(every_ink.len(), 3);
    assert!((0..3).all(|ink| every_ink[ink] != sharp[ink]), "every ink is blurred");
    // The same request with one row targeted: a preview of its own, of that ink alone.
    app.session.execute("channel.target", json!({"channel": 0})).unwrap();
    assert_eq!(previewed(&mut app), [every_ink[0].clone(), sharp[1].clone(), sharp[2].clone()]);
    app.session.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert_eq!(previewed(&mut app), every_ink);

    app.run(BOX_BLUR, json!({})).unwrap();
    assert_eq!(channels(&app.session.active().unwrap().doc), every_ink, "OK does what the preview showed");
}

/// OK refuses that map: each ink would read one that the inks before it had already changed.
#[test]
fn displace_with_the_document_as_its_own_map_has_no_preview_and_says_why_once() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    let id = crate::filter_dialog::open(&mut app, "filter.distort.displace").expect("the dialog opens");
    crate::dialogs::testing::show(&mut app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "mapDocument", json!("0")).expect("the dialog takes a map");
    for reported in [true, false] {
        app.ui.status.clear();
        assert!(ensure_filter_preview(&mut app, 0, &ctx).is_none());
        assert!(app.filter_preview.as_ref().expect("the refused request").result.is_none(), "not the first ink alone");
        assert_eq!(app.ui.status.contains("target a channel"), reported, "{}", app.ui.status);
    }
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
}
