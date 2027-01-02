//! #26501: the Layer Style dialog is driven over the control port as docs/control-protocol.md describes: `p:<id>` sets an
//! effect's parameters, `p:blendingOptions` the Blending Options, `selected` picks a page; `ui.inspect` lists the values
//! and OK applies them. A refused value changes nothing.

use serde_json::{Value, json};

use super::tests::app_with_layer;
use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};

/// A control request answered at once.
fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _rx) = ControlRequest::new(method, params);
    let Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("{method} must answer immediately") };
    reply
}

/// Opens Layer Style on `effect` over the control port; its dialog id.
fn open(app: &mut PhotocraftApp, effect: &str) -> Value {
    let reply = call(app, "ui.dialog.open", json!({"kind": "layerStyle", "effect": effect}));
    assert_eq!(reply["ok"], true, "{reply}");
    reply["result"]["dialog"].clone()
}

fn set(app: &mut PhotocraftApp, dialog: &Value, field: &str, value: Value) -> Value {
    call(app, "ui.dialog.set", json!({"dialog": dialog, "field": field, "value": value}))
}

/// The dialog's fields as `ui.inspect` lists them.
fn fields(app: &mut PhotocraftApp, dialog: &Value) -> Value {
    let listed = call(app, "ui.inspect", json!({}))["result"]["dialogs"].clone();
    listed.as_array().into_iter().flatten().find(|d| d["id"] == *dialog).expect("the Layer Style dialog is listed")["fields"].clone()
}

/// The listed effect of `kind`.
fn effect(fields: &Value, kind: &str) -> Value {
    fields["effects"].as_array().into_iter().flatten().find(|e| e["kind"] == kind).cloned().unwrap_or(Value::Null)
}

fn confirm(app: &mut PhotocraftApp, dialog: &Value) {
    let reply = call(app, "ui.dialog.confirm", json!({"dialog": dialog}));
    assert_eq!(reply["ok"], true, "{reply}");
}

fn active_layer(app: &PhotocraftApp) -> &photocraft_doc::Layer {
    let state = app.session.active().unwrap();
    state.doc.layer(state.active_layer.unwrap()).unwrap()
}

#[test]
fn effect_and_blending_fields_edit_the_dialog_and_ok_applies_them() {
    let mut app = app_with_layer(32);
    let dialog = open(&mut app, "stroke");
    let before = effect(&fields(&mut app, &dialog), "stroke");
    let fx = before["id"].as_str().unwrap().to_string();
    let size = before["params"]["size"].as_f64().unwrap() + 9.0;

    let reply = set(&mut app, &dialog, &format!("p:{fx}"), json!({"size": size, "color": "#0000ff", "position": "outside"}));
    assert_eq!(reply["ok"], true, "{reply}");
    let reply = set(&mut app, &dialog, "p:blendingOptions", json!({"opacity": 40, "fillOpacity": 70, "blend": "multiply"}));
    assert_eq!(reply["ok"], true, "{reply}");
    let reply = set(&mut app, &dialog, "selected", json!("blendingOptions"));
    assert_eq!(reply["ok"], true, "{reply}");

    let listed = fields(&mut app, &dialog);
    assert_eq!(listed["page"], "blendingOptions", "`selected` picks the page");
    let stroke = effect(&listed, "stroke");
    assert_eq!(stroke["params"]["size"].as_f64(), Some(size));
    assert_eq!(stroke["params"]["position"], "outside");
    assert_eq!(listed["blendingOptions"]["opacity"].as_f64(), Some(40.0), "{listed}");

    confirm(&mut app, &dialog);
    let layer = active_layer(&app);
    assert!(layer.opacity < 0.5 && layer.fill_opacity < 0.75 && layer.fill_opacity > layer.opacity, "{} {}", layer.opacity, layer.fill_opacity);
    assert_eq!(layer.blend.label(), "Multiply");
    let dialog = open(&mut app, "stroke");
    let applied = effect(&fields(&mut app, &dialog), "stroke");
    assert_eq!(applied["params"]["size"].as_f64(), Some(size), "OK applied the scripted size: {applied}");
    assert_eq!(applied["params"]["position"], "outside");
}

#[test]
fn an_effect_turned_off_over_the_port_stays_off_after_ok() {
    let mut app = app_with_layer(32);
    let dialog = open(&mut app, "dropShadow");
    let fx = effect(&fields(&mut app, &dialog), "dropShadow")["id"].as_str().unwrap().to_string();
    assert_eq!(set(&mut app, &dialog, &format!("p:{fx}"), json!({"on": false}))["ok"], true);
    assert_eq!(effect(&fields(&mut app, &dialog), "dropShadow")["on"], false);
    confirm(&mut app, &dialog);
    let dialog = open(&mut app, "stroke");
    assert_eq!(effect(&fields(&mut app, &dialog), "dropShadow")["on"], false, "the shadow was applied turned off");
}

#[test]
fn values_the_page_would_never_hold_are_refused_and_change_nothing() {
    let mut app = app_with_layer(32);
    let dialog = open(&mut app, "stroke");
    let before = fields(&mut app, &dialog);
    let fx = effect(&before, "stroke")["id"].as_str().unwrap().to_string();
    let refused = [
        (format!("p:{fx}"), json!({"size": 100_000})),
        (format!("p:{fx}"), json!({"position": "sideways"})),
        (format!("p:{fx}"), json!({"color": "blue"})),
        (format!("p:{fx}"), json!({"fx": {}})),
        // A good value beside a bad one: nothing of the request lands.
        (format!("p:{fx}"), json!({"size": 4, "opacity": 101})),
        ("p:fx99".to_string(), json!({"size": 4})),
        ("p:blendingOptions".to_string(), json!({"opacity": 150})),
        ("p:blendingOptions".to_string(), json!({"blend": "No Such Mode"})),
        ("p:blendingOptions".to_string(), json!({"knockout": "deeper"})),
        ("p:blendingOptions".to_string(), json!({"opacity": 50, "colour": 1})),
        ("p:blendingOptions".to_string(), json!(50)),
    ];
    for (field, value) in refused {
        let reply = set(&mut app, &dialog, &field, value.clone());
        assert_eq!(reply["ok"], false, "{field} = {value} is refused: {reply}");
    }
    assert_eq!(fields(&mut app, &dialog), before, "a refused request leaves the dialog as it was");
}

#[test]
fn a_page_picked_over_the_port_starts_from_the_remembered_stroke() {
    let mut app = app_with_layer(32);
    let dialog = open(&mut app, "stroke");
    let fx = effect(&fields(&mut app, &dialog), "stroke")["id"].as_str().unwrap().to_string();
    let factory = effect(&fields(&mut app, &dialog), "stroke")["params"]["size"].as_f64().unwrap();
    let remembered = factory + 6.0;
    assert_eq!(set(&mut app, &dialog, &format!("p:{fx}"), json!({"size": remembered}))["ok"], true);
    confirm(&mut app, &dialog);
    app.run("layer.layerStyle.clear", json!({})).unwrap();

    // Opened on another page, then the Stroke page picked over the port, as `selected` and as `page`.
    for field in ["selected", "page"] {
        let dialog = open(&mut app, "blendingOptions");
        assert!(effect(&fields(&mut app, &dialog), "stroke").is_null(), "the layer has no stroke yet");
        assert_eq!(set(&mut app, &dialog, field, json!("stroke"))["ok"], true);
        let stroke = effect(&fields(&mut app, &dialog), "stroke");
        assert_eq!(stroke["params"]["size"].as_f64(), Some(remembered), "{field}: the new stroke starts from the last OK: {stroke}");
        call(&mut app, "ui.dialog.cancel", json!({"dialog": dialog}));
    }
}

#[test]
fn values_are_checked_against_the_page_the_dialog_draws() {
    let mut app = app_with_layer(32);
    let dialog = open(&mut app, "dropShadow");
    let fx = effect(&fields(&mut app, &dialog), "dropShadow")["id"].as_str().unwrap().to_string();
    // #14893: the dialog's Distance runs far past the base table's.
    let far = 1000.0;
    let reply = set(&mut app, &dialog, &format!("p:{fx}"), json!({"distance": far}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(effect(&fields(&mut app, &dialog), "dropShadow")["params"]["distance"].as_f64(), Some(far));

    // The Stroke page's own rows (#16766) are checked too.
    assert_eq!(set(&mut app, &dialog, "selected", json!("stroke"))["ok"], true);
    let before = fields(&mut app, &dialog);
    let stroke = effect(&before, "stroke")["id"].as_str().unwrap().to_string();
    for value in [json!({"fillType": "bogus"}), json!({"scale": 100_000}), json!({"patternScale": 0})] {
        let reply = set(&mut app, &dialog, &format!("p:{stroke}"), value.clone());
        assert_eq!(reply["ok"], false, "{value} is refused: {reply}");
    }
    assert_eq!(fields(&mut app, &dialog), before, "a refused request leaves the dialog as it was");
}

#[test]
fn use_global_light_turned_off_with_an_angle_keeps_the_shared_light() {
    let mut app = app_with_layer(32);
    let shared = app.session.active().unwrap().doc.global_light.angle;
    let own = if (f64::from(shared) - 30.0).abs() < 1.0 { 60.0 } else { 30.0 };
    let dialog = open(&mut app, "dropShadow");
    let listed = effect(&fields(&mut app, &dialog), "dropShadow");
    assert_eq!(listed["params"]["useGlobalLight"], true, "the shadow starts lit: {listed}");
    let fx = listed["id"].as_str().unwrap().to_string();

    let reply = set(&mut app, &dialog, &format!("p:{fx}"), json!({"useGlobalLight": false, "angle": own}));
    assert_eq!(reply["ok"], true, "{reply}");
    let listed = effect(&fields(&mut app, &dialog), "dropShadow");
    assert_eq!(listed["params"]["angle"].as_f64(), Some(own), "{listed}");
    confirm(&mut app, &dialog);
    assert_eq!(app.session.active().unwrap().doc.global_light.angle, shared, "the instance's own angle did not move the shared light");
}

#[test]
fn gradient_overlay_values_are_checked_and_each_half_of_the_gradient_keeps_the_other() {
    let mut app = app_with_layer(32);
    let dialog = open(&mut app, "gradientOverlay");
    let before = fields(&mut app, &dialog);
    let fx = effect(&before, "gradientOverlay")["id"].as_str().unwrap().to_string();
    let page = format!("p:{fx}");
    let refused = [
        json!({"blend": "No Such Mode"}),
        json!({"stops": 5}),
        json!({"stops": [[0, "#000000"]]}),
        json!({"opacityStops": [[0, 100]]}),
        // Out of range: the parser would clamp them into a gradient the page can't make.
        json!({"on": false, "opacityStops": [[0, -50], [1, 150]]}),
        json!({"opacityStops": [[0, 100], [1, 101]]}),
        json!({"opacityStops": [[-0.5, 100], [1, 100]]}),
        json!({"stops": [[0, "#000000"], [1.5, "#ffffff"]]}),
        json!({"offset": "x"}),
        json!({"sise": 5}),
        json!({"enabled": false}),
    ];
    for value in refused {
        let reply = set(&mut app, &dialog, &page, value.clone());
        assert_eq!(reply["ok"], false, "{value} is refused: {reply}");
    }
    assert_eq!(fields(&mut app, &dialog), before, "a refused request leaves the dialog as it was");

    // Half opacity: exact in the f32 the stop holds.
    let faded = json!([[0.0, 100.0], [1.0, 50.0]]);
    assert_eq!(set(&mut app, &dialog, &page, json!({"opacityStops": faded, "blend": "multiply"}))["ok"], true);
    let listed = effect(&fields(&mut app, &dialog), "gradientOverlay")["params"].clone();
    assert_eq!(listed["opacityStops"], faded, "the transparency stops alone change the gradient: {listed}");
    assert_eq!(listed["stops"], effect(&before, "gradientOverlay")["params"]["stops"], "and keep its colour stops");
    assert_eq!(listed["blend"], "Multiply", "a blend mode is stored by the page's name for it");

    // The bounds themselves are valid.
    let bounds = json!([[0.0, 0.0], [1.0, 100.0]]);
    assert_eq!(set(&mut app, &dialog, &page, json!({"opacityStops": bounds}))["ok"], true);
    assert_eq!(effect(&fields(&mut app, &dialog), "gradientOverlay")["params"]["opacityStops"], bounds);
    assert_eq!(set(&mut app, &dialog, &page, json!({"opacityStops": faded}))["ok"], true);

    let colours = json!([[0.0, "#ff0000"], [1.0, "#0000ff"]]);
    assert_eq!(set(&mut app, &dialog, &page, json!({"stops": colours}))["ok"], true);
    let listed = effect(&fields(&mut app, &dialog), "gradientOverlay")["params"].clone();
    assert_eq!(listed["stops"], colours, "{listed}");
    assert_eq!(listed["opacityStops"], faded, "the colour stops alone keep the transparency stops");
}

/// The colour midpoints the listed `params` carry are part of the gradient (#14911): echoing the listing back is
/// accepted, a stop colour edit of the same count keeps the recorded midpoints through OK, new stops of another count
/// start halfway, and a midpoint list that does not fit the stops is refused.
#[test]
fn the_listed_midpoints_are_taken_and_a_stop_edit_keeps_them() {
    let mut app = app_with_layer(32);
    let recorded = json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "method": "classic", "smoothness": 100, "midpoints": [0.25]});
    app.run("layer.layerStyle.gradientOverlay", recorded).unwrap();
    let dialog = open(&mut app, "gradientOverlay");
    let before = fields(&mut app, &dialog);
    let listed = effect(&before, "gradientOverlay");
    let page = format!("p:{}", listed["id"].as_str().unwrap());
    assert_eq!(listed["params"]["midpoints"], json!([0.25]), "the listing carries the recorded midpoints: {listed}");

    let echoed = set(&mut app, &dialog, &page, listed["params"].clone());
    assert_eq!(echoed["ok"], true, "the listed params are taken back whole: {echoed}");
    assert_eq!(fields(&mut app, &dialog), before, "and change nothing");

    for value in
        [json!({"midpoints": [0.3, 0.4]}), json!({"midpoints": []}), json!({"midpoints": [0.99]}), json!({"midpoints": [0.01]}), json!({"midpoints": 0.3})]
    {
        let reply = set(&mut app, &dialog, &page, value.clone());
        assert_eq!(reply["ok"], false, "{value} is refused: {reply}");
    }
    let three = json!([[0, "#000000"], [0.5, "#808080"], [1, "#ffffff"]]);
    let reply = set(&mut app, &dialog, &page, json!({"stops": three, "midpoints": [0.3]}));
    assert_eq!(reply["ok"], false, "one midpoint for three stops is refused: {reply}");
    assert_eq!(fields(&mut app, &dialog), before, "a refused request leaves the dialog as it was");

    let recoloured = json!([[0.0, "#ff0000"], [1.0, "#0000ff"]]);
    assert_eq!(set(&mut app, &dialog, &page, json!({"stops": recoloured}))["ok"], true);
    let after = effect(&fields(&mut app, &dialog), "gradientOverlay")["params"].clone();
    assert_eq!(after["stops"], recoloured);
    assert_eq!(after["midpoints"], json!([0.25]), "a colour edit of the same stop count keeps the midpoints: {after}");
    confirm(&mut app, &dialog);
    let kept = super::tests::layer_effects(&app.session).into_iter().find_map(|e| match e {
        photocraft_doc::Effect::GradientOverlay { interpolation, .. } => interpolation,
        _ => None,
    });
    assert_eq!(kept.map(|record| record.midpoints), Some(vec![0.25]), "OK stores the recorded midpoint");

    let dialog = open(&mut app, "gradientOverlay");
    let page = format!("p:{}", effect(&fields(&mut app, &dialog), "gradientOverlay")["id"].as_str().unwrap());
    assert_eq!(set(&mut app, &dialog, &page, json!({"stops": three}))["ok"], true);
    let after = effect(&fields(&mut app, &dialog), "gradientOverlay")["params"].clone();
    assert_eq!(after["midpoints"], json!([0.5, 0.5]), "new stops of another count start halfway: {after}");
    assert_eq!(set(&mut app, &dialog, &page, json!({"stops": three, "midpoints": [0.25, 0.75]}))["ok"], true);
    assert_eq!(effect(&fields(&mut app, &dialog), "gradientOverlay")["params"]["midpoints"], json!([0.25, 0.75]));
}

#[test]
fn a_gradient_method_the_page_does_not_offer_is_refused() {
    let mut app = app_with_layer(32);
    let dialog = open(&mut app, "gradientOverlay");
    let fx = effect(&fields(&mut app, &dialog), "gradientOverlay")["id"].as_str().unwrap().to_string();
    let page = format!("p:{fx}");
    assert_eq!(set(&mut app, &dialog, &page, json!({"method": "classic"}))["ok"], true);
    let before = fields(&mut app, &dialog);
    assert_eq!(effect(&before, "gradientOverlay")["params"]["method"], "classic", "{before}");
    // Custom is offered only while the instance holds an imported curve without a method.
    for value in [json!({"method": false, "on": false}), json!({"method": "bogus"}), json!({"method": "custom"})] {
        let reply = set(&mut app, &dialog, &page, value.clone());
        assert_eq!(reply["ok"], false, "{value} is refused: {reply}");
    }
    assert_eq!(fields(&mut app, &dialog), before, "a refused request leaves the dialog as it was");
}

/// A pattern is named by text: any other value is refused before the effect's check box turns.
#[test]
fn a_pattern_that_is_not_text_is_refused() {
    let mut app = app_with_layer(32);
    let dialog = open(&mut app, "stroke");
    let before = fields(&mut app, &dialog);
    let fx = effect(&before, "stroke")["id"].as_str().unwrap().to_string();
    let page = format!("p:{fx}");
    for value in [json!({"on": false, "pattern": false}), json!({"pattern": 3}), json!({"pattern": null})] {
        let reply = set(&mut app, &dialog, &page, value.clone());
        assert_eq!(reply["ok"], false, "{value} is refused: {reply}");
    }
    assert_eq!(fields(&mut app, &dialog), before, "a refused request leaves the dialog as it was");
    // Empty text stays valid: the list's first pattern.
    assert_eq!(set(&mut app, &dialog, &page, json!({"pattern": ""}))["ok"], true);
}

#[test]
fn a_contour_the_page_cannot_name_is_refused() {
    let mut app = app_with_layer(32);
    let dialog = open(&mut app, "outerGlow");
    let before = fields(&mut app, &dialog);
    let fx = effect(&before, "outerGlow")["id"].as_str().unwrap().to_string();
    for value in [json!({"contour": 7}), json!({"contour": "No Such Contour"}), json!({"jitter": 101})] {
        let reply = set(&mut app, &dialog, &format!("p:{fx}"), value.clone());
        assert_eq!(reply["ok"], false, "{value} is refused: {reply}");
    }
    assert_eq!(fields(&mut app, &dialog), before);
}
