//! #14946, #14921: the Outer Glow and Inner Glow pages offer Color or Gradient, with the gradient thumbnail (preset
//! popup and Gradient Editor) and the Method list. The reference application greys Method while Color is chosen and
//! while the gradient is the untouched "Color to Transparent"; the framework's page has no rule that greys a row
//! (storytold/craft-libs#13329), so the row is hidden there.

use craft::color_ui::gradient::GradientStops;
use craft::imaging::layer_style::{EffectId, EffectKind, StyleValue};
use craft::imaging::ui::layer_style::HostedLayerStyle;
use craft::theme::Srgba;
use craft::ui::dialog::{DialogId, StackDialog as _};
use egui::accesskit::Role;
use egui::{Modifiers, PointerButton, Pos2, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use photocraft_doc::Effect;
use photocraft_doc::effects::{FxPaint, Glow};
use photocraft_engine::presets::gradients::GradientPreset;
use photocraft_engine::presets::{Group, PresetsExt};
use serde_json::{Value, json};

use super::gradient_field::GradientEditorDialog;
use super::tests::{app_with_layer, cancel, draft, edit, first_of, harness, layer_effects, ok, param};
use super::{Child, glow_fill, open, reset_to_default, take};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const KINDS: [EffectKind; 2] = [EffectKind::OuterGlow, EffectKind::InnerGlow];

/// The active layer's glow of `kind`.
fn glow(app: &PhotocraftApp, kind: EffectKind) -> Glow {
    layer_effects(&app.session)
        .into_iter()
        .find_map(|e| match (e, kind) {
            (Effect::OuterGlow(g), EffectKind::OuterGlow) | (Effect::InnerGlow(g), EffectKind::InnerGlow) => Some(g),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the layer has a {kind:?}"))
}

fn rgb(glow: &Glow) -> Vec<[u8; 4]> {
    let stops = match (&glow.interpolation, &glow.paint) {
        (Some(source), _) => &source.stops,
        (None, FxPaint::Gradient(g)) => &g.stops,
        _ => panic!("a gradient glow, not {:?}", glow.paint),
    };
    stops.iter().map(|s| s.1.to_rgba8()).collect()
}

/// One pass of the dialog's host, as every frame runs it.
fn pass(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    take(app, &ctx);
}

fn text(app: &PhotocraftApp, id: DialogId, glow: EffectId, key: &str) -> Option<String> {
    match param(&draft(app, id).style, glow, key) {
        Some(StyleValue::Text(t)) => Some(t),
        _ => None,
    }
}

fn stops_of(app: &PhotocraftApp, id: DialogId, glow: EffectId) -> GradientStops {
    match param(&draft(app, id).style, glow, "stops") {
        Some(StyleValue::Gradient(stops)) => stops,
        other => panic!("the glow's stops are a gradient, not {other:?}"),
    }
}

/// Whether the page shows the glow's Method row.
fn method_shown(app: &PhotocraftApp, id: DialogId, glow: EffectId) -> bool {
    param(&draft(app, id).style, glow, glow_fill::METHOD_SHOWN) == Some(StyleValue::Bool(true))
}

/// Whether `stops` are `color` at both ends, fading from opaque to transparent.
fn is_color_to_transparent(stops: &GradientStops, color: Srgba) -> bool {
    stops.color.len() == 2
        && stops.color.iter().all(|s| s.color.same_rgb8(color))
        && stops.opacity.len() == 2
        && (stops.opacity[0].opacity - 1.0).abs() < 1e-6
        && stops.opacity[1].opacity.abs() < 1e-6
}

fn black_to_white() -> StyleValue {
    StyleValue::Gradient(super::gradient_field::stops_from_json(&json!({"stops": [[0, "#000000"], [1, "#ffffff"]]})).unwrap())
}

/// The Gradient Editor open on the Layer Style dialog.
fn editor(app: &PhotocraftApp) -> DialogId {
    match &app.layer_style_child {
        Some((_, Child::Gradient { id, .. })) => *id,
        _ => panic!("the Gradient Editor is open"),
    }
}

/// A click on the glow's gradient thumbnail, as automation asks for it (`ui.dialog.set` of `editGradient`).
fn ask_for_editor(app: &mut PhotocraftApp, id: DialogId, glow: EffectId) -> DialogId {
    let ctx = app.ctx().clone();
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(id).expect("the Layer Style dialog is open");
    dialog.set_json_field(&ctx, "editGradient", json!({"effect": glow.key(), "key": "stops"})).expect("the Gradient field takes the ask");
    take(app, &ctx);
    editor(app)
}

fn click_at(h: &mut H, at: Pos2) {
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

fn library(app: &mut PhotocraftApp) {
    app.session.presets_mut().gradients =
        vec![Group::new("Basics", vec![GradientPreset::foreground_to_background(), GradientPreset::new("Black, White", &["#000000", "#ffffff"])])];
}

/// Done when: the page shows the Color and Gradient radios, the gradient preview with its picker arrow and the Method
/// list, in that order. Method is not offered while Color is selected (the reference greys it; see the module doc).
#[test]
fn both_glow_pages_show_fill_color_gradient_and_method_rows() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow = first_of(&app, id, kind);
        let mut h = harness(app);
        assert_eq!(text(h.state(), id, glow, glow_fill::KEY).as_deref(), Some("color"), "{kind:?}: a new glow is a Color glow");
        let color = h.get_by_role_and_label(Role::RadioButton, "Color").rect();
        let gradient = h.get_by_role_and_label(Role::RadioButton, "Gradient").rect();
        assert!(
            color.right() <= gradient.left() && color.top() < gradient.bottom() && color.bottom() > gradient.top(),
            "{kind:?}: Color, then Gradient, on one row"
        );
        let field = h.get_by_role_and_label(Role::ComboBox, "Gradient").rect();
        assert!(field.top() >= color.bottom(), "{kind:?}: the gradient preview is under the radios: {field:?} under {color:?}");
        assert!(h.query_by_role_and_label(Role::ComboBox, "Method").is_none(), "{kind:?}: no Method while Color is selected");

        // A real gradient: Method shows, under the preview, on Smooth.
        edit(h.state_mut(), id, |d| {
            d.set_param(glow, glow_fill::KEY, StyleValue::Text("gradient".into()));
            d.set_param(glow, "stops", black_to_white());
        });
        h.run_steps(4);
        let method = h.get_by_role_and_label(Role::ComboBox, "Method");
        assert_eq!(method.value().as_deref(), Some("Smooth"), "{kind:?}: Method starts on Smooth");
        assert!(method.rect().top() >= field.bottom(), "{kind:?}: Method is under the gradient preview");
    }
}

/// Method is offered only for a Gradient glow whose gradient is not the untouched "Color to Transparent".
#[test]
fn method_is_not_offered_while_color_is_selected() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow = first_of(&app, id, kind);
        pass(&mut app);
        assert!(!method_shown(&app, id, glow), "{kind:?}: Color");
        edit(&mut app, id, |d| d.set_param(glow, glow_fill::KEY, StyleValue::Text("gradient".into())));
        pass(&mut app);
        assert!(!method_shown(&app, id, glow), "{kind:?}: Gradient with the untouched Color to Transparent");
        edit(&mut app, id, |d| d.set_param(glow, "stops", black_to_white()));
        pass(&mut app);
        assert!(method_shown(&app, id, glow), "{kind:?}: Gradient with a chosen gradient");
        edit(&mut app, id, |d| d.set_param(glow, glow_fill::KEY, StyleValue::Text("color".into())));
        pass(&mut app);
        assert!(!method_shown(&app, id, glow), "{kind:?}: back on Color");
        let white = Srgba::from_rgb_array([1.0; 3]);
        assert!(is_color_to_transparent(&stops_of(&app, id, glow), white), "{kind:?}: Color shows Color to Transparent again, the gradient is not kept");
        // The flag is the page's own: it is no command parameter.
        let sent = super::style_params_json(&draft(&app, id).style.effect(glow).unwrap().params);
        assert!(sent.get(glow_fill::METHOD_SHOWN).is_none(), "{kind:?}: {sent}");
    }
}

/// A Color glow whose colour and gradient row change together (a style preset applied, values set as a whole) stays a
/// Color glow: only a gradient that is not its colour fading out counts as a pick.
#[test]
fn a_gradient_row_that_follows_a_new_colour_is_no_pick() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow = first_of(&app, id, kind);
        pass(&mut app);
        let red = Srgba::from_rgb_array([1.0, 0.0, 0.0]);
        let fade = super::gradient_field::stops_from_json(&json!({"stops": [[0, "#ff0000"], [1, "#ff0000"]], "opacityStops": [[0, 100], [1, 0]]})).unwrap();
        edit(&mut app, id, |d| {
            d.set_param(glow, "color", StyleValue::Color(red));
            d.set_param(glow, "stops", StyleValue::Gradient(fade));
        });
        pass(&mut app);
        assert_eq!(text(&app, id, glow, glow_fill::KEY).as_deref(), Some("color"), "{kind:?}: still a Color glow");
        // A gradient that is not the colour fading out is a pick.
        edit(&mut app, id, |d| d.set_param(glow, "stops", black_to_white()));
        pass(&mut app);
        assert_eq!(text(&app, id, glow, glow_fill::KEY).as_deref(), Some("gradient"), "{kind:?}: a pick selects Gradient");
    }
}

/// Done when: picking black to white in the picker selects Gradient with Method Smooth, OK stores a gradient glow,
/// and reopening shows it.
#[test]
fn picking_black_white_selects_gradient_with_smooth_and_ok_stores_it() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        library(&mut app);
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow_id = first_of(&app, id, kind);
        let mut h = harness(app);
        let field = h.get_by_role_and_label(Role::ComboBox, "Gradient").rect();
        click_at(&mut h, pos2(field.right() - field.height() / 2.0, field.center().y));
        assert!(h.state().layer_style_child.is_none(), "{kind:?}: the arrow opens no Gradient Editor");
        h.query_all_by_label("Black, White").next().expect("the Black, White row").click();
        h.run_steps(4);
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert_eq!(text(h.state(), id, glow_id, glow_fill::KEY).as_deref(), Some("gradient"), "{kind:?}: the pick selects Gradient");
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Method").value().as_deref(), Some("Smooth"), "{kind:?}: Method is offered, on Smooth");
        let picked = stops_of(h.state(), id, glow_id);

        ok(h.state_mut(), id);
        h.run_steps(4);
        let stored = glow(h.state(), kind);
        assert!(matches!(stored.paint, FxPaint::Gradient(_)), "{kind:?}: OK stores a gradient glow, not {:?}", stored.paint);
        assert_eq!(stored.interpolation.as_ref().map(|s| s.method.as_str()), Some("smooth"), "{kind:?}: with Method Smooth");
        assert_eq!(rgb(&stored), [[0, 0, 0, 255], [255, 255, 255, 255]], "{kind:?}: black to white");

        let id = open(h.state_mut(), Some(kind.key())).unwrap();
        h.run_steps(4);
        let glow_id = first_of(h.state(), id, kind);
        assert_eq!(text(h.state(), id, glow_id, glow_fill::KEY).as_deref(), Some("gradient"), "{kind:?}: reopened on Gradient");
        assert_eq!(text(h.state(), id, glow_id, "method").as_deref(), Some("smooth"), "{kind:?}: reopened on Smooth");
        let reopened = stops_of(h.state(), id, glow_id);
        assert!(super::gradient_field::same(&reopened, &picked), "{kind:?}: reopened with the picked stops: {reopened:?}");
        // An unchanged OK keeps the stored glow exactly.
        ok(h.state_mut(), id);
        h.run_steps(4);
        assert_eq!(glow(h.state(), kind), stored, "{kind:?}: an unchanged OK changes nothing");
    }
}

/// Done when: the preview opens the Gradient Editor on the glow's gradient, and its OK updates the page.
#[test]
fn the_preview_opens_the_editor_on_the_glows_gradient_and_ok_updates_the_page() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        app.run(&format!("layer.layerStyle.{}", kind.key()), json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]], "method": "smooth"})).unwrap();
        let before = glow(&app, kind);
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow_id = first_of(&app, id, kind);
        let child = ask_for_editor(&mut app, id, glow_id);
        let fields = app.framework.dialogs.get_by_id::<GradientEditorDialog>(child).and_then(|d| d.json_fields()).expect("the editor's fields");
        assert_eq!(fields["stops"], json!([[0.0, "#ff0000"], [1.0, "#0000ff"]]), "{kind:?}: the editor starts from the glow's gradient");
        let ctx = app.ctx().clone();
        let editor = app.framework.dialogs.get_mut_by_id::<GradientEditorDialog>(child).unwrap();
        editor.set_json_field(&ctx, "midpoints", json!([0.25])).expect("the editor takes the midpoint");
        ok(&mut app, child);
        pass(&mut app);
        assert!(app.layer_style_child.is_none(), "{kind:?}: OK closes the editor");
        assert!((stops_of(&app, id, glow_id).color[0].midpoint - 0.25).abs() < 1e-6, "{kind:?}: OK updates the page");
        assert!(method_shown(&app, id, glow_id), "{kind:?}: Method stays offered");
        ok(&mut app, id);
        let after = glow(&app, kind);
        assert_eq!(after.interpolation.as_ref().map(|s| s.midpoints.clone()), Some(vec![0.25]), "{kind:?}: the document keeps the midpoint");
        assert_ne!(after.paint, before.paint, "{kind:?}: and bakes it");
    }
}

/// A click on the preview selects Gradient, also when the editor is cancelled (measured for Outer Glow); the gradient
/// is then still "Color to Transparent", so no Method, and OK stores the colour.
#[test]
fn clicking_the_preview_selects_gradient_even_when_cancelled() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow_id = first_of(&app, id, kind);
        pass(&mut app);
        let child = ask_for_editor(&mut app, id, glow_id);
        let fields = app.framework.dialogs.get_by_id::<GradientEditorDialog>(child).and_then(|d| d.json_fields()).expect("the editor's fields");
        assert_eq!(fields["stops"], json!([[0.0, "#ffffff"], [1.0, "#ffffff"]]), "{kind:?}: the editor opens on Color to Transparent");
        assert_eq!(fields["smoothness"], json!(100.0), "{kind:?}: Smoothness 100 %");
        cancel(&mut app, child);
        pass(&mut app);
        assert_eq!(text(&app, id, glow_id, glow_fill::KEY).as_deref(), Some("gradient"), "{kind:?}: Gradient stays selected after Cancel");
        assert!(!method_shown(&app, id, glow_id), "{kind:?}: no Method on the untouched Color to Transparent");
        ok(&mut app, id);
        let stored = glow(&app, kind);
        assert!(matches!(stored.paint, FxPaint::Color(_)) && stored.interpolation.is_none(), "{kind:?}: stored as the colour, not {:?}", stored.paint);
    }
}

/// Done when (Inner Glow; the Outer Glow page does the same): clicking the colour swatch while Gradient is selected
/// selects Color, and after a cancelled picker the gradient row shows "Color to Transparent" again.
#[test]
fn a_click_on_the_colour_swatch_selects_color() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        app.run(&format!("layer.layerStyle.{}", kind.key()), json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]], "method": "smooth"})).unwrap();
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow_id = first_of(&app, id, kind);
        pass(&mut app);
        assert_eq!(text(&app, id, glow_id, glow_fill::KEY).as_deref(), Some("gradient"), "{kind:?}: a gradient glow opens on Gradient");
        assert!(method_shown(&app, id, glow_id), "{kind:?}: with its Method");
        let picker = super::color_picker::open(&mut app, id.value(), &glow_id.key(), "color", None).expect("the swatch opens the Color Picker");
        pass(&mut app);
        assert_eq!(text(&app, id, glow_id, glow_fill::KEY).as_deref(), Some("color"), "{kind:?}: the swatch selects Color");
        cancel(&mut app, picker);
        pass(&mut app);
        assert_eq!(text(&app, id, glow_id, glow_fill::KEY).as_deref(), Some("color"), "{kind:?}: Color stays after Cancel");
        let Some(StyleValue::Color(shown)) = param(&draft(&app, id).style, glow_id, "color") else { panic!("{kind:?}: the swatch has a colour") };
        assert!(is_color_to_transparent(&stops_of(&app, id, glow_id), shown), "{kind:?}: the gradient row shows Color to Transparent again");
        ok(&mut app, id);
        let stored = glow(&app, kind);
        assert!(matches!(stored.paint, FxPaint::Color(_)) && stored.interpolation.is_none(), "{kind:?}: OK stores a colour glow, not {:?}", stored.paint);
    }
}

/// Done when: Reset to Default selects Gradient with the glow colour to transparent; OK stores the plain colour and the
/// page reopens with Color selected.
#[test]
fn reset_to_default_selects_color_to_transparent_and_ok_stores_the_colour() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        app.run(&format!("layer.layerStyle.{}", kind.key()), json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]], "method": "linear"})).unwrap();
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow_id = first_of(&app, id, kind);
        pass(&mut app);
        reset_to_default(&mut app, id, glow_id);
        pass(&mut app);
        assert_eq!(text(&app, id, glow_id, glow_fill::KEY).as_deref(), Some("gradient"), "{kind:?}: the reset selects Gradient");
        let white = Srgba::from_rgb_array([1.0; 3]);
        assert!(is_color_to_transparent(&stops_of(&app, id, glow_id), white), "{kind:?}: with the glow colour to transparent");
        assert_eq!(text(&app, id, glow_id, "method").as_deref(), Some("smooth"), "{kind:?}: Method back on Smooth");
        assert!(!method_shown(&app, id, glow_id), "{kind:?}: and not offered");
        ok(&mut app, id);
        let stored = glow(&app, kind);
        let FxPaint::Color(c) = stored.paint else { panic!("{kind:?}: OK stores the plain colour, not {:?}", stored.paint) };
        assert_eq!(c.to_rgba8(), [255, 255, 255, 255], "{kind:?}");
        assert!(stored.interpolation.is_none(), "{kind:?}: a colour glow has no method");
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow_id = first_of(&app, id, kind);
        pass(&mut app);
        assert_eq!(text(&app, id, glow_id, glow_fill::KEY).as_deref(), Some("color"), "{kind:?}: reopened on Color");
    }
}

/// A one-colour fade whose recorded transparency midpoint is off the middle (a PSD can hold one) stays a gradient in the
/// command, so the page offers its Method although the gradient row looks like the untouched "Color to Transparent".
#[test]
fn a_fade_with_a_moved_transparency_midpoint_keeps_the_method_row() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        let fade = json!({"stops": [[0, "#ff0000"], [1, "#ff0000"]], "opacityStops": [[0, 100], [1, 0]], "method": "smooth", "midpoints": [0.3]});
        app.run(&format!("layer.layerStyle.{}", kind.key()), fade).unwrap();
        let moved = |app: &mut PhotocraftApp, midpoint: f32| {
            app.session
                .edit("Transparency midpoint", |doc, active| {
                    let layer = doc.layer_mut(active.unwrap()).unwrap();
                    for fx in &mut layer.effects.items {
                        if let Effect::OuterGlow(g) | Effect::InnerGlow(g) = fx
                            && let Some(source) = &mut g.interpolation
                        {
                            source.midpoints.clear();
                            source.opacity_midpoints = vec![midpoint];
                        }
                    }
                    Ok(())
                })
                .unwrap();
        };
        // Halfway is no reason to offer Method: the fade is untouched.
        moved(&mut app, 0.5);
        let id = open(&mut app, Some(kind.key())).unwrap();
        pass(&mut app);
        pass(&mut app);
        let glow_id = first_of(&app, id, kind);
        assert!(!method_shown(&app, id, glow_id), "{kind:?}: the untouched fade offers no Method");
        cancel(&mut app, id);
        moved(&mut app, 0.25);
        let id = open(&mut app, Some(kind.key())).unwrap();
        pass(&mut app);
        pass(&mut app);
        let glow_id = first_of(&app, id, kind);
        assert!(method_shown(&app, id, glow_id), "{kind:?}: a moved transparency midpoint keeps the gradient, so Method is offered");
    }
}

/// Choosing Color on such a fade stores the colour, not the gradient the hidden transparency midpoint would keep.
#[test]
fn choosing_color_on_a_fade_with_a_moved_transparency_midpoint_stores_the_colour() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        let fade = json!({"stops": [[0, "#ff0000"], [1, "#ff0000"]], "opacityStops": [[0, 100], [1, 0]], "method": "smooth", "midpoints": [0.3]});
        app.run(&format!("layer.layerStyle.{}", kind.key()), fade).unwrap();
        app.session
            .edit("Transparency midpoint", |doc, active| {
                let layer = doc.layer_mut(active.unwrap()).unwrap();
                for fx in &mut layer.effects.items {
                    if let Effect::OuterGlow(g) | Effect::InnerGlow(g) = fx
                        && let Some(source) = &mut g.interpolation
                    {
                        source.midpoints.clear();
                        source.opacity_midpoints = vec![0.25];
                    }
                }
                Ok(())
            })
            .unwrap();
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow_id = first_of(&app, id, kind);
        pass(&mut app);
        edit(&mut app, id, |d| {
            d.set_param(glow_id, glow_fill::KEY, StyleValue::Text("color".into()));
            d.set_param(glow_id, "color", StyleValue::Color(Srgba::from_rgb_array([0.0, 1.0, 0.0])));
        });
        pass(&mut app);
        ok(&mut app, id);
        let stored = glow(&app, kind);
        let FxPaint::Color(c) = stored.paint else { panic!("{kind:?}: the chosen colour is stored, not {:?}", stored.paint) };
        assert_eq!(c.to_rgba8(), [0, 255, 0, 255], "{kind:?}");
    }
}

/// A gradient glow that holds one colour at stops not on the ends, fading out (a PSD can hold one), is the untouched
/// "Color to Transparent" for the command, which stores it as the colour: the page offers no Method for it either.
#[test]
fn a_one_colour_fade_with_stops_inside_the_ends_offers_no_method() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        app.run(&format!("layer.layerStyle.{}", kind.key()), json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]], "method": "smooth"})).unwrap();
        app.session
            .edit("One colour", |doc, active| {
                let layer = doc.layer_mut(active.unwrap()).unwrap();
                for fx in &mut layer.effects.items {
                    if let Effect::OuterGlow(g) | Effect::InnerGlow(g) = fx {
                        let red = photocraft_color::Color::rgb(1.0, 0.0, 0.0);
                        g.paint = FxPaint::Gradient(photocraft_doc::effects::Gradient {
                            stops: vec![(0.2, red), (0.8, red)],
                            opacity_stops: vec![(0.0, 1.0), (1.0, 0.0)],
                            ..Default::default()
                        });
                        g.interpolation = None;
                    }
                }
                Ok(())
            })
            .unwrap();
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow_id = first_of(&app, id, kind);
        pass(&mut app);
        pass(&mut app);
        assert_eq!(text(&app, id, glow_id, glow_fill::KEY).as_deref(), Some("gradient"), "{kind:?}: it opens on Gradient");
        assert!(!method_shown(&app, id, glow_id), "{kind:?}: one colour fading out offers no Method");
    }
}

/// A one-colour fade that is not the swatch's colour is judged by its own colour, as the command judges it: no Method is
/// offered for what OK stores as a colour glow.
#[test]
fn a_one_colour_fade_is_judged_by_its_own_colour_not_the_swatchs() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        app.run(&format!("layer.layerStyle.{}", kind.key()), json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]], "method": "smooth"})).unwrap();
        app.session
            .edit("One colour", |doc, active| {
                let layer = doc.layer_mut(active.unwrap()).unwrap();
                for fx in &mut layer.effects.items {
                    if let Effect::OuterGlow(g) | Effect::InnerGlow(g) = fx {
                        let red = photocraft_color::Color::rgb(1.0, 0.0, 0.0);
                        g.paint = FxPaint::Gradient(photocraft_doc::effects::Gradient {
                            stops: vec![(0.0, red), (1.0, red)],
                            opacity_stops: vec![(0.0, 1.0), (1.0, 0.0)],
                            ..Default::default()
                        });
                        g.interpolation = None;
                    }
                }
                Ok(())
            })
            .unwrap();
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow_id = first_of(&app, id, kind);
        pass(&mut app);
        edit(&mut app, id, |d| d.set_param(glow_id, "color", StyleValue::Color(Srgba::from_rgb_array([1.0; 3]))));
        pass(&mut app);
        assert_eq!(text(&app, id, glow_id, glow_fill::KEY).as_deref(), Some("gradient"), "{kind:?}: Gradient stays chosen");
        assert!(!method_shown(&app, id, glow_id), "{kind:?}: red fading out offers no Method whatever the swatch shows");
    }
}

/// An OK without edits keeps a glow exactly: a colour, a gradient with a recorded method, and a gradient without one
/// (a baked curve, as an older file leaves it), whose stops are used as they are.
#[test]
fn an_unchanged_ok_keeps_every_glow_exactly() {
    let glows: [Value; 4] = [
        json!({"color": "#123456"}),
        json!({"stops": [[0, "#ff0000"], [0.3, "#00ff00"], [1, "#0000ff"]], "opacityStops": [[0, 100], [1, 30]], "method": "perceptual", "smoothness": 60}),
        json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]], "method": "classic", "midpoints": [0.3]}),
        json!({"stops": [[0, "#ff0000"], [0.3, "#00ff00"], [1, "#0000ff"]], "opacityStops": [[0, 100], [1, 30]]}),
    ];
    for kind in KINDS {
        for params in &glows {
            let mut app = app_with_layer(32);
            app.run(&format!("layer.layerStyle.{}", kind.key()), params.clone()).unwrap();
            let before = glow(&app, kind);
            let id = open(&mut app, Some(kind.key())).unwrap();
            pass(&mut app);
            pass(&mut app);
            ok(&mut app, id);
            assert_eq!(glow(&app, kind), before, "{kind:?} {params}: OK without edits changes nothing");
        }
    }
}

/// Gradient chosen on a loaded Color glow sends the whole gradient: an edit of the transparency alone, with the colour
/// stops as the page opened them, still makes a gradient glow.
#[test]
fn a_transparency_edit_on_a_colour_glow_switched_to_gradient_reaches_the_document() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        app.run(&format!("layer.layerStyle.{}", kind.key()), json!({"color": "#ff0000"})).unwrap();
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow_id = first_of(&app, id, kind);
        pass(&mut app);
        let half = super::gradient_field::stops_from_json(&json!({"stops": [[0, "#ff0000"], [1, "#ff0000"]], "opacityStops": [[0, 100], [1, 50]]})).unwrap();
        edit(&mut app, id, |d| {
            d.set_param(glow_id, glow_fill::KEY, StyleValue::Text("gradient".into()));
            d.set_param(glow_id, "stops", StyleValue::Gradient(half));
        });
        pass(&mut app);
        ok(&mut app, id);
        assert!(app.framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_none(), "{kind:?}: OK is not refused");
        let stored = glow(&app, kind);
        let FxPaint::Gradient(_) = &stored.paint else { panic!("{kind:?}: a gradient glow, not {:?}", stored.paint) };
        assert_eq!(rgb(&stored), [[255, 0, 0, 255], [255, 0, 0, 255]], "{kind:?}: red to red");
        let opacity = stored.interpolation.as_ref().map(|s| s.opacity_stops.clone()).unwrap_or_default();
        assert!(opacity.len() == 2 && (opacity[1].1 - 0.5).abs() < 1e-4, "{kind:?}: fading to 50 %: {opacity:?}");
    }
}

/// A method picked for a gradient glow reaches the document, and a colour changed on a Color glow still does.
#[test]
fn a_method_or_colour_edit_reaches_the_document() {
    for kind in KINDS {
        let mut app = app_with_layer(32);
        app.run(&format!("layer.layerStyle.{}", kind.key()), json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "method": "smooth"})).unwrap();
        let smooth = glow(&app, kind);
        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow_id = first_of(&app, id, kind);
        pass(&mut app);
        edit(&mut app, id, |d| d.set_param(glow_id, "method", StyleValue::Text("linear".into())));
        pass(&mut app);
        ok(&mut app, id);
        let linear = glow(&app, kind);
        assert_eq!(linear.interpolation.as_ref().map(|s| s.method.as_str()), Some("linear"), "{kind:?}: the method is stored");
        assert_ne!(linear.paint, smooth.paint, "{kind:?}: and bakes other stops");

        let id = open(&mut app, Some(kind.key())).unwrap();
        let glow_id = first_of(&app, id, kind);
        pass(&mut app);
        edit(&mut app, id, |d| {
            d.set_param(glow_id, glow_fill::KEY, StyleValue::Text("color".into()));
            d.set_param(glow_id, "color", StyleValue::Color(Srgba::from_rgb_array([1.0, 0.0, 0.0])));
        });
        pass(&mut app);
        ok(&mut app, id);
        let stored = glow(&app, kind);
        let FxPaint::Color(c) = stored.paint else { panic!("{kind:?}: a colour glow, not {:?}", stored.paint) };
        assert_eq!(c.to_rgba8(), [255, 0, 0, 255], "{kind:?}");
    }
}
