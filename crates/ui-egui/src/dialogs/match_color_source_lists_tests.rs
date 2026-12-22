//! #25773: Match Color's Source list offers only RGB documents (8, 16 and 32-bit) in tab order, the target included;
//! its Layer list is Merged, a separator, then the source's layers top to bottom, hidden ones included; and choosing a
//! source shows that document's active layer.
//!
//! The documents, opened in this order: "rgb8" (RGB 8 bit), "cmyk" (CMYK), "rgb16" (RGB 16 bit), "lab" (Lab),
//! "gray" (Grayscale), "indexed" (Indexed), "rgb32" (RGB 32 bit) and "target" (RGB 8 bit, active). "rgb16" holds a
//! hidden layer "warm" above its Background, and its Background is its active layer.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{HostedParamDialog, Param, ParamKind};
use photocraft_doc::{Color, ColorMode, Document, Layer, LayerId, SampleType, Size};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const MATCH_COLOR: &str = "image.adjustments.matchColor";

/// The app with the documents above; returns the "rgb16" Background and "warm" layer ids.
fn app() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let doc = |name: &str, mode, depth| Document::with_background(name, Size::new(8, 8), mode, depth, Color::WHITE);
    let mut session = photocraft_engine::Session::new();
    session.add_document(doc("rgb8", ColorMode::Rgb, SampleType::U8), None);
    session.add_document(doc("cmyk", ColorMode::Cmyk, SampleType::U8), None);
    let mut rgb16 = doc("rgb16", ColorMode::Rgb, SampleType::U16);
    let background = rgb16.layers[0].id;
    let mut warm = Layer::raster("warm", rgb16.pixel_format());
    warm.visible = false;
    let warm_id = warm.id;
    rgb16.layers.push(warm);
    session.add_document(rgb16, None);
    session.select_layer(background).unwrap();
    session.add_document(doc("lab", ColorMode::Lab, SampleType::U8), None);
    session.add_document(doc("gray", ColorMode::Grayscale, SampleType::U8), None);
    session.add_document(doc("indexed", ColorMode::Indexed, SampleType::U8), None);
    session.add_document(doc("rgb32", ColorMode::Rgb, SampleType::F32), None);
    session.add_document(doc("target", ColorMode::Rgb, SampleType::U8), None);
    (PhotocraftApp::new(session, Default::default()), background, warm_id)
}

/// The Source row's `(id, label)` options, as the dialog builds them.
fn source_options(app: &mut PhotocraftApp) -> Vec<(String, String)> {
    let mut params: Vec<Param> = Vec::new();
    crate::filter_dialog::rows::custom_rows(app, MATCH_COLOR, &mut params);
    let row = params.into_iter().find(|p| p.key == "source").expect("Match Color has a Source row");
    match row.kind {
        ParamKind::Choice { options, .. } => options.into_iter().map(|(id, label)| (id, label.as_str().to_owned())).collect(),
        other => panic!("Source is a choice, not {other:?}"),
    }
}

fn index_of(app: &PhotocraftApp, name: &str) -> usize {
    app.session.documents().iter().position(|st| st.doc.name == name).unwrap()
}

fn field(app: &PhotocraftApp, id: DialogId, key: &str) -> Value {
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    serde_json::to_value(&fields).unwrap().get(key).cloned().unwrap_or(Value::Null)
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
}

#[test]
fn source_lists_only_rgb_documents_in_tab_order_with_the_target() {
    let (mut app, _, _) = app();
    let labels: Vec<String> = source_options(&mut app).into_iter().map(|(_, label)| label).collect();
    assert_eq!(labels, ["None", "rgb8", "rgb16", "rgb32", "target"]);
}

#[test]
fn each_listed_source_still_names_its_own_document() {
    let (mut app, _, _) = app();
    for (id, label) in source_options(&mut app).into_iter().skip(1) {
        let index: usize = id.parse().unwrap();
        assert_eq!(app.session.documents()[index].doc.name, label, "option {id} names the document at that index");
    }
}

#[test]
fn layer_list_is_merged_a_separator_then_the_layers_top_to_bottom() {
    let layers = [(7, "warm".to_owned()), (3, "Background".to_owned())];
    let entries = crate::filter_dialog::rows::source_layer_entries(&layers);
    assert_eq!(entries.len(), 4);
    assert_eq!(entries[0].value(), Some(&-1));
    assert_eq!(entries[0].label().as_str(), "Merged");
    assert!(entries[1].is_separator(), "a separator follows Merged");
    assert_eq!(entries[2].value(), Some(&7));
    assert_eq!(entries[2].label().as_str(), "warm");
    assert_eq!(entries[3].value(), Some(&3));
    let empty = crate::filter_dialog::rows::source_layer_entries(&[]);
    assert_eq!(empty.len(), 2, "Merged and the separator with no source layers");
}

#[test]
fn hidden_layers_are_listed_for_the_source() {
    let (mut app, background, warm) = app();
    let id = crate::filter_dialog::open(&mut app, MATCH_COLOR).unwrap();
    let rgb16 = index_of(&app, "rgb16");
    let listed = field(&app, id, "__sourceLayers")[rgb16].clone();
    let ids: Vec<u64> = listed.as_array().unwrap().iter().map(|l| l["id"].as_u64().unwrap()).collect();
    assert_eq!(ids, [warm.0, background.0], "the hidden layer is listed, top to bottom");
}

#[test]
fn choosing_a_source_shows_its_active_layer() {
    let (mut app, background, _) = app();
    let id = crate::filter_dialog::open(&mut app, MATCH_COLOR).unwrap();
    assert!(field(&app, id, "sourceLayer").is_null(), "None starts on Merged");
    let rgb16 = index_of(&app, "rgb16").to_string();
    set(&mut app, id, "source", json!(rgb16));
    assert_eq!(field(&app, id, "sourceLayer"), json!(background.0), "Background, below the hidden layer, is active");
    set(&mut app, id, "source", json!("-1"));
    assert!(field(&app, id, "sourceLayer").is_null(), "None goes back to Merged");
    // The target's active layer is its Background.
    let target = index_of(&app, "target");
    let active = app.session.documents()[target].active_layer.unwrap();
    set(&mut app, id, "source", json!(target.to_string()));
    assert_eq!(field(&app, id, "sourceLayer"), json!(active.0));
}

#[test]
fn a_layer_set_after_the_source_is_kept() {
    let (mut app, _, warm) = app();
    let id = crate::filter_dialog::open(&mut app, MATCH_COLOR).unwrap();
    let rgb16 = index_of(&app, "rgb16").to_string();
    set(&mut app, id, "source", json!(rgb16));
    set(&mut app, id, "sourceLayer", json!(warm.0));
    assert_eq!(field(&app, id, "sourceLayer"), json!(warm.0));
}

/// CodeRabbit: the dialog OK runs, not only the row built alone, lists the RGB documents: a CMYK or Lab document is no
/// choice for Source.
#[test]
fn the_open_dialog_refuses_a_document_that_is_not_rgb_as_the_source() {
    let (mut app, _, _) = app();
    let id = crate::filter_dialog::open(&mut app, MATCH_COLOR).unwrap();
    let ctx = app.ctx().clone();
    for name in ["cmyk", "lab", "gray", "indexed"] {
        let index = index_of(&app, name).to_string();
        assert!(app.framework.dialogs.set_json_field(&ctx, id, "source", json!(index)).is_err(), "{name} is no Source");
    }
    let rgb16 = index_of(&app, "rgb16").to_string();
    set(&mut app, id, "source", json!(rgb16));
    assert_eq!(field(&app, id, "source"), json!(rgb16));
}

/// autocraft-bot: a source whose active layer renders fully transparent (a group here) starts on Merged, not on a layer
/// the engine refuses ("the source has no opaque pixels"); a plain pixel layer still starts on itself.
#[test]
fn a_source_whose_active_layer_cannot_be_sampled_starts_on_merged() {
    let doc = |name: &str| Document::with_background(name, Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut session = photocraft_engine::Session::new();
    let mut folder_doc = doc("folder");
    let folder = Layer::group("folder", vec![]);
    let folder_id = folder.id;
    folder_doc.layers.push(folder);
    session.add_document(folder_doc, None);
    session.select_layer(folder_id).unwrap();
    session.add_document(doc("plain"), None);
    session.add_document(doc("target"), None);
    let mut app = PhotocraftApp::new(session, Default::default());
    let id = crate::filter_dialog::open(&mut app, MATCH_COLOR).unwrap();
    let folder = index_of(&app, "folder").to_string();
    set(&mut app, id, "source", json!(folder));
    assert!(field(&app, id, "sourceLayer").is_null(), "a group as the active layer leaves Layer on Merged");
    let plain = index_of(&app, "plain");
    let active = app.session.documents()[plain].active_layer.unwrap();
    set(&mut app, id, "source", json!(plain.to_string()));
    assert_eq!(field(&app, id, "sourceLayer"), json!(active.0), "a pixel layer still starts on itself");
}

/// CodeRabbit: an empty pixel layer renders fully transparent, so a source whose active layer is one (shown, or hidden
/// but eligible) starts on Merged, over an opaque Background.
#[test]
fn a_source_whose_active_layer_is_empty_starts_on_merged() {
    let mut session = photocraft_engine::Session::new();
    for (name, visible) in [("empty shown", true), ("empty hidden", false)] {
        let mut doc = Document::with_background(name, Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let mut empty = Layer::raster("empty", doc.pixel_format());
        empty.visible = visible;
        let empty_id = empty.id;
        doc.layers.push(empty);
        session.add_document(doc, None);
        session.select_layer(empty_id).unwrap();
    }
    session.add_document(Document::with_background("target", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
    let mut app = PhotocraftApp::new(session, Default::default());
    let id = crate::filter_dialog::open(&mut app, MATCH_COLOR).unwrap();
    for name in ["empty shown", "empty hidden"] {
        let index = index_of(&app, name).to_string();
        set(&mut app, id, "source", json!(index));
        assert!(field(&app, id, "sourceLayer").is_null(), "{name}: an empty pixel layer leaves Layer on Merged");
    }
}

/// CodeRabbit: a layer with pixels only off the canvas, or at no opacity, renders fully transparent in the sample too.
#[test]
fn a_source_whose_active_layer_cannot_show_a_pixel_starts_on_merged() {
    let mut session = photocraft_engine::Session::new();
    for name in ["off canvas", "no opacity", "no fill", "no fill with an effect", "no fill with effects off", "a fill at no opacity", "a fill", "plain"] {
        let mut doc = Document::with_background(name, Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let mut layer = if name.starts_with("a fill") {
            Layer::new("solid", photocraft_doc::LayerContent::Fill(photocraft_doc::Fill::Solid(Color::rgb(1.0, 0.0, 0.0))))
        } else {
            let mut layer = Layer::raster("paint", doc.pixel_format());
            let area = if name == "off canvas" { photocraft_geom::Rect::new(100, 100, 104, 104) } else { photocraft_geom::Rect::new(0, 0, 4, 4) };
            layer.surface_mut().unwrap().fill_rect(area, &[1.0, 0.0, 0.0, 1.0]);
            layer
        };
        if name == "no opacity" || name == "a fill at no opacity" {
            layer.opacity = 0.0;
        }
        if name.starts_with("no fill") {
            layer.fill_opacity = 0.0;
        }
        if name == "no fill with an effect" || name == "no fill with effects off" {
            let overlay = photocraft_doc::Effect::ColorOverlay {
                common: photocraft_doc::FxCommon::new(photocraft_doc::BlendMode::Normal, 1.0),
                color: Color::rgb(0.0, 0.0, 1.0),
            };
            layer.effects.items.push(overlay);
            // The layer's effects switch is off: nothing draws, so nothing can be sampled.
            layer.effects.enabled = name == "no fill with an effect";
        }
        let layer_id = layer.id;
        doc.layers.push(layer);
        session.add_document(doc, None);
        session.select_layer(layer_id).unwrap();
    }
    session.add_document(Document::with_background("target", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
    let mut app = PhotocraftApp::new(session, Default::default());
    let id = crate::filter_dialog::open(&mut app, MATCH_COLOR).unwrap();
    for name in ["off canvas", "no opacity", "no fill", "no fill with effects off", "a fill at no opacity"] {
        let index = index_of(&app, name).to_string();
        set(&mut app, id, "source", json!(index));
        assert!(field(&app, id, "sourceLayer").is_null(), "{name}: the layer cannot be sampled, so Layer stays on Merged");
    }
    for name in ["no fill with an effect", "a fill", "plain"] {
        let index = index_of(&app, name).to_string();
        set(&mut app, id, "source", json!(index));
        assert!(!field(&app, id, "sourceLayer").is_null(), "{name}: the layer can be sampled, so it is still the start layer");
    }
}

/// CodeRabbit: a fill or shape layer at no Fill renders transparent in the sample, like a raster one; only an effect, or a
/// shape's vector stroke (which the compositor keeps at zero Fill), still draws. A stroke painted with a clear colour,
/// or with a pattern the document does not hold, draws nothing, so it does not count (CodeRabbit's reviews on #26615).
#[test]
fn a_source_whose_active_non_raster_layer_has_no_fill_starts_on_merged() {
    use photocraft_doc::{Fill, LayerContent, Path, ShapeLayer, ShapeStroke, Subpath};
    let shape = |stroke: Option<ShapeStroke>| {
        let path = Path::new(vec![Subpath::polygon(&[(1.0, 1.0), (6.0, 1.0), (6.0, 6.0), (1.0, 6.0)])]);
        LayerContent::Shape(ShapeLayer { path, fill: Some(Fill::Solid(Color::rgb(1.0, 0.0, 0.0))), stroke, ..ShapeLayer::default() })
    };
    let stroke = || Some(ShapeStroke { width: 2.0, ..ShapeStroke::default() });
    let mut session = photocraft_engine::Session::new();
    let names = [
        "fill no fill",
        "fill half fill",
        "shape no fill",
        "shape stroked no fill",
        "shape stroke at no width",
        "shape stroke in a clear paint",
        "shape stroke in a missing pattern",
        "shape stroke in a pattern",
        "shape no fill with an effect",
    ];
    for name in names {
        let mut doc = Document::with_background(name, Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let content = match name {
            n if n.starts_with("fill") => LayerContent::Fill(Fill::Solid(Color::rgb(1.0, 0.0, 0.0))),
            "shape stroked no fill" => shape(stroke()),
            "shape stroke at no width" => shape(Some(ShapeStroke { width: 0.0, ..ShapeStroke::default() })),
            "shape stroke in a missing pattern" | "shape stroke in a pattern" => {
                let tile = photocraft_doc::Pattern::new("Dots", photocraft_doc::Surface::new(doc.pixel_format()), 4, 4);
                let paint = Fill::Pattern { name: tile.name.clone(), scale: 1.0, id: tile.id.clone(), angle: 0.0, link: true, phase: (0.0, 0.0) };
                if name == "shape stroke in a pattern" {
                    doc.patterns.push(tile);
                }
                shape(Some(ShapeStroke { width: 2.0, paint, ..ShapeStroke::default() }))
            }
            "shape stroke in a clear paint" => {
                let mut clear = Color::rgb(0.0, 0.0, 1.0);
                clear.alpha = 0.0;
                shape(Some(ShapeStroke { width: 2.0, paint: Fill::Solid(clear), ..ShapeStroke::default() }))
            }
            _ => shape(None),
        };
        let mut layer = Layer::new("content", content);
        layer.fill_opacity = if name == "fill half fill" { 0.5 } else { 0.0 };
        if name == "shape no fill with an effect" {
            let overlay = photocraft_doc::Effect::ColorOverlay {
                common: photocraft_doc::FxCommon::new(photocraft_doc::BlendMode::Normal, 1.0),
                color: Color::rgb(0.0, 0.0, 1.0),
            };
            layer.effects.items.push(overlay);
        }
        let layer_id = layer.id;
        doc.layers.push(layer);
        session.add_document(doc, None);
        session.select_layer(layer_id).unwrap();
    }
    session.add_document(Document::with_background("target", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
    let mut app = PhotocraftApp::new(session, Default::default());
    let id = crate::filter_dialog::open(&mut app, MATCH_COLOR).unwrap();
    for name in ["fill no fill", "shape no fill", "shape stroke at no width", "shape stroke in a clear paint", "shape stroke in a missing pattern"] {
        let index = index_of(&app, name).to_string();
        set(&mut app, id, "source", json!(index));
        assert!(field(&app, id, "sourceLayer").is_null(), "{name}: nothing draws, so Layer stays on Merged");
    }
    for name in ["fill half fill", "shape stroked no fill", "shape stroke in a pattern", "shape no fill with an effect"] {
        let index = index_of(&app, name).to_string();
        set(&mut app, id, "source", json!(index));
        assert!(!field(&app, id, "sourceLayer").is_null(), "{name}: something draws, so it is still the start layer");
    }
}

/// CodeRabbit: a pixel read that failed and then recovered rebuilds the start layers, which the failed read had
/// cached as empty.
#[test]
fn the_start_layers_are_rebuilt_after_a_scratch_read_recovers() {
    let mut session = photocraft_engine::Session::new();
    let mut doc = Document::with_background("source", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let layer = Layer::raster("paint", doc.pixel_format());
    let layer_id = layer.id;
    doc.layers.push(layer);
    session.add_document(doc, None);
    session.select_layer(layer_id).unwrap();
    let mut fields = serde_json::Map::new();
    fields.insert("__command".into(), json!(MATCH_COLOR));
    crate::filter_dialog::refresh_match_color_sources(&session, &mut fields);
    assert_eq!(fields["__sourceActive"], json!([null]), "an empty layer is not sampled");
    // The layer's pixels turn up without a revision (a tile that read as empty reads again).
    let st = session.active_mut().unwrap();
    std::sync::Arc::make_mut(st.doc_mut())
        .layer_mut(layer_id)
        .unwrap()
        .surface_mut()
        .unwrap()
        .fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[1.0, 0.0, 0.0, 1.0]);
    crate::filter_dialog::refresh_match_color_sources(&session, &mut fields);
    assert_eq!(fields["__sourceActive"], json!([null]), "nothing changed, so the list is kept");
    crate::scratch_reads::tests::simulate_read_error_transition();
    crate::filter_dialog::refresh_match_color_sources(&session, &mut fields);
    assert_eq!(fields["__sourceActive"], json!([layer_id.0]), "the recovered read rebuilds the list");
}
