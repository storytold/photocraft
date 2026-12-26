//! #16766, #21742: the Stroke page's Fill Type lists Color, Gradient and Pattern on every stroke, new or loaded, and each type
//! shows the reference application's rows: Style with Shape Burst, Align with Layer (on), Dither (off) and Method
//! (Classic) for a gradient; the pattern picker, Scale and Link with Layer for a pattern.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::PixelFormat;
use photocraft_doc::effects::{FxPaint, GradientStyle};
use photocraft_doc::{Effect, LayerContent};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use super::open;
use super::tests::{DialogId, EffectId, EffectKind, LayerStylePage, StyleValue, app_with_layer, draft, edit, first_of, harness, layer_effects, ok, param};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// An app on a 160 x 160 document whose active layer holds an orange rectangle at x 40..120, y 30..90.
fn app_with_rect() -> Box<PhotocraftApp> {
    let mut app = app_with_layer(160);
    let mut shape = Surface::new(PixelFormat::RGBA8);
    shape.fill_rect(Rect::new(40, 30, 120, 90), &[1.0, 0.5, 0.0, 1.0]);
    app.session
        .edit("Shape", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().content = LayerContent::Raster(shape);
            Ok(())
        })
        .unwrap();
    app
}

/// The harness over the dialog opened on a new 12 px outside stroke of the [`app_with_rect`] layer, with the stroke's id.
fn new_stroke() -> (H, DialogId, EffectId) {
    let mut app = app_with_rect();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |d| {
        d.set_param(stroke, "size", StyleValue::Number(12.0));
        d.set_param(stroke, "position", StyleValue::Text("outside".into()));
    });
    (harness(app), id, stroke)
}

/// Opens the page's select labelled `field`: its options, top to bottom.
fn open_select(h: &mut H, field: &str) -> Vec<String> {
    h.get_by_role_and_label(Role::ComboBox, field).click();
    h.run_steps(3);
    let mut options: Vec<(f32, String)> =
        h.query_all_by_role(Role::ListBoxOption).map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default())).collect();
    options.sort_by(|a, b| a.0.total_cmp(&b.0));
    options.into_iter().map(|(_, label)| label).collect()
}

/// Picks `option` in the open select.
fn choose(h: &mut H, option: &str) {
    h.get_by_role_and_label(Role::ListBoxOption, option).click();
    h.run_steps(4);
}

fn checked(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::CheckBox, label).accesskit_node().toggled() == Some(Toggled::True)
}

fn text(h: &H, id: DialogId, stroke: EffectId, key: &str) -> Option<String> {
    match param(&draft(h.state(), id).style, stroke, key) {
        Some(StyleValue::Text(t)) => Some(t),
        _ => None,
    }
}

/// The 8-bit levels of the flattened document at (`x`, `y`).
fn levels(app: &PhotocraftApp, x: i32, y: i32) -> [i32; 3] {
    let px = photocraft_compose::flatten(&app.session.active().unwrap().doc).get(x, y);
    [0, 1, 2].map(|c| (px[c] * 255.0).round() as i32)
}

/// Done when: the stroke's gradient Style menu includes Shape Burst and the gradient then runs across the stroke's
/// width from the layer's edge; Align with Layer starts on, Dither off and Method on Classic, and each reaches the
/// stroke.
#[test]
fn gradient_fill_type_offers_shape_burst_align_dither_and_method() {
    let (mut h, id, stroke) = new_stroke();
    assert!(h.query_by_role_and_label(Role::ComboBox, "Style").is_none(), "a Color stroke shows no gradient rows");
    assert_eq!(open_select(&mut h, "Fill Type"), ["Color", "Gradient", "Pattern"]);
    choose(&mut h, "Gradient");
    assert!(h.query_by_role_and_label(Role::ComboBox, "Method").is_some(), "the gradient rows show");
    assert!(checked(&h, "Align with Layer"), "Align with Layer starts on");
    assert!(!checked(&h, "Dither"), "Dither starts off");
    assert_eq!(text(&h, id, stroke, "method").as_deref(), Some("classic"), "Method starts on Classic");

    let styles = open_select(&mut h, "Style");
    assert!(styles.iter().any(|s| s == "Shape Burst"), "{styles:?}");
    choose(&mut h, "Shape Burst");
    assert_eq!(text(&h, id, stroke, "style").as_deref(), Some("shapeburst"));
    h.get_by_role_and_label(Role::CheckBox, "Dither").click();
    h.run_steps(3);
    assert!(checked(&h, "Dither"));

    ok(h.state_mut(), id);
    let effects = layer_effects(&h.state().session);
    let [Effect::Stroke(st)] = effects.as_slice() else { panic!("one stroke: {effects:?}") };
    let FxPaint::Gradient(g) = &st.paint else { panic!("a gradient stroke: {:?}", st.paint) };
    assert_eq!(g.style, GradientStyle::ShapeBurst);
    assert!(g.align, "Align with Layer");
    assert!(st.fill.dither, "Dither");
    assert_eq!(st.fill.interpolation.as_ref().map(|s| s.method.as_str()), Some("classic"), "Method");

    // Shape Burst follows the distance from the layer's edge: 4 px out the top and the left edges are one colour,
    // 4 px and 10 px out are far apart. (The rectangle spans x 40..120, y 30..90; the stroke reaches 12 px out.)
    let app = h.state();
    let (top_4, left_4, top_10) = (levels(app, 80, 26), levels(app, 36, 60), levels(app, 80, 20));
    assert!(top_4.iter().zip(&left_4).all(|(a, b)| (a - b).abs() <= 3), "same distance, same colour: {top_4:?} against {left_4:?}");
    assert!(top_4.iter().zip(&top_10).any(|(a, b)| (a - b).abs() > 20), "the gradient runs across the width: {top_4:?} against {top_10:?}");
}

/// Done when: Fill Type lists Pattern on a stroke that never had one, with the pattern picker, Scale and Link with
/// Layer, and the pattern stroke renders.
#[test]
fn pattern_fill_type_has_a_picker_scale_and_link_on_a_new_stroke() {
    let (mut h, id, stroke) = new_stroke();
    open_select(&mut h, "Fill Type");
    choose(&mut h, "Pattern");
    assert!(h.query_all_by_label("Pattern").next().is_some(), "the pattern picker shows");
    assert!(h.query_all_by_label("Scale").next().is_some(), "the pattern's Scale shows");
    assert!(checked(&h, "Link with Layer"), "Link with Layer starts on");
    assert!(h.query_by_role_and_label(Role::CheckBox, "Dither").is_none(), "no gradient rows");
    h.get_by_role_and_label(Role::CheckBox, "Link with Layer").click();
    h.run_steps(3);
    assert_eq!(param(&draft(h.state(), id).style, stroke, "link"), Some(StyleValue::Bool(false)));

    ok(h.state_mut(), id);
    let effects = layer_effects(&h.state().session);
    let [Effect::Stroke(st)] = effects.as_slice() else { panic!("one stroke: {effects:?}") };
    let FxPaint::Pattern { id: pattern, scale, .. } = &st.paint else { panic!("a pattern stroke: {:?}", st.paint) };
    assert!(!pattern.is_empty(), "the shown pattern is the stroke's");
    assert_eq!(*scale, 1.0, "Scale starts at 100 %");
    assert!(!st.fill.link, "Link with Layer");
    let app = h.state();
    assert!(app.session.active().unwrap().doc.patterns.iter().any(|p| &p.id == pattern), "the pattern goes into the document");
    // The band spans y 18..30 above the rectangle; a pattern's light cells may match the white backdrop, its dark ones not.
    let backdrop = levels(app, 80, 5);
    assert!((18..30).any(|y| levels(app, 80, y) != backdrop), "the stroke band is painted with the pattern, not the backdrop");
}

/// The rows follow the stroke the page shows: of two strokes, a colour one and a gradient one, each shows its own
/// type's rows, and switching the type back shows the values the stroke had.
#[test]
fn the_page_follows_the_shown_strokes_fill_type() {
    let mut app = app_with_rect();
    app.run("layer.layerStyle.stroke", json!({"size": 4, "color": "#00ff00"})).unwrap();
    app.run("layer.layerStyle.stroke", json!({"size": 8, "fillType": "gradient", "style": "diamond", "add": true})).unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let strokes: Vec<EffectId> = draft(&app, id).style.instances(EffectKind::Stroke).collect();
    let fill = |app: &PhotocraftApp, stroke: EffectId| match param(&draft(app, id).style, stroke, "fillType") {
        Some(StyleValue::Text(t)) => t,
        other => panic!("no Fill Type: {other:?}"),
    };
    let gradient = *strokes.iter().find(|s| fill(&app, **s) == "gradient").expect("the gradient stroke");
    let color = *strokes.iter().find(|s| fill(&app, **s) == "color").expect("the colour stroke");
    let mut h = harness(app);

    edit(h.state_mut(), id, |d| d.page = LayerStylePage::Effect(color));
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::ComboBox, "Style").is_none(), "the colour stroke shows its colour");
    edit(h.state_mut(), id, |d| d.page = LayerStylePage::Effect(gradient));
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::ComboBox, "Style").is_some(), "the gradient stroke shows its gradient rows");

    open_select(&mut h, "Fill Type");
    choose(&mut h, "Color");
    assert!(h.query_by_role_and_label(Role::ComboBox, "Style").is_none());
    open_select(&mut h, "Fill Type");
    choose(&mut h, "Gradient");
    assert_eq!(text(&h, id, gradient, "style").as_deref(), Some("diamond"), "the gradient's values stay while the type changes");
    ok(h.state_mut(), id);
    let styles: Vec<Option<GradientStyle>> = layer_effects(&h.state().session)
        .iter()
        .map(|e| match e {
            Effect::Stroke(st) => match &st.paint {
                FxPaint::Gradient(g) => Some(g.style),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert!(styles.contains(&Some(GradientStyle::Diamond)) && styles.contains(&None), "{styles:?}");
}

/// A loaded gradient stroke whose imported curve holds more stops than a command takes, switched to Color: the
/// gradient's values stay out of the command, so the switch applies instead of the whole OK being refused (#24408
/// review).
#[test]
fn a_many_stop_gradient_stroke_switched_to_color_applies() {
    use photocraft_color::Color;
    use photocraft_engine::layer_style::MAX_STOPS;

    let mut app = app_with_rect();
    app.run("layer.layerStyle.stroke", json!({"size": 4, "fillType": "gradient"})).unwrap();
    // A curve as a PSD loads it: more stops than `layer.layerStyle` takes, and no recorded method.
    let n = MAX_STOPS + 1;
    let at = |i: usize| i as f32 / (n - 1) as f32;
    let state = app.session.active_mut().unwrap();
    let active_layer = state.active_layer.unwrap();
    let fx = &mut std::sync::Arc::make_mut(state.doc_mut()).layer_mut(active_layer).unwrap().effects.items[0];
    let Effect::Stroke(st) = fx else { panic!("a stroke") };
    let FxPaint::Gradient(g) = &mut st.paint else { panic!("a gradient stroke") };
    g.stops = (0..n).map(|i| (at(i), Color::rgb(at(i), 0.0, 1.0 - at(i)))).collect();
    st.fill.interpolation = None;

    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |d| d.set_param(stroke, "fillType", StyleValue::Text("color".into())));
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let effects = layer_effects(&app.session);
    let [Effect::Stroke(st)] = effects.as_slice() else { panic!("one stroke: {effects:?}") };
    assert!(matches!(st.paint, FxPaint::Color(_)), "the stroke is a Color stroke now: {:?}", st.paint);
}

/// A stroke default saved before Fill Type existed names its gradient by `stops` alone: a new stroke still starts as
/// that gradient, not as the factory Color (#24408 review).
#[test]
fn a_saved_gradient_default_without_a_fill_type_starts_a_gradient_stroke() {
    let mut app = app_with_rect();
    let saved = json!({"size": 6, "position": "outside", "stops": [[0, "#ff0000"], [1, "#0000ff"]]});
    app.run("layer.layerStyle.makeDefault", json!({"kind": "stroke", "params": saved})).unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    assert_eq!(param(&draft(&app, id).style, stroke, "fillType"), Some(StyleValue::Text("gradient".into())), "the saved gradient shows");
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let effects = layer_effects(&app.session);
    let [Effect::Stroke(st)] = effects.as_slice() else { panic!("one stroke: {effects:?}") };
    let FxPaint::Gradient(g) = &st.paint else { panic!("a gradient stroke: {:?}", st.paint) };
    let (first, last) = (g.stops.first().expect("stops").1.to_rgba8(), g.stops.last().expect("stops").1.to_rgba8());
    assert_eq!([first[0], first[1], first[2]], [255u8, 0, 0], "the saved stops start red");
    assert_eq!([last[0], last[1], last[2]], [0u8, 0, 255], "and end blue");
}

/// An [`app_with_rect`] whose layer holds a loaded 12 px outside pattern stroke of a 20 px quadrant tile, with Link with
/// Layer `link` and phase `phase`.
fn app_with_pattern_stroke(link: bool, phase: (f32, f32)) -> Box<PhotocraftApp> {
    let mut app = app_with_rect();
    let mut tile = Surface::new(PixelFormat::RGBA8);
    tile.fill_rect(Rect::new(0, 0, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
    tile.fill_rect(Rect::new(10, 0, 20, 10), &[0.0, 1.0, 0.0, 1.0]);
    tile.fill_rect(Rect::new(0, 10, 10, 20), &[0.0, 0.0, 1.0, 1.0]);
    tile.fill_rect(Rect::new(10, 10, 20, 20), &[0.0, 0.0, 0.0, 1.0]);
    let pattern = photocraft_doc::pattern::Pattern::new("Test Quadrant", tile, 20, 20);
    app.session
        .edit("Stroke", |doc, active| {
            doc.patterns.push(pattern.clone());
            doc.layer_mut(active.unwrap()).unwrap().effects.items = vec![Effect::Stroke(photocraft_doc::StrokeFx {
                common: photocraft_doc::FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
                size: 12.0,
                position: photocraft_doc::StrokePosition::Outside,
                paint: FxPaint::Pattern { name: pattern.name.clone(), id: pattern.id.clone(), scale: 1.0 },
                overprint: false,
                fill: photocraft_doc::StrokeFill { link, phase, ..photocraft_doc::StrokeFill::default() },
            })];
            Ok(())
        })
        .unwrap();
    app.session.patterns.items.push(pattern);
    app
}

/// The layer's one stroke.
fn the_stroke(app: &PhotocraftApp) -> photocraft_doc::StrokeFx {
    let effects = layer_effects(&app.session);
    let [Effect::Stroke(st)] = effects.as_slice() else { panic!("one stroke: {effects:?}") };
    st.clone()
}

/// The point a linked pattern's phase is measured from on the active layer.
fn anchor(app: &PhotocraftApp) -> (f32, f32) {
    let st = app.session.active().unwrap();
    let (x, y) = super::pattern_anchor(&st.doc, st.active_layer.unwrap()).expect("the layer's anchor");
    (x as f32, y as f32)
}

/// As a Pattern Overlay's (#14963): unticking Link with Layer on a loaded pattern stroke moves its phase into canvas
/// space, so neither the preview nor OK moves the pattern.
#[test]
fn unticking_link_with_layer_keeps_a_loaded_pattern_stroke_in_place() {
    let mut app = app_with_pattern_stroke(true, (5.0, 3.0));
    app.run("layer.translate", json!({"dx": 7, "dy": 4})).unwrap();
    let pixels = |doc: &photocraft_doc::Document| {
        photocraft_compose::composite_to_surface(doc, doc.bounds(), PixelFormat::RGBA8, None).try_read_region(doc.bounds()).unwrap()
    };
    let before = pixels(&app.session.active().unwrap().doc);

    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |d| d.set_param(stroke, "link", StyleValue::Bool(false)));
    let preview = super::preview_document(&app).expect("the dialog previews").0;
    assert!(pixels(&preview) == before, "the preview must not move the pattern");
    ok(&mut app, id);

    let effects = layer_effects(&app.session);
    let [Effect::Stroke(st)] = effects.as_slice() else { panic!("one stroke: {effects:?}") };
    assert!(!st.fill.link, "the stroke is unlinked");
    assert!(pixels(&app.session.active().unwrap().doc) == before, "unticking Link with Layer must leave every pixel unchanged");
}

/// A stroke default that names the Gradient Fill Type with only From and To ends shows those ends as its stops, not
/// the factory black to white.
#[test]
fn a_saved_gradient_default_with_from_and_to_shows_its_ends() {
    let mut app = app_with_rect();
    let saved = json!({"size": 6, "position": "outside", "fillType": "gradient", "from": "#ff0000", "to": "#0000ff"});
    app.run("layer.layerStyle.makeDefault", json!({"kind": "stroke", "params": saved})).unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    let shown = draft(&app, id).style.effect(stroke).map(|e| super::style_params_json(&e.params)).expect("the stroke's params");
    let stops = shown["stops"].as_array().expect("the page's stops");
    let end = |i: usize| stops.get(i).and_then(|s| s.get(1)).and_then(serde_json::Value::as_str).map(str::to_ascii_lowercase);
    assert_eq!(end(0).as_deref(), Some("#ff0000"), "the page's gradient starts at the saved From: {stops:?}");
    assert_eq!(end(stops.len() - 1).as_deref(), Some("#0000ff"), "and ends at the saved To: {stops:?}");
}

/// Reset to Default on a loaded linked pattern stroke whose saved default unlinks it at a phase: the phase is the
/// default's own, already in canvas space, not shifted again by the layer's anchor (#24408 review).
#[test]
fn reset_to_an_unlinked_default_keeps_the_defaults_phase() {
    let mut app = app_with_pattern_stroke(true, (5.0, 3.0));
    let saved = json!({"fillType": "pattern", "link": false, "phaseX": 100, "phaseY": 200});
    app.run("layer.layerStyle.makeDefault", json!({"kind": "stroke", "params": saved})).unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    super::reset_to_default(&mut app, id, stroke);
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let st = the_stroke(&app);
    assert!(!st.fill.link, "the default unlinks the stroke");
    assert_eq!(st.fill.phase, (100.0, 200.0), "the default's phase as it was saved");
}

/// As [`reset_to_an_unlinked_default_keeps_the_defaults_phase`] with a default that gives one axis: that axis stays
/// as saved, the other keeps the pattern where it was by moving into canvas space.
#[test]
fn reset_to_a_default_with_one_phase_axis_converts_the_other() {
    let mut app = app_with_pattern_stroke(true, (5.0, 3.0));
    let saved = json!({"fillType": "pattern", "link": false, "phaseX": 100});
    app.run("layer.layerStyle.makeDefault", json!({"kind": "stroke", "params": saved})).unwrap();
    let anchor = anchor(&app);
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    super::reset_to_default(&mut app, id, stroke);
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let st = the_stroke(&app);
    assert!(!st.fill.link);
    assert_eq!(st.fill.phase.0, 100.0, "the saved axis stays");
    assert_eq!(st.fill.phase.1, 3.0 + anchor.1, "the other axis moves into canvas space");
}

/// A stroke default naming the Gradient Fill Type with stops and From/To ends: the page's stops take the ends, as the
/// command lays them over the stops, and no hidden From/To is left to override what the page shows (#24408 review).
#[test]
fn a_saved_gradient_default_with_stops_and_ends_shows_the_gradient_it_paints() {
    let mut app = app_with_rect();
    let saved = json!({"size": 6, "position": "outside", "fillType": "gradient", "method": "custom",
        "stops": [[1, "#ffffff"], [0, "#000000"]], "from": "#ff0000", "to": "#0000ff"});
    app.run("layer.layerStyle.makeDefault", json!({"kind": "stroke", "params": saved})).unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    let shown = draft(&app, id).style.effect(stroke).map(|e| super::style_params_json(&e.params)).expect("the stroke's params");
    assert!(shown.get("from").is_none() && shown.get("to").is_none(), "no hidden ends: {shown}");
    let stops = shown["stops"].as_array().expect("the page's stops");
    let end = |i: usize| stops.get(i).and_then(|s| s.get(1)).and_then(serde_json::Value::as_str).map(str::to_ascii_lowercase);
    assert_eq!(end(0).as_deref(), Some("#ff0000"), "the page's gradient starts at the saved From: {stops:?}");
    assert_eq!(end(stops.len() - 1).as_deref(), Some("#0000ff"), "and ends at the saved To: {stops:?}");
}

/// New Style from the dialog on a loaded pattern stroke with a phase: the saved style keeps the phase OK keeps
/// (#24408 review).
#[test]
fn new_style_keeps_a_loaded_pattern_strokes_phase() {
    use photocraft_engine::presets::PresetsExt;

    let mut app = app_with_pattern_stroke(true, (5.0, 3.0));
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    super::save_new_style(&mut app, id, layer);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let strokes: Vec<photocraft_doc::StrokeFx> = app
        .session
        .presets()
        .styles
        .iter()
        .flat_map(|g| g.items.iter())
        .filter_map(|style| match style.effects.as_slice() {
            [Effect::Stroke(st)] if matches!(st.paint, FxPaint::Pattern { .. }) => Some(st.clone()),
            _ => None,
        })
        .collect();
    let [st] = strokes.as_slice() else { panic!("one saved pattern stroke style: {strokes:?}") };
    assert!(st.fill.link);
    assert_eq!(st.fill.phase, (5.0, 3.0), "the style keeps the stroke's phase");
}

/// New Style from the dialog on a loaded gradient stroke whose gradient is moved off centre: the saved style keeps
/// the offset OK keeps, though no row shows it (#24408 review).
#[test]
fn new_style_keeps_a_loaded_gradient_strokes_offset() {
    use photocraft_engine::presets::PresetsExt;

    let mut app = app_with_rect();
    app.run("layer.layerStyle.stroke", json!({"size": 4, "fillType": "gradient"})).unwrap();
    let state = app.session.active_mut().unwrap();
    let active_layer = state.active_layer.unwrap();
    let fx = &mut std::sync::Arc::make_mut(state.doc_mut()).layer_mut(active_layer).unwrap().effects.items[0];
    let Effect::Stroke(st) = fx else { panic!("a stroke") };
    let FxPaint::Gradient(g) = &mut st.paint else { panic!("a gradient stroke") };
    g.offset = (0.25, -0.5);

    let layer = app.session.active().unwrap().active_layer.unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    super::save_new_style(&mut app, id, layer);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let offsets: Vec<(f32, f32)> = app
        .session
        .presets()
        .styles
        .iter()
        .flat_map(|g| g.items.iter())
        .filter_map(|style| match style.effects.as_slice() {
            [Effect::Stroke(st)] => match &st.paint {
                FxPaint::Gradient(g) => Some(g.offset),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(offsets, vec![(0.25, -0.5)], "the saved gradient stroke keeps the layer's offset");
}

/// A loaded gradient stroke moved off centre and switched to Color applies as a Color stroke: the gradient's offset
/// is not sent with another Fill Type.
#[test]
fn an_offset_gradient_stroke_switched_to_color_applies() {
    let mut app = app_with_rect();
    app.run("layer.layerStyle.stroke", json!({"size": 4, "fillType": "gradient"})).unwrap();
    let state = app.session.active_mut().unwrap();
    let active_layer = state.active_layer.unwrap();
    let fx = &mut std::sync::Arc::make_mut(state.doc_mut()).layer_mut(active_layer).unwrap().effects.items[0];
    let Effect::Stroke(st) = fx else { panic!("a stroke") };
    let FxPaint::Gradient(g) = &mut st.paint else { panic!("a gradient stroke") };
    g.offset = (0.25, -0.5);

    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |d| d.set_param(stroke, "fillType", StyleValue::Text("color".into())));
    let shown = draft(&app, id).style.effect(stroke).map(|e| super::style_params_json(&e.params)).expect("the stroke's params");
    let sent = super::stroke_fill::entry(super::fx_of(&draft(&app, id).style.effect(stroke).unwrap().params).as_ref(), shown);
    assert!(sent["params"].get("offset").is_none(), "no gradient offset goes with a Color Fill Type: {sent}");
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(matches!(the_stroke(&app).paint, FxPaint::Color(_)), "the stroke is a Color stroke now");
}

/// Reset to Default on a loaded Color stroke whose saved default predates Fill Type and names a gradient by its stops
/// alone: the stroke becomes that gradient, as a new stroke from the same default does (#24408 review).
#[test]
fn reset_to_a_legacy_gradient_default_makes_a_gradient_stroke() {
    let mut app = app_with_rect();
    app.run("layer.layerStyle.stroke", json!({"size": 4, "color": "#00ff00"})).unwrap();
    let saved = json!({"size": 6, "position": "outside", "stops": [[0, "#ff0000"], [1, "#0000ff"]]});
    app.run("layer.layerStyle.makeDefault", json!({"kind": "stroke", "params": saved})).unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    super::reset_to_default(&mut app, id, stroke);
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let FxPaint::Gradient(g) = &the_stroke(&app).paint else { panic!("a gradient stroke: {:?}", the_stroke(&app).paint) };
    let (first, last) = (g.stops.first().expect("stops").1.to_rgba8(), g.stops.last().expect("stops").1.to_rgba8());
    assert_eq!([first[0], first[1], first[2]], [255u8, 0, 0], "the saved stops start red");
    assert_eq!([last[0], last[1], last[2]], [0u8, 0, 255], "and end blue");
}

/// Make Default on a loaded pattern stroke with a phase: the stored default keeps the phase OK keeps, as Save New
/// Style does, so a new stroke from it puts the pattern where this one is (#24408 review).
#[test]
fn make_default_keeps_a_loaded_pattern_strokes_phase() {
    let mut app = app_with_pattern_stroke(true, (5.0, 3.0));
    open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let mut h = harness(app);
    h.get_by_role_and_label(Role::Button, "Make Default").click();
    h.run_steps(3);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    let stored = h.state_mut().run("layer.layerStyle.defaultFor", json!({"kind": "stroke"})).unwrap();
    assert_eq!(stored["params"]["fillType"].as_str(), Some("pattern"), "the stored default is the pattern stroke: {stored}");
    assert_eq!(
        (stored["params"]["phaseX"].as_f64(), stored["params"]["phaseY"].as_f64()),
        (Some(5.0), Some(3.0)),
        "the stored default keeps the stroke's phase: {stored}"
    );
}

/// Reset to Default on a loaded gradient stroke laid out its own way, with a saved default that names a gradient by
/// its stops alone: the Style, Angle, Scale, Align with Layer and offset the default leaves out go back to the
/// factory gradient's, as a new stroke from the same default gets them (#24408 review).
#[test]
fn reset_to_a_gradient_default_resets_the_rows_it_leaves_out() {
    let mut app = app_with_rect();
    app.run("layer.layerStyle.stroke", json!({"size": 4, "fillType": "gradient", "style": "radial", "angle": 30, "scale": 50, "align": false})).unwrap();
    let state = app.session.active_mut().unwrap();
    let active_layer = state.active_layer.unwrap();
    let fx = &mut std::sync::Arc::make_mut(state.doc_mut()).layer_mut(active_layer).unwrap().effects.items[0];
    let Effect::Stroke(st) = fx else { panic!("a stroke") };
    let FxPaint::Gradient(g) = &mut st.paint else { panic!("a gradient stroke") };
    g.offset = (0.25, -0.5);
    let factory = photocraft_doc::Gradient::default();
    assert!(g.style != factory.style && g.angle != factory.angle && g.scale != factory.scale && g.align != factory.align);

    let saved = json!({"size": 6, "stops": [[0, "#ff0000"], [1, "#0000ff"]]});
    app.run("layer.layerStyle.makeDefault", json!({"kind": "stroke", "params": saved})).unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    super::reset_to_default(&mut app, id, stroke);
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let FxPaint::Gradient(g) = &the_stroke(&app).paint else { panic!("a gradient stroke: {:?}", the_stroke(&app).paint) };
    assert_eq!(g.style, factory.style, "Style goes back to the factory's");
    assert_eq!(g.angle, factory.angle, "Angle goes back to the factory's");
    assert_eq!(g.scale, factory.scale, "Scale goes back to the factory's");
    assert_eq!(g.align, factory.align, "Align with Layer goes back to the factory's");
    assert_eq!(g.offset, factory.offset, "the offset goes back to the factory's");
    let first = g.stops.first().expect("stops").1.to_rgba8();
    assert_eq!([first[0], first[1], first[2]], [255u8, 0, 0], "the saved stops still apply");
}

/// Reset to Default on a loaded Classic gradient stroke with Smoothness 0, with a saved gradient default that leaves
/// Smoothness out: the stroke gets the default Smoothness, as a new stroke from the same default does (#28183).
#[test]
fn reset_to_a_gradient_default_resets_a_loaded_smoothness() {
    let mut app = app_with_rect();
    app.run("layer.layerStyle.stroke", json!({"size": 4, "fillType": "gradient", "method": "classic", "smoothness": 0})).unwrap();
    let smoothness = |app: &PhotocraftApp| the_stroke(app).fill.interpolation.map(|source| source.smoothness);
    assert_eq!(smoothness(&app), Some(0.0));

    let saved = json!({"size": 6, "fillType": "gradient", "method": "classic", "stops": [[0, "#ff0000"], [1, "#0000ff"]]});
    app.run("layer.layerStyle.makeDefault", json!({"kind": "stroke", "params": saved})).unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    super::reset_to_default(&mut app, id, stroke);
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(smoothness(&app), Some(photocraft_engine::layer_style::DEFAULT_SMOOTHNESS));
}

/// A stroke default naming the Gradient Fill Type with the Custom method, stops and a From that only repeats the
/// factory gradient's first colour: the page shows the first stop the command paints from the same default, not
/// the From the command leaves out (#24408 review).
#[test]
fn a_saved_custom_gradient_default_shows_the_first_stop_the_command_paints() {
    let saved = json!({"size": 6, "position": "outside", "fillType": "gradient", "method": "custom",
        "stops": [[0, "#ff0000"], [1, "#ffffff"]], "from": "#000000"});
    let mut command = app_with_rect();
    command.run("layer.layerStyle.stroke", saved.clone()).unwrap();
    let FxPaint::Gradient(g) = &the_stroke(&command).paint else { panic!("a gradient stroke: {:?}", the_stroke(&command).paint) };
    let painted = g.stops.first().expect("stops").1.to_rgba8();
    let painted = format!("#{:02x}{:02x}{:02x}", painted[0], painted[1], painted[2]);

    let mut app = app_with_rect();
    app.run("layer.layerStyle.makeDefault", json!({"kind": "stroke", "params": saved})).unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    let shown = draft(&app, id).style.effect(stroke).map(|e| super::style_params_json(&e.params)).expect("the stroke's params");
    let stops = shown["stops"].as_array().expect("the page's stops");
    let first = stops.first().and_then(|s| s.get(1)).and_then(serde_json::Value::as_str).map(str::to_ascii_lowercase);
    assert_eq!(first.as_deref(), Some(painted.as_str()), "the page starts where the command's stroke does: {stops:?}");
}

/// Make Default in the open dialog, then a stroke of another Fill Type on the page: a new effect of a kind that starts from the last OK still starts from the default just made (#24408 review).
#[test]
fn a_make_default_in_the_open_dialog_survives_a_fill_type_change() {
    let kind = EffectKind::InnerGlow;
    let mut app = app_with_rect();
    craft::ui::runtime::memory::set_saved_value(app.ctx(), &super::last_committed_key(kind), Some(json!({"size": 40.0})));
    let id = open(&mut app, Some(kind.key())).unwrap();
    let glow = first_of(&app, id, kind);
    edit(&mut app, id, |d| d.set_param(glow, "size", StyleValue::Number(7.0)));
    let mut h = harness(app);
    h.get_by_role_and_label(Role::Button, "Make Default").click();
    h.run_steps(3);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);

    let gradient = super::style_params(EffectKind::Stroke, &json!({"fillType": "gradient"}), None);
    edit(h.state_mut(), id, |d| {
        d.style.effects.retain(|e| e.id != glow);
        d.add_instance(EffectKind::Stroke, &gradient);
        d.open_on(EffectKind::Stroke);
    });
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::ComboBox, "Style").is_some(), "the gradient stroke's page shows");

    h.get_by_role_and_label(Role::CheckBox, "Inner Glow").click();
    h.run_steps(4);
    let new = first_of(h.state(), id, kind);
    assert_eq!(param(&draft(h.state(), id).style, new, "size"), Some(StyleValue::Number(7.0)));
}

/// A stroke default saved before Fill Type existed with `stops` and a `method`: the command took such stops as they
/// are, so a new stroke from it paints them without the method's curve (#24408 review).
#[test]
fn a_saved_default_without_a_fill_type_keeps_its_stops_whatever_its_method() {
    let mut app = app_with_rect();
    let saved = json!({"size": 6, "position": "outside", "method": "perceptual", "stops": [[0, "#ff0000"], [1, "#0000ff"]]});
    let mut command = app_with_rect();
    command.run("layer.layerStyle.stroke", saved.clone()).unwrap();
    app.run("layer.layerStyle.makeDefault", json!({"kind": "stroke", "params": saved})).unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let (FxPaint::Gradient(g), FxPaint::Gradient(as_before)) = (the_stroke(&app).paint, the_stroke(&command).paint) else { panic!("gradient strokes") };
    assert_eq!(g.stops.len(), as_before.stops.len(), "no curve is baked between the saved stops");
}

/// Make Default after unticking Link with Layer on a loaded pattern stroke converts the phase once: the defaults the open
/// dialog gives a stroke added later do not carry the loaded snapshot, whose link is still on, or that stroke would
/// convert the phase a second time (#24408 review).
#[test]
fn make_default_after_unticking_link_hands_the_dialog_no_snapshot() {
    let mut app = app_with_pattern_stroke(true, (5.0, 3.0));
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |d| d.set_param(stroke, "link", StyleValue::Bool(false)));
    let anchor = anchor(&app);
    let mut h = harness(app);
    h.get_by_role_and_label(Role::Button, "Make Default").click();
    h.run_steps(3);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);

    // A stroke added from the dialog's defaults: the loaded one goes and the list's Stroke check adds a new one.
    edit(h.state_mut(), id, |d| d.style.effects.retain(|e| e.id != stroke));
    h.run_steps(3);
    h.get_by_role_and_label(Role::CheckBox, "Stroke").click();
    h.run_steps(3);
    let dialog = draft(h.state(), id);
    let added = dialog.style.instances(EffectKind::Stroke).next().expect("a stroke added from the default");
    let params = &dialog.style.effect(added).expect("the added stroke").params;
    assert!(params.get("fx").is_none(), "no loaded snapshot reaches a stroke added from the default");
    assert_eq!(
        (params.number("phaseX"), params.number("phaseY")),
        (Some(f64::from(5.0 + anchor.0)), Some(f64::from(3.0 + anchor.1))),
        "the default holds the canvas-space phase"
    );
}

/// A loaded gradient stroke with no recorded method shows its stops under Custom. Choosing a Method keeps them: sent
/// alone, the Method would rebuild the gradient from its first and last colours (#24408 review).
#[test]
fn choosing_a_method_on_a_loaded_multi_stop_stroke_keeps_its_middle_colours() {
    let mut app = app_with_rect();
    app.run("layer.layerStyle.stroke", json!({"size": 4, "fillType": "gradient", "stops": [[0, "#ff0000"], [0.5, "#00ff00"], [1, "#0000ff"]]})).unwrap();
    let recorded = |app: &PhotocraftApp| match the_stroke(app).paint {
        FxPaint::Gradient(g) => g.stops.len(),
        other => panic!("a gradient stroke: {other:?}"),
    };
    let before = recorded(&app);
    assert!(before >= 3, "the command keeps the three stops");
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |d| d.set_param(stroke, "method", StyleValue::Text("classic".into())));
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let st = the_stroke(&app);
    let FxPaint::Gradient(g) = &st.paint else { panic!("a gradient stroke") };
    let middle = g.stops.iter().any(|(_, c)| {
        let c = c.to_rgba8();
        c[1] > 200 && c[0] < 60 && c[2] < 60
    });
    assert!(middle, "the green middle stop survives the Method change: {:?}", g.stops);
}

/// A loaded gradient stroke whose record holds colour midpoints keeps them through an OK that leaves the stroke alone:
/// the page loads the midpoints, so they are not sent as a change.
#[test]
fn an_unchanged_ok_keeps_a_gradient_strokes_midpoints() {
    let mut app = app_with_rect();
    let params = json!({
        "size": 4,
        "fillType": "gradient",
        "method": "classic",
        "smoothness": 100,
        "stops": [[0, "#ff0000"], [0.5, "#00ff00"], [1, "#0000ff"]],
        "midpoints": [0.3, 0.5]
    });
    app.run("layer.layerStyle.stroke", params).unwrap();
    let midpoints = |app: &PhotocraftApp| match the_stroke(app).fill.interpolation {
        Some(record) => record.midpoints,
        None => panic!("the stroke records its method"),
    };
    assert_eq!(midpoints(&app), [0.3, 0.5], "the command records the midpoints");

    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(midpoints(&app), [0.3, 0.5], "an unchanged OK keeps the recorded midpoints");
}

/// #21742: a stroke shows only its Fill Type's rows, and picking another type swaps them while the dialog stays open:
/// a loaded pattern stroke opens on the pattern rows alone, Gradient replaces them with the gradient rows, Color with
/// the colour alone.
#[test]
fn only_the_chosen_fill_types_rows_show() {
    let mut app = app_with_rect();
    app.run("layer.layerStyle.stroke", json!({"size": 6, "fillType": "pattern"})).unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    let mut h = harness(app);
    h.run_steps(4);
    let has = |h: &H, role: Role, label: &str| h.query_by_role_and_label(role, label).is_some();

    assert_eq!(text(&h, id, stroke, "fillType").as_deref(), Some("pattern"), "the loaded stroke's Fill Type");
    assert!(has(&h, Role::CheckBox, "Link with Layer"), "a pattern stroke shows its pattern rows");
    assert!(!has(&h, Role::CheckBox, "Dither") && !has(&h, Role::ComboBox, "Method"), "and no gradient rows");

    open_select(&mut h, "Fill Type");
    choose(&mut h, "Gradient");
    assert!(has(&h, Role::CheckBox, "Dither") && has(&h, Role::ComboBox, "Method"), "Gradient shows the gradient rows");
    assert!(!has(&h, Role::CheckBox, "Link with Layer"), "the pattern rows go");

    open_select(&mut h, "Fill Type");
    choose(&mut h, "Color");
    assert!(!has(&h, Role::CheckBox, "Dither") && !has(&h, Role::ComboBox, "Method"), "Color hides the gradient rows");
    assert!(!has(&h, Role::CheckBox, "Link with Layer"), "and the pattern rows");
    assert_eq!(text(&h, id, stroke, "fillType").as_deref(), Some("color"));
}
