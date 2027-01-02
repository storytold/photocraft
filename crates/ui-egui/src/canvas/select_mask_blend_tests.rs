//! #31866: Select and Mask's Overlay, On Black and On White views mix opaque RGB 8-bit
//! backdrops with the view colour in linear light rather than display values.

use craft::imaging::selection::ColorIndicates;
use craft::imaging::ui::mask_view::{MaskViewChange, MaskViewMode, MaskViewState};
use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Size};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use super::preview_proxy;

const WHITE: [u8; 3] = [255, 255, 255];
const GREY: [u8; 3] = [128, 128, 128];
const BLUE: [u8; 3] = [30, 60, 220];
const RED: [u8; 3] = [220, 30, 30];

/// 40 × 10 RGB 8-bit document with four 10 px vertical strips (White, Grey 128, Blue, Red)
/// and the Red strip (`x >= 30`) selected.
fn test_doc() -> Document {
    let mut doc = Document::with_background("d", Size::new(40, 10), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    if let Some(bg) = doc.layers.first_mut().and_then(|l| l.surface_mut()) {
        for (i, [r, g, b]) in [WHITE, GREY, BLUE, RED].into_iter().enumerate() {
            let x0 = i as i32 * 10;
            bg.fill_rect(Rect::new(x0, 0, x0 + 10, 10), &[f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0]);
        }
    }
    let mut sel = Surface::new(PixelFormat::GRAY8);
    sel.fill_rect(Rect::new(30, 0, 40, 10), &[1.0]);
    doc.selection = Some(sel);
    doc
}

fn recipe(mode: MaskViewMode, opacity: f32, indicates: ColorIndicates) -> super::MaskViewRecipe {
    let mut state = MaskViewState::default();
    state.apply(MaskViewChange::Mode(mode));
    state.apply(MaskViewChange::Opacity(mode, opacity));
    state.overlay_indicates = indicates;
    state.recipe()
}

fn flatten_u8(doc: &Document, x: i32, y: i32) -> [u8; 4] {
    let s = photocraft_compose::flatten_to_surface(doc, PixelFormat::RGBA8, None);
    let px = s.pixel(x, y);
    [px[0], px[1], px[2], px[3]].map(|v| (v * 255.0).round() as u8)
}

fn assert_rgb_near(got: [u8; 4], want: [u8; 3], label: &str) {
    assert_eq!(got[3], 255, "{label}: opaque {got:?}");
    for c in 0..3 {
        assert!(got[c].abs_diff(want[c]) <= 2, "{label}: got {got:?}, want {want:?}");
    }
}

#[test]
fn overlay_on_black_and_on_white_mix_in_linear_light_at_50_percent() {
    let doc = test_doc();
    let active = doc.layers.first().map(|l| l.id);
    let params = json!({"radius": 0});

    let overlay_masked = preview_proxy(doc.clone(), active, &params, &recipe(MaskViewMode::Overlay, 50.0, ColorIndicates::MaskedAreas), true, 1, None).unwrap();
    assert_rgb_near(flatten_u8(&overlay_masked, 5, 5), [255, 187, 187], "Overlay Masked White");
    assert_rgb_near(flatten_u8(&overlay_masked, 15, 5), [205, 92, 92], "Overlay Masked Grey");
    assert_rgb_near(flatten_u8(&overlay_masked, 25, 5), [189, 41, 161], "Overlay Masked Blue");
    assert_rgb_near(flatten_u8(&overlay_masked, 35, 5), RED, "Overlay Masked Selected Red unchanged");

    let overlay_selected =
        preview_proxy(doc.clone(), active, &params, &recipe(MaskViewMode::Overlay, 50.0, ColorIndicates::SelectedAreas), true, 1, None).unwrap();
    assert_rgb_near(flatten_u8(&overlay_selected, 5, 5), WHITE, "Overlay Selected White untouched");
    assert_rgb_near(flatten_u8(&overlay_selected, 15, 5), GREY, "Overlay Selected Grey untouched");
    assert_rgb_near(flatten_u8(&overlay_selected, 25, 5), BLUE, "Overlay Selected Blue untouched");
    assert_rgb_near(flatten_u8(&overlay_selected, 35, 5), [238, 19, 19], "Overlay Selected Red");

    let on_black = preview_proxy(doc.clone(), active, &params, &recipe(MaskViewMode::OnBlack, 50.0, ColorIndicates::MaskedAreas), true, 1, None).unwrap();
    assert_rgb_near(flatten_u8(&on_black, 5, 5), [187, 187, 187], "OnBlack White");
    assert_rgb_near(flatten_u8(&on_black, 15, 5), [92, 92, 92], "OnBlack Grey");
    assert_rgb_near(flatten_u8(&on_black, 25, 5), [19, 41, 161], "OnBlack Blue");
    assert_rgb_near(flatten_u8(&on_black, 35, 5), RED, "OnBlack Selected Red unchanged");

    let on_white = preview_proxy(doc, active, &params, &recipe(MaskViewMode::OnWhite, 50.0, ColorIndicates::MaskedAreas), true, 1, None).unwrap();
    assert_rgb_near(flatten_u8(&on_white, 5, 5), WHITE, "OnWhite White");
    assert_rgb_near(flatten_u8(&on_white, 15, 5), [205, 205, 205], "OnWhite Grey");
    assert_rgb_near(flatten_u8(&on_white, 25, 5), [189, 192, 238], "OnWhite Blue");
    assert_rgb_near(flatten_u8(&on_white, 35, 5), RED, "OnWhite Selected Red unchanged");
}

#[test]
fn extreme_opacities_onion_skin_and_original_doc_stay_intact() {
    let doc = test_doc();
    let active = doc.layers.first().map(|l| l.id);
    let params = json!({"radius": 0});

    for (mode, full) in [(MaskViewMode::Overlay, [255, 0, 0]), (MaskViewMode::OnBlack, [0, 0, 0]), (MaskViewMode::OnWhite, [255, 255, 255])] {
        let zero = preview_proxy(doc.clone(), active, &params, &recipe(mode, 0.0, ColorIndicates::MaskedAreas), true, 1, None).unwrap();
        assert_rgb_near(flatten_u8(&zero, 15, 5), GREY, &format!("{mode:?} 0%"));

        let hundred = preview_proxy(doc.clone(), active, &params, &recipe(mode, 100.0, ColorIndicates::MaskedAreas), true, 1, None).unwrap();
        assert_rgb_near(flatten_u8(&hundred, 15, 5), full, &format!("{mode:?} 100%"));
    }

    // Onion Skin still shows 80 % background alpha (no linear veil fill) and leaves document pixels unchanged.
    let onion = preview_proxy(doc.clone(), active, &params, &recipe(MaskViewMode::OnionSkin, 20.0, ColorIndicates::MaskedAreas), true, 1, None).unwrap();
    let px = flatten_u8(&onion, 15, 5);
    assert!(px[3].abs_diff(204) <= 2, "OnionSkin 20% leaves 80% alpha, got {px:?}");
    assert_eq!(flatten_u8(&doc, 15, 5), [128, 128, 128, 255]);
}

#[test]
fn unmeasured_opacities_keep_the_display_value_mix() {
    let doc = test_doc();
    let active = doc.layers.first().map(|l| l.id);
    let params = json!({"radius": 0});

    // On Black at 25 % over white: 75 % of 255 in display values, not the linear-light mix.
    let on_black = preview_proxy(doc.clone(), active, &params, &recipe(MaskViewMode::OnBlack, 25.0, ColorIndicates::MaskedAreas), true, 1, None).unwrap();
    assert_rgb_near(flatten_u8(&on_black, 5, 5), [191, 191, 191], "OnBlack 25% White");

    let overlay = preview_proxy(doc, active, &params, &recipe(MaskViewMode::Overlay, 75.0, ColorIndicates::MaskedAreas), true, 1, None).unwrap();
    assert_rgb_near(flatten_u8(&overlay, 5, 5), [255, 64, 64], "Overlay 75% White");
}

#[test]
fn translucent_backdrop_keeps_a_translucent_tint() {
    let mut doc = test_doc();
    if let Some(bg) = doc.layers.first_mut().and_then(|l| l.surface_mut()) {
        bg.fill_rect(Rect::new(10, 0, 20, 10), &[128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 0.5]);
    }
    let active = doc.layers.first().map(|l| l.id);
    let params = json!({"radius": 0});
    let view = preview_proxy(doc, active, &params, &recipe(MaskViewMode::Overlay, 50.0, ColorIndicates::MaskedAreas), true, 1, None).unwrap();
    let px = flatten_u8(&view, 15, 5);
    // Red at 50 % over grey at 50 % alpha: alpha 0.75, and the red tint is not the opaque linear mix (205, 92, 92).
    assert!(px[3].abs_diff(191) <= 3, "translucent pixel stays translucent, got {px:?}");
    assert!(px[0].abs_diff(213) <= 4 && px[1].abs_diff(43) <= 4, "display-value tint over the translucent pixel, got {px:?}");
}

/// The view of `doc` at Overlay 50 %, with the session's verdict on whether it is taken in sRGB.
fn overlay_of(session: &photocraft_engine::Session, doc: Document) -> Document {
    let active = doc.layers.first().map(|l| l.id);
    let srgb = super::takes_srgb(session, &doc);
    preview_proxy(doc, active, &json!({"radius": 0}), &recipe(MaskViewMode::Overlay, 50.0, ColorIndicates::MaskedAreas), srgb, 1, None).unwrap()
}

#[test]
fn a_tagged_rgb8_document_keeps_the_display_value_mix() {
    let session = photocraft_engine::Session::new();
    let mut tagged = test_doc();
    tagged.icc_profile = Some(craft::cms::Builtin::AdobeRgbCompat.profile().to_bytes());
    let view = overlay_of(&session, tagged);
    assert_rgb_near(flatten_u8(&view, 5, 5), [255, 128, 128], "Overlay Adobe RGB White");
    assert_rgb_near(flatten_u8(&view, 15, 5), [192, 64, 64], "Overlay Adobe RGB Grey");
}

#[test]
fn an_untagged_document_under_a_non_srgb_working_space_keeps_the_display_value_mix() {
    use photocraft_engine::color_cmds::ColorExt as _;
    let mut working = photocraft_engine::Session::new();
    working.color_mut().settings.working_rgb = "adobe-rgb-compat".into();
    let view = overlay_of(&working, test_doc());
    assert_rgb_near(flatten_u8(&view, 5, 5), [255, 128, 128], "Overlay untagged Adobe RGB working space White");
    assert_rgb_near(flatten_u8(&view, 15, 5), [192, 64, 64], "Overlay untagged Adobe RGB working space Grey");
}

#[test]
fn an_srgb_tagged_document_mixes_in_linear_light_like_an_untagged_one() {
    let session = photocraft_engine::Session::new();
    let mut tagged = test_doc();
    tagged.icc_profile = Some(craft::cms::Builtin::Srgb.profile().to_bytes());
    let view = overlay_of(&session, tagged);
    assert_rgb_near(flatten_u8(&view, 5, 5), [255, 187, 187], "Overlay sRGB tagged White");
    assert_rgb_near(flatten_u8(&view, 15, 5), [205, 92, 92], "Overlay sRGB tagged Grey");
}

#[test]
fn non_rgb8_documents_keep_the_display_value_mix() {
    let mut doc = Document::with_background("d", Size::new(40, 10), ColorMode::Rgb, SampleType::U16, Color::WHITE);
    let mut sel = Surface::new(PixelFormat::GRAY8);
    sel.fill_rect(Rect::new(30, 0, 40, 10), &[1.0]);
    doc.selection = Some(sel);
    let active = doc.layers.first().map(|l| l.id);
    let params = json!({"radius": 0});
    let view = preview_proxy(doc, active, &params, &recipe(MaskViewMode::Overlay, 50.0, ColorIndicates::MaskedAreas), true, 1, None).unwrap();
    assert_rgb_near(flatten_u8(&view, 5, 5), [255, 128, 128], "Overlay 16-bit White");
}
