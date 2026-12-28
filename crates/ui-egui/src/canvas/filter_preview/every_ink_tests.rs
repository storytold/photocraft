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

#[test]
fn tiles_preview_fills_the_gaps_with_the_same_single_ink_swatch_as_ok() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 128, "height": 128, "background": "white"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("channel.target", json!({"channel": 1})).unwrap();
    app.run("tools.setColors", json!({"background": [0.5, 0.5, 0.5, 1.0]})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    let before = channels(&app.session.active().unwrap().doc);
    let tiles = "filter.stylize.tiles";
    crate::filter_dialog::open(&mut app, tiles).expect("Tiles opens on every ink");
    crate::dialogs::testing::show(&mut app);
    let preview = previewed(&mut app);
    app.run(tiles, json!({})).unwrap();
    let after = channels(&app.session.active().unwrap().doc);
    assert!((0..3).all(|ink| after[ink] != before[ink]));
    assert!(preview == after, "preview must use the single-ink swatches from the live session");
}

/// A converted grayscale picture has one ink and nothing else to pick in its place.
#[test]
fn the_box_blur_preview_shows_the_only_ink() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 48, "height": 32, "mode": "grayscale", "background": "white"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.session
        .edit("picture", |doc, _| {
            doc.channels[0].surface.fill_rect(photocraft_geom::Rect::new(8, 8, 24, 24), &[0.4]);
            Ok(())
        })
        .unwrap();
    let st = app.session.active().unwrap();
    assert!(st.channel_view.all_inks && st.doc.channels.len() == 1);
    let sharp = channels(&st.doc);
    assert!(crate::menus::is_enabled(&app, BOX_BLUR));
    crate::filter_dialog::open(&mut app, BOX_BLUR).expect("the dialog opens");
    crate::dialogs::testing::show(&mut app);
    let preview = previewed(&mut app);
    assert!(preview != sharp, "the ink is blurred");
    app.run(BOX_BLUR, json!({})).unwrap();
    assert_eq!(channels(&app.session.active().unwrap().doc), preview, "OK does what the preview showed");
}

/// OK blurs a layer with pixels instead of the inks, and so does the preview.
#[test]
fn the_box_blur_preview_shows_the_pixel_layer_that_ok_blurs() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.session
        .edit("layer", |doc, active| {
            let mut layer = photocraft_doc::Layer::raster("Pixels", doc.pixel_format());
            layer.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(8, 8, 24, 24), &[0.1, 0.4, 0.7, 1.0]);
            *active = Some(layer.id);
            doc.layers.push(layer);
            // Something in the first ink that a blur would change.
            doc.channels[0].surface.fill_rect(photocraft_geom::Rect::new(30, 8, 40, 24), &[1.0]);
            Ok(())
        })
        .unwrap();
    assert!(app.session.active().unwrap().channel_view.all_inks);
    let shown = |doc: &Document| (channels(doc), doc.layers.last().unwrap().surface().unwrap().read_region(doc.bounds()));
    let sharp = shown(&app.session.active().unwrap().doc);
    crate::filter_dialog::open(&mut app, BOX_BLUR).expect("the dialog opens");
    crate::dialogs::testing::show(&mut app);
    previewed(&mut app);
    let preview = shown(app.filter_preview.as_ref().and_then(|p| p.result.as_deref()).expect("a preview result"));
    assert!(preview.0 == sharp.0 && preview.1 != sharp.1, "the layer alone is blurred");
    app.run(BOX_BLUR, json!({})).unwrap();
    assert!(shown(&app.session.active().unwrap().doc) == preview, "OK does what the preview showed");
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
