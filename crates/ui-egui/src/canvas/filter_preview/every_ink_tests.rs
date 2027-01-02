//! #27246: with every ink of a Multichannel document targeted, as right after the conversion, the
//! Box Blur dialog opens from the menu and its preview blurs every ink, as OK does.

use serde_json::json;

use super::*;

const BOX_BLUR: &str = "filter.blur.boxBlur";

fn channels(doc: &Document) -> Vec<Vec<f32>> {
    doc.channels.iter().map(|c| c.surface.read_region(doc.bounds())).collect()
}

/// The channels of the dialog's preview.
fn previewed(app: &mut PhotocraftApp) -> Vec<Vec<f32>> {
    let ctx = app.ctx().clone();
    ensure_filter_preview(app, 0, &ctx).expect("a preview");
    channels(app.filter_preview.as_ref().and_then(|p| p.result.as_deref()).expect("a preview result"))
}

#[test]
fn pointillize_previews_the_single_ink_background_in_every_channel() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.session.execute("channel.target", json!({"channel": 0})).unwrap();
    app.session.tools.background = [0.45, 0.45, 0.45, 1.0];
    app.session.execute("channel.target", json!({"channel": "composite"})).unwrap();
    let command = "filter.pixelate.pointillize";
    let before = channels(&app.session.active().unwrap().doc);
    crate::filter_dialog::open(&mut app, command).unwrap();
    crate::dialogs::testing::show(&mut app);
    let preview = previewed(&mut app);
    assert!(preview.iter().zip(&before).all(|(p, b)| p != b));
    app.run(command, json!({})).unwrap();
    assert_eq!(channels(&app.session.active().unwrap().doc), preview);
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

/// #29863: Fibers draws with the foreground and background colours, in the preview as in OK.
#[test]
fn the_fibers_preview_draws_with_the_colours_that_ok_uses() {
    const FIBERS: &str = "filter.render.fibers";
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": [0.6, 0.6, 0.6, 1.0], "background": [0.3, 0.3, 0.3, 1.0]})).unwrap();
    crate::filter_dialog::open(&mut app, FIBERS).expect("the dialog opens");
    crate::dialogs::testing::show(&mut app);
    let preview = previewed(&mut app);
    app.run(FIBERS, json!({})).unwrap();
    assert!(channels(&app.session.active().unwrap().doc) == preview, "OK does what the preview showed");
}

const TILES: &str = "filter.stylize.tiles";
const GREY: [f32; 4] = [0.5, 0.5, 0.5, 1.0];
/// Tiles draws a new pattern on every run without one (#32167).
const SEED: u32 = 37;

/// Opens the Tiles dialog with [`SEED`].
fn open_tiles(app: &mut PhotocraftApp) {
    let id = crate::filter_dialog::open(app, TILES).expect("Tiles opens");
    crate::dialogs::testing::show(app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "seed", json!(SEED)).unwrap();
}

/// What a run with the swatches `foreground` and `background` leaves in the inks, taken back afterwards.
fn ink_result(app: &mut PhotocraftApp, foreground: [f32; 4], background: [f32; 4]) -> Vec<Vec<f32>> {
    app.run(TILES, json!({"foreground": foreground, "background": background, "seed": SEED})).unwrap();
    let result = channels(&app.session.active().unwrap().doc);
    app.session.undo();
    result
}

#[test]
fn tiles_preview_fills_the_gaps_with_the_same_single_ink_swatch_as_ok() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 128, "height": 128, "background": "white"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("channel.target", json!({"channel": 1})).unwrap();
    app.run("tools.setColors", json!({"background": GREY})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    let before = channels(&app.session.active().unwrap().doc);
    // The pair of one ink, put aside while every ink is targeted.
    let single = app.session.tools.other_colors;
    assert_eq!(single[1], GREY);
    open_tiles(&mut app);
    let preview = previewed(&mut app);
    app.run(TILES, json!({"seed": SEED})).unwrap();
    let after = channels(&app.session.active().unwrap().doc);
    assert!((0..3).all(|ink| after[ink] != before[ink]));
    assert!(preview == after, "preview must use the single-ink swatches from the live session");
    // The swatches are what fills the gaps: the same run with that pair named, and with another one.
    app.session.undo();
    assert!(ink_result(&mut app, single[0], single[1]) == after, "the single-ink pair fills the gaps");
    assert!(ink_result(&mut app, single[0], [0.0, 0.0, 0.0, 1.0]) != after, "another background changes them");
}

/// The one ink of a converted Grayscale picture is every ink and one ink: its swatches are the live ones.
#[test]
fn tiles_preview_keeps_the_custom_swatches_of_the_only_ink() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 128, "height": 128, "mode": "grayscale", "background": "white"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("tools.setColors", json!({"background": GREY})).unwrap();
    let st = app.session.active().unwrap();
    assert!(st.channel_view.all_inks && st.doc.channels.len() == 1);
    let before = channels(&st.doc);
    let live = (app.session.tools.foreground, app.session.tools.background);
    assert_eq!(live.1, GREY);
    open_tiles(&mut app);
    let preview = previewed(&mut app);
    app.run(TILES, json!({"seed": SEED})).unwrap();
    let after = channels(&app.session.active().unwrap().doc);
    assert!(after != before);
    assert!(preview == after, "OK does what the preview showed");
    app.session.undo();
    assert!(ink_result(&mut app, live.0, live.1) == after, "the live pair fills the gaps");
    assert!(ink_result(&mut app, live.0, [0.0, 0.0, 0.0, 1.0]) != after, "another background changes them");
}

/// A merged copy of a Multichannel picture has its inks and a layer of pixels: Tiles filters that layer, with the swatches
/// in use, and so does its preview.
#[test]
fn tiles_preview_keeps_the_live_swatches_for_the_pixel_layer_that_ok_filters() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 128, "height": 128, "background": "white"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("image.duplicate", json!({"mergedOnly": true})).unwrap();
    app.run("tools.setColors", json!({"background": GREY})).unwrap();
    let st = app.session.active().unwrap();
    assert!(!st.doc.is_multichannel_inks_only() && st.doc.mode == photocraft_color::ColorMode::Multichannel);
    let pixels = |doc: &Document| doc.layers.last().unwrap().surface().unwrap().read_region(doc.bounds());
    let (inks, layer) = (channels(&st.doc), pixels(&st.doc));
    open_tiles(&mut app);
    let (ctx, idx) = (app.ctx().clone(), app.session.active_index().expect("the copy is open"));
    ensure_filter_preview(&mut app, idx, &ctx).expect("a preview");
    let preview = app.filter_preview.as_ref().and_then(|p| p.result.as_deref()).expect("a preview result");
    let shown = (channels(preview), pixels(preview));
    assert!(shown.0 == inks && shown.1 != layer, "the layer alone is filtered");
    app.run(TILES, json!({"seed": SEED})).unwrap();
    let doc = &app.session.active().unwrap().doc;
    assert!((channels(doc), pixels(doc)) == shown, "preview must use the live swatches, as OK does");
}

#[test]
fn solarize_previews_the_composite_tone_of_one_ink_but_a_named_ink_uses_samples() {
    for single in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 48, "height": 32, "mode": "grayscale", "background": "white"})).unwrap();
        app.run("image.mode.multichannel", json!({})).unwrap();
        if single {
            app.session.execute("channel.target", json!({"channel": 0})).unwrap();
        }
        let cmd = "filter.stylize.solarize";
        let before = channels(&app.session.active().unwrap().doc);
        crate::filter_dialog::open(&mut app, cmd).unwrap();
        crate::dialogs::testing::show(&mut app);
        let preview = previewed(&mut app);
        app.run(cmd, json!({})).unwrap();
        assert_eq!(channels(&app.session.active().unwrap().doc), preview, "single={single}");
        assert_eq!(preview == before, single);
    }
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

/// Add Noise draws a seed when its dialog opens: every ink gets its pattern in the preview and at OK (#27303).
#[test]
fn the_add_noise_preview_shows_every_ink_as_ok_leaves_it() {
    for monochromatic in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
        app.run("edit.fill", json!({"color": "#808080"})).unwrap();
        app.run("image.mode.multichannel", json!({})).unwrap();
        assert!(crate::menus::is_enabled(&app, "filter.noise.addNoise"), "no click in the Channels panel is needed");
        let id = crate::filter_dialog::open(&mut app, "filter.noise.addNoise").expect("the dialog opens");
        crate::dialogs::testing::show(&mut app);
        let ctx = app.ctx().clone();
        app.framework.dialogs.set_json_field(&ctx, id, "monochromatic", json!(monochromatic)).unwrap();
        let shown = previewed(&mut app);
        assert_eq!(shown[0] == shown[1] && shown[1] == shown[2], monochromatic);
        crate::dialogs::confirm(&mut app, &ctx, id).expect("OK");
        assert_eq!(channels(&app.session.active().unwrap().doc), shown, "OK does what the preview showed");
    }
}

/// Crystallize draws a seed when its dialog opens too, and cuts every ink into the same cells (#27722).
#[test]
fn the_crystallize_preview_shows_the_same_cells_in_every_ink_as_ok_leaves_them() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 20, "height": 12})).unwrap();
    app.run("edit.fill", json!({"color": "#404040"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    let before = channels(&app.session.active().unwrap().doc);
    assert!(crate::menus::is_enabled(&app, "filter.pixelate.crystallize"), "no click in the Channels panel is needed");
    let id = crate::filter_dialog::open(&mut app, "filter.pixelate.crystallize").expect("the dialog opens");
    crate::dialogs::testing::show(&mut app);
    let ctx = app.ctx().clone();
    let shown = previewed(&mut app);
    assert!(shown[0] != before[0] && shown[0] == shown[1] && shown[1] == shown[2]);
    crate::dialogs::confirm(&mut app, &ctx, id).expect("OK");
    assert_eq!(channels(&app.session.active().unwrap().doc), shown, "OK does what the preview showed");
}
