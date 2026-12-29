//! #31903: with the default Quick Mask Options (red at 50 %, Masked Areas) in an RGB 8 bit document, a fully masked
//! pixel shows the Quick Mask colour mixed half and half with the picture in linear light, as the reference
//! application shows it: white 255,187,187, blue 188,0,187, yellow 255,187,0 (each channel within 2). The selected
//! area shows the picture unchanged. Every case the issue lists as not measured keeps today's tint: other colours and
//! opacities, Selected Areas, partly masked pixels, 16 and 32 bit, Grayscale, CMYK, Lab, Indexed Color, Quick Mask
//! with a hidden colour channel, a saved channel or a spot channel shown; so do the layer mask overlay and Quick Mask
//! alone with the colour channels hidden.

use super::*;
use photocraft_engine::Session;
use serde_json::json;

/// The measured document: 300x200 px RGB 8 bit, a white Background, a blue and a yellow square on layers above it, a
/// 100x100 px selection, then Select › Edit in Quick Mask Mode with the default options.
fn measured_doc() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    for (x, y, color) in [(10, 10, "#0000ff"), (220, 120, "#ffff00")] {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("select.rect", json!({"x": x, "y": y, "width": 60, "height": 60})).unwrap();
        s.execute("edit.fill", json!({"color": color})).unwrap();
    }
    s.execute("select.rect", json!({"x": 100, "y": 50, "width": 100, "height": 100})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s
}

/// The view `s` shows at `factor`, and the sample of document pixel (`x`, `y`) in it.
fn shown_at(s: &Session, factor: u32, x: u32, y: u32) -> Color32 {
    let st = s.active().unwrap();
    let r = st.doc.bounds();
    let px = render(&st.doc, &st.channel_view, r, factor, Look::default(), st.active_layer).expect("the Quick Mask draws an overlay");
    let w = r.width().div_ceil(factor);
    px[((y / factor) * w + x / factor) as usize]
}

fn near(got: Color32, want: [u8; 3], what: &str) {
    assert_eq!(got.a(), 255, "{what}: an opaque mix, got {got:?}");
    for (g, w) in [got.r(), got.g(), got.b()].into_iter().zip(want) {
        assert!(g.abs_diff(w) <= 2, "{what}: got {got:?}, want {want:?} (each channel within 2)");
    }
}

/// Today's tint: `rgb` at `a` as a premultiplied pixel over a transparent view.
fn today(rgb: [f32; 3], a: f32) -> Color32 {
    Color32::from_rgba_premultiplied(q(rgb[0] * a), q(rgb[1] * a), q(rgb[2] * a), q(a))
}

#[test]
fn default_quick_mask_mixes_in_linear_light_over_white_blue_and_yellow() {
    let s = measured_doc();
    for factor in [1, 2] {
        near(shown_at(&s, factor, 250, 20), [255, 187, 187], &format!("white, factor {factor}"));
        near(shown_at(&s, factor, 40, 40), [188, 0, 187], &format!("blue, factor {factor}"));
        near(shown_at(&s, factor, 250, 150), [255, 187, 0], &format!("yellow, factor {factor}"));
    }
}

#[test]
fn default_quick_mask_leaves_the_selected_area_unchanged() {
    let s = measured_doc();
    for (x, y) in [(150, 100), (100, 50), (199, 149)] {
        assert_eq!(shown_at(&s, 1, x, y), Color32::TRANSPARENT, "selected ({x}, {y}): the picture shows unchanged");
    }
}

/// An 8x4 white document with the left half selected in Quick Mask; `setup` runs before Quick Mask starts.
fn small(setup: impl Fn(&mut Session)) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 8, "height": 4, "background": "white"})).unwrap();
    setup(&mut s);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s
}

const RED: [f32; 3] = [1.0, 0.0, 0.0];

#[test]
fn other_colours_and_opacities_keep_todays_tint() {
    for (options, rgb, a) in [
        (json!({"channel": "quickMask", "color": "#00ff00"}), [0.0, 1.0, 0.0], 0.5),
        (json!({"channel": "quickMask", "color": "#0000ff", "opacity": 50}), [0.0, 0.0, 1.0], 0.5),
        (json!({"channel": "quickMask", "opacity": 80}), RED, 0.8),
        (json!({"channel": "quickMask", "opacity": 100}), RED, 1.0),
        (json!({"channel": "quickMask", "opacity": 25}), RED, 0.25),
    ] {
        let mut s = small(|_| {});
        s.execute("channel.options", options.clone()).unwrap();
        assert_eq!(shown_at(&s, 1, 6, 1), today(rgb, a), "{options}");
        assert_eq!(shown_at(&s, 1, 1, 1), Color32::TRANSPARENT, "{options}: selected");
    }
}

#[test]
fn selected_areas_keeps_todays_tint() {
    let mut s = small(|_| {});
    s.execute("channel.options", json!({"channel": "quickMask", "indicates": "selected"})).unwrap();
    assert_eq!(shown_at(&s, 1, 1, 1), today(RED, 0.5), "selected and coloured");
    assert_eq!(shown_at(&s, 1, 6, 1), Color32::TRANSPARENT, "masked and clear");
}

#[test]
fn partly_masked_pixels_keep_todays_tint() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 8, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 32, "height": 8})).unwrap();
    s.execute("select.modify.feather", json!({"radius": 4})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    let st = s.active().unwrap();
    let quick = st.doc.quick_mask.as_ref().unwrap();
    let strength = sample(&quick.surface, st.doc.bounds(), 1);
    let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap();
    let mut partly = 0;
    for (k, &x) in strength.iter().enumerate() {
        let coverage = 1.0 - x.clamp(0.0, 1.0);
        if coverage > 0.0 && coverage < 1.0 {
            partly += 1;
            assert_eq!(px[k], today(RED, coverage * 0.5), "pixel {k}, strength {x}");
        }
    }
    assert!(partly > 0, "the feather leaves partly masked pixels");
}

#[test]
fn other_depths_and_modes_keep_todays_tint() {
    let docs: [(&str, serde_json::Value, Option<&str>); 6] = [
        ("16 bit", json!({"width": 8, "height": 4, "background": "white", "depth": 16}), None),
        ("32 bit", json!({"width": 8, "height": 4, "background": "white", "depth": 32}), None),
        ("Grayscale", json!({"width": 8, "height": 4, "background": "white", "mode": "grayscale"}), None),
        ("CMYK", json!({"width": 8, "height": 4, "background": "white", "mode": "cmyk"}), None),
        ("Lab", json!({"width": 8, "height": 4, "background": "white", "mode": "lab"}), None),
        ("Indexed Color", json!({"width": 8, "height": 4, "background": "white"}), Some("image.mode.indexedColor")),
    ];
    for (what, new, convert) in docs {
        let mut s = Session::new();
        s.execute("file.new", new).unwrap();
        if let Some(cmd) = convert {
            s.execute(cmd, json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
        }
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
        s.execute("select.editInQuickMaskMode", json!({})).unwrap();
        assert_eq!(shown_at(&s, 1, 6, 1), today(RED, 0.5), "{what}: masked");
        assert_eq!(shown_at(&s, 1, 1, 1), Color32::TRANSPARENT, "{what}: selected");
    }
}

#[test]
fn quick_mask_with_a_hidden_colour_channel_keeps_todays_tint() {
    let mut s = small(|_| {});
    s.execute("channel.setVisible", json!({"channel": "blue", "visible": false})).unwrap();
    // White without blue is yellow; today's tint lays red at 50 % over it in display values.
    assert_eq!(shown_at(&s, 1, 6, 1), Color32::from_rgb(255, 128, 0), "masked");
    assert_eq!(shown_at(&s, 1, 1, 1), Color32::from_rgb(255, 255, 0), "selected");
}

#[test]
fn quick_mask_with_a_saved_channel_shown_keeps_todays_tint() {
    // A saved channel, black (shown as its blue overlay) everywhere, shown with the composite.
    let mut s = small(|s| {
        s.execute("channel.new", json!({"name": "A", "color": "#0000ff", "opacity": 50})).unwrap();
        s.execute("channel.setVisible", json!({"channel": "A", "visible": true})).unwrap();
        s.execute("channel.setVisible", json!({"channel": "composite", "visible": true})).unwrap();
    });
    s.execute("channel.setVisible", json!({"channel": "A", "visible": true})).unwrap();
    let st = s.active().unwrap();
    assert!(st.channel_view.alpha_shown(0), "the saved channel is shown");
    // Blue at 50 %, then red at 50 % over it, premultiplied.
    let blue = [0.0, 0.0, 0.5, 0.5];
    let red: [f32; 4] = std::array::from_fn(|j| if j < 3 { RED[j] * 0.5 + blue[j] * 0.5 } else { 0.5 + blue[3] * 0.5 });
    assert_eq!(shown_at(&s, 1, 6, 1), Color32::from_rgba_premultiplied(q(red[0]), q(red[1]), q(red[2]), q(red[3])), "masked");
    assert_eq!(shown_at(&s, 1, 1, 1), Color32::from_rgba_premultiplied(0, 0, q(0.5), q(0.5)), "selected: only the saved channel");
}

#[test]
fn quick_mask_with_a_spot_channel_shown_keeps_todays_tint() {
    // A cyan spot inked in columns 4 and 5 (masked); column 6 has no ink.
    let s = small(|s| {
        s.execute("select.rect", json!({"x": 4, "y": 0, "width": 2, "height": 4})).unwrap();
        s.execute("channel.newSpot", json!({"color": "#00ffff", "solidity": 0})).unwrap();
    });
    let st = s.active().unwrap();
    let spot = st.doc.channels.iter().position(|c| c.spot.is_some()).unwrap();
    assert!(st.channel_view.alpha_shown(spot), "the spot channel is shown");
    let r = st.doc.bounds();
    let w = r.width() as usize;
    let px = render(&st.doc, &st.channel_view, r, 1, Look::default(), st.active_layer).unwrap();
    // Today: the printed ink, then red at 50 % over it in display values.
    let printed = ChannelView { quick_mask_hidden: true, ..st.channel_view.clone() };
    let ink = render(&st.doc, &printed, r, 1, Look::default(), st.active_layer).unwrap()[w + 4];
    assert_eq!(ink.a(), 255, "the ink prints: {ink:?}");
    let tinted = |x: u8| q(0.5 * (x as f32 / 255.0));
    let want = Color32::from_rgba_premultiplied(q(0.5 + 0.5 * (ink.r() as f32 / 255.0)), tinted(ink.g()), tinted(ink.b()), 255);
    assert_eq!(px[w + 4], want, "masked, inked");
    assert_eq!(px[w + 6], today(RED, 0.5), "masked, no ink");
    assert_eq!(px[w + 1], Color32::TRANSPARENT, "selected");
}

#[test]
fn layer_mask_overlay_looks_as_today() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 8, "height": 4, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": "#ffffff"})).unwrap();
    s.execute("layer.layerMask.hideAll", json!({})).unwrap();
    let st = s.active().unwrap();
    let mut v = st.channel_view.clone();
    v.layer_mask = Some(photocraft_engine::mask_view_cmds::LayerMaskView { layer: st.active_layer.unwrap(), mode: MaskViewMode::Overlay, filter: false });
    let px = render(&st.doc, &v, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap();
    assert!(px.iter().all(|p| *p == today(RED, 0.5)), "the rubylith: {:?}", px[0]);
}

#[test]
fn quick_mask_alone_without_colour_channels_is_grayscale() {
    let mut s = small(|_| {});
    s.execute("channel.setVisible", json!({"channel": "composite", "visible": false})).unwrap();
    assert_eq!(shown_at(&s, 1, 6, 1), Color32::BLACK, "masked");
    assert_eq!(shown_at(&s, 1, 1, 1), Color32::WHITE, "selected");
}

/// The default Quick Mask mixed in linear light over the opaque composite value `p` (sRGB encoded), as 8-bit values.
fn mixed_over(p: [f32; 4]) -> [u8; 3] {
    use photocraft_color::convert::{linear_to_srgb, srgb_to_linear};
    let c = AlphaChannel::DEFAULT_COLOR.to_rgb();
    std::array::from_fn(|j| q(linear_to_srgb(srgb_to_linear(c[j]) * 0.5 + srgb_to_linear(p[j].clamp(0.0, 1.0)) * 0.5)))
}

/// A 16x8 white document with black columns at every even x, the left half selected in Quick Mask.
fn striped() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 16, "height": 8, "background": "white"})).unwrap();
    for x in (0..16).step_by(2) {
        s.execute("select.rect", json!({"x": x, "y": 0, "width": 1, "height": 8})).unwrap();
        s.execute("edit.fill", json!({"color": "#000000"})).unwrap();
    }
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 8})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s
}

/// Zoomed out, the canvas averages each cell of document pixels (Pixel Art Preview off). The masked pixels cover that
/// picture, so they mix with the same average, not with one pixel of the cell.
#[test]
fn zoomed_out_masked_pixels_mix_with_the_averaged_picture() {
    let s = striped();
    let st = s.active().unwrap();
    let r = st.doc.bounds();
    for factor in [2, 4] {
        let canvas = photocraft_compose::render_reduced_by(&st.doc, r, factor);
        // Document pixel (12, 0) is black and masked; its cell is half black, half white.
        let cell = (12 / factor) as usize;
        let p = canvas.px[cell];
        assert!((p[0] - 0.5).abs() < 0.05 && p[3] >= 1.0, "factor {factor}: the canvas shows the cell's average, {p:?}");
        near(shown_at(&s, factor, 12, 0), mixed_over(p), &format!("factor {factor}"));
    }
}

/// With View › Pixel Art Preview on, the canvas shows one pixel per cell, and so do the masked pixels.
#[test]
fn zoomed_out_masked_pixels_follow_pixel_art_preview() {
    let s = striped();
    let st = s.active().unwrap();
    let r = st.doc.bounds();
    for factor in [2, 4] {
        let canvas = photocraft_compose::render_sampled_by(&st.doc, r, factor);
        let cell = (12 / factor) as usize;
        let source = CompositeSource { screen: &Screen::default(), sampled: true };
        let px = render_with_source(&st.doc, &st.channel_view, r, factor, Look::default(), st.active_layer, source).unwrap();
        near(px[cell], mixed_over(canvas.px[cell]), &format!("factor {factor}"));
    }
}

/// The overlay is redrawn when Pixel Art Preview changes, as the canvas picture under it is.
#[test]
fn the_overlay_key_follows_pixel_art_preview() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 4, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    app.run("select.editInQuickMaskMode", json!({})).unwrap();
    app.sync_views();
    let key = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        Overlay::of(app, 0, &st.doc, None).expect("the Quick Mask shows an overlay").key
    };
    let off = key(&app);
    app.ui.view.pixel_art_preview = true;
    assert_ne!(key(&app), off);
}

/// Transparency and position locks give a clear bottom layer a Background's traits, but its clear pixels are not
/// opaque: there the Quick Mask keeps the translucent tint, so the checkerboard still shows under it. Its opaque pixels
/// mix as over any picture.
#[test]
fn clear_pixels_of_a_locked_bottom_layer_keep_the_translucent_tint() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 8, "height": 4, "background": "transparent"})).unwrap();
    s.execute("select.rect", json!({"x": 7, "y": 0, "width": 1, "height": 4})).unwrap();
    s.execute("edit.fill", json!({"color": "#ffffff"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.lockLayers", json!({"transparency": true, "position": true})).unwrap();
    assert!(s.active().unwrap().doc.background().is_some(), "the locks give it a Background's traits");
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    assert_eq!(shown_at(&s, 1, 6, 1), today(RED, 0.5), "masked and clear: today's tint");
    near(shown_at(&s, 1, 7, 1), [255, 187, 187], "masked and opaque white");
}

/// With Color Settings › Desaturate Monitor Colors By on, the canvas desaturates its picture; the masked pixels keep
/// the translucent tint over it rather than an opaque mix that would skip the desaturation.
#[test]
fn monitor_desaturation_keeps_the_translucent_tint() {
    let s = small(|_| {});
    let st = s.active().unwrap();
    let screen = Screen { desaturate: 1.0, ..Screen::default() };
    let source = CompositeSource { screen: &screen, sampled: false };
    let r = st.doc.bounds();
    let px = render_with_source(&st.doc, &st.channel_view, r, 1, Look::default(), st.active_layer, source).unwrap();
    assert_eq!(px[r.width() as usize + 6], today(RED, 0.5), "masked");
}

/// The canvas applies a plate or colour-blindness proof and the Gamut Warning through its display LUT, which the
/// overlay's display transform does not hold: the masked pixels keep the translucent tint over that picture rather
/// than an opaque mix that would hide it (review on #34188). A proof through the proof profile itself still mixes.
#[test]
fn proofs_the_display_transform_cannot_show_keep_the_translucent_tint() {
    let overlay_at = |commands: &[(&str, serde_json::Value)]| {
        let mut app = crate::PhotocraftApp::new(small(|_| {}), crate::Services::default());
        for (id, p) in commands {
            app.session.execute(id, p.clone()).unwrap();
        }
        let st = app.session.active().unwrap();
        let doc = st.doc.clone();
        let overlay = Overlay::of(&app, 0, &doc, None).expect("the Quick Mask draws an overlay");
        let px = overlay.render(&doc, doc.bounds(), 1).unwrap();
        px[doc.bounds().width() as usize + 6]
    };
    for (what, commands) in [
        ("cyan plate", vec![("view.proofSetup.workingCyanPlate", json!({})), ("view.proofColors", json!({"on": true}))]),
        ("protanopia", vec![("view.proofSetup.colorBlindnessProtanopia", json!({})), ("view.proofColors", json!({"on": true}))]),
        ("gamut warning", vec![("view.gamutWarning", json!({"on": true}))]),
    ] {
        assert_eq!(overlay_at(&commands), today(RED, 0.5), "{what}: masked");
    }
    let profile = overlay_at(&[("view.proofColors", json!({"on": true}))]);
    assert_eq!(profile.a(), 255, "a profile proof still mixes opaque: {profile:?}");
}
