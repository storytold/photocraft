use super::*;
use craft::imaging::ui::mask_view::{MaskViewChange, MaskViewMode, MaskViewState};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::Size;
use serde_json::json;

fn onion_recipe(opacity: f32) -> MaskViewRecipe {
    let mut state = MaskViewState::default();
    state.apply(MaskViewChange::Mode(MaskViewMode::OnionSkin));
    state.apply(MaskViewChange::Opacity(MaskViewMode::OnionSkin, opacity));
    state.recipe()
}

fn pixel(doc: &Document, x: i32, y: i32) -> Vec<f32> {
    photocraft_compose::flatten_to_surface(doc, PixelFormat::RGBA8, None).pixel(x, y)
}

fn near(a: &[f32], b: &[f32]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02)
}

fn painted(name: &str, format: PixelFormat, fill: impl Fn(Rect) -> [f32; 4]) -> Layer {
    let mut layer = Layer::raster(name, format);
    if let Some(s) = layer.surface_mut() {
        for rect in [Rect::new(0, 0, 20, 20), Rect::new(20, 0, 30, 20), Rect::new(30, 0, 40, 20)] {
            s.fill_rect(rect, &fill(rect));
        }
    }
    layer
}

/// White Background below a root active layer: a selected area, a grey area and a blue area,
/// all outside the selection except the first. A red layer sits above the active one.
fn measured_doc(lower_visible: bool) -> (Document, LayerId, LayerId) {
    let mut doc = Document::with_background("d", Size::new(40, 20), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    doc.layers[0].visible = lower_visible;
    let active = painted("Active", doc.pixel_format(), |rect| {
        if rect.x0 < 20 {
            [0.2, 0.4, 0.6, 1.0]
        } else if rect.x0 < 30 {
            [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]
        } else {
            [30.0 / 255.0, 60.0 / 255.0, 220.0 / 255.0, 1.0]
        }
    });
    let active_id = active.id;
    doc.layers.push(active);
    let mut upper = Layer::raster("Upper", doc.pixel_format());
    if let Some(s) = upper.surface_mut() {
        s.fill_rect(Rect::new(0, 0, 40, 20), &[1.0, 0.0, 0.0, 1.0]);
    }
    let upper_id = upper.id;
    doc.layers.push(upper);
    let mut sel = Surface::new(PixelFormat::GRAY8);
    sel.fill_rect(Rect::new(0, 0, 20, 20), &[1.0]);
    doc.selection = Some(sel);
    (doc, active_id, upper_id)
}

#[test]
fn onion_fades_unselected_into_visible_lower_root_layer() {
    let (doc, active, upper) = measured_doc(true);
    let shown = preview_proxy(doc.clone(), Some(active), &json!({"radius": 0}), &onion_recipe(20.0), 1, None).expect("a preview");
    let selected = pixel(&shown, 5, 10);
    assert!(near(&selected, &[0.2, 0.4, 0.6, 1.0]), "selected area stays opaque and unchanged: {selected:?}");
    let grey = pixel(&shown, 25, 10);
    assert!(near(&grey, &[153.0 / 255.0, 153.0 / 255.0, 153.0 / 255.0, 1.0]), "grey at 20%: {grey:?}");
    let blue = pixel(&shown, 35, 10);
    assert!(near(&blue, &[74.0 / 255.0, 98.0 / 255.0, 227.0 / 255.0, 1.0]), "blue at 20%: {blue:?}");
    assert!(shown.layer(upper).is_some_and(|l| !l.visible), "the layer above stays hidden");

    let shown = preview_proxy(doc, Some(active), &json!({"radius": 0}), &onion_recipe(100.0), 1, None).expect("a preview");
    assert!(near(&pixel(&shown, 25, 10), &[1.0, 1.0, 1.0, 1.0]), "grey at 100% shows the white below");
    assert!(near(&pixel(&shown, 35, 10), &[1.0, 1.0, 1.0, 1.0]), "blue at 100% shows the white below");
    assert!(near(&pixel(&shown, 5, 10), &[0.2, 0.4, 0.6, 1.0]), "selected area stays opaque at 100%");
}

#[test]
fn onion_without_visible_lower_keeps_unselected_transparent() {
    let (doc, active, _) = measured_doc(false);
    let shown = preview_proxy(doc, Some(active), &json!({"radius": 0}), &onion_recipe(20.0), 1, None).expect("a preview");
    let grey = pixel(&shown, 25, 10);
    assert!(near(&grey, &[128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 0.8]), "no visible lower layer: grey stays transparent: {grey:?}");
    let blue = pixel(&shown, 35, 10);
    assert!(near(&blue, &[30.0 / 255.0, 60.0 / 255.0, 220.0 / 255.0, 0.8]), "no visible lower layer: blue stays transparent: {blue:?}");
    assert!(near(&pixel(&shown, 5, 10), &[0.2, 0.4, 0.6, 1.0]), "selected area stays opaque");
}

#[test]
fn onion_nested_active_keeps_previous_hiding() {
    let mut doc = Document::with_background("d", Size::new(40, 20), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let background = doc.layers[0].id;
    let active = painted("Active", doc.pixel_format(), |_| [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
    let active_id = active.id;
    doc.layers.push(Layer::group("Group", vec![active]));
    let mut sel = Surface::new(PixelFormat::GRAY8);
    sel.fill_rect(Rect::new(0, 0, 20, 20), &[1.0]);
    doc.selection = Some(sel);
    let shown = preview_proxy(doc, Some(active_id), &json!({"radius": 0}), &onion_recipe(50.0), 1, None).expect("a preview");
    assert!(shown.layer(background).is_some_and(|l| !l.visible), "nested active layer keeps the previous hiding");
    let outside = pixel(&shown, 35, 10);
    assert!(
        near(&outside, &[128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 0.5]),
        "unselected nested area is not faded into the hidden lower layer: {outside:?}"
    );
}
