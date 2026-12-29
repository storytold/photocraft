//! Scale Marker font menus (#25869), their resulting editable type, and the headless command.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use photocraft_text::fonts::DEFAULT_FAMILY;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;
const PLACE: &str = "image.analysis.placeScaleMarker";

fn window() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.run("file.new", json!({"width": 400, "height": 300, "resolution": 72})).unwrap();
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, PLACE, json!({})).unwrap();
        app
    });
    h.run_steps(5);
    h
}

fn combo<'a>(h: &'a H, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::ComboBox)
        .find(|n| n.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("missing {label} dropdown"))
}

fn list_order(h: &H) -> Vec<String> {
    let mut rows: Vec<_> = h.query_all_by_role(Role::ListBoxOption).map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default())).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, label)| label).collect()
}

fn label(app: &PhotocraftApp) -> &TextLayer {
    let doc = &app.session.active().unwrap().doc;
    doc.walk()
        .into_iter()
        .find_map(|(_, _, layer)| match &layer.content {
            LayerContent::Text(text) => Some(text),
            _ => None,
        })
        .unwrap()
}

#[test]
fn font_and_size_are_fixed_order_dropdowns_that_reach_the_type_layer() {
    let mut h = window();
    assert_eq!(combo(&h, "Font").accesskit_node().value().as_deref(), Some("Times New Roman"));
    assert_eq!(combo(&h, "Font Size").accesskit_node().value().as_deref(), Some("12 pt"));
    combo(&h, "Font").click();
    h.run_steps(4);
    assert_eq!(list_order(&h), ["Arial", "Courier", "Times New Roman"]);
    h.get_by_role_and_label(Role::ListBoxOption, "Arial").click();
    h.run_steps(4);

    combo(&h, "Font Size").click();
    h.run_steps(4);
    assert_eq!(
        list_order(&h),
        ["4 pt", "6 pt", "8 pt", "9 pt", "10 pt", "11 pt", "12 pt", "14 pt", "18 pt", "24 pt", "30 pt", "36 pt", "48 pt", "60 pt", "72 pt"]
    );
    h.get_by_role_and_label(Role::ListBoxOption, "48 pt").click();
    h.run_steps(4);
    assert_eq!(combo(&h, "Font Size").accesskit_node().value().as_deref(), Some("48 pt"));

    let ctx = h.ctx.clone();
    let id = dialog_id(PLACE);
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "fontSize", json!("13")).is_err());
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    let text = label(h.state());
    let expected = if photocraft_text::shared().lock().unwrap().has_family("Arial") { "Arial" } else { DEFAULT_FAMILY };
    assert_eq!(text.font_family, expected);
    assert_eq!(text.size_pt, 48.0);
}

#[test]
fn missing_families_use_the_default_and_available_families_keep_their_name() {
    let mut text = photocraft_text::TextEngine::new();
    assert_eq!(marker_font("Courier", &mut text), None);
    // Use an already bundled font in a private test database; no global or system font installation.
    for family in ["Arial", "Times New Roman"] {
        assert_eq!(marker_font(family, &mut text), None);
        assert!(!text.register_font_data_as(photocraft_text::fonts::INTER_REGULAR.to_vec(), family).is_empty());
        assert_eq!(marker_font(family, &mut text), Some(family));
    }
}

#[test]
fn direct_command_still_accepts_font_and_size_outside_the_dialog_choices() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 400, "height": 300, "resolution": 72})).unwrap();
    let result = session.execute(PLACE, json!({"font": "JetBrains Mono", "fontSize": 13.5})).unwrap();
    let doc = &session.active().unwrap().doc;
    let layer = doc.layer(LayerId(result["text"].as_u64().unwrap())).unwrap();
    let LayerContent::Text(text) = &layer.content else { panic!("expected a marker type layer") };
    assert_eq!(text.font_family, "JetBrains Mono");
    assert_eq!(text.size_pt, 13.5);
}

/// A saved type default gives new text no formatting, so a marker that names no font is in Inter after a Save too.
#[test]
fn unavailable_family_keeps_the_saved_type_default() {
    let missing = "Scale Marker Unavailable Family";
    assert!(!photocraft_text::shared().lock().unwrap().has_family(missing));
    let mut fields = DialogFields::new();
    fields.set("length", 50.0);
    fields.set("font", missing);
    fields.set("fontSize", "12");
    let (_, params) = command(Kind::ScaleMarker, &fields).unwrap();
    assert!(params.get("font").is_none(), "{params}");

    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 400, "height": 300, "resolution": 72})).unwrap();
    session.execute("type.create", json!({"x": 10, "y": 40, "text": "Saved", "font": "Saved Default Family"})).unwrap();
    session.execute("type.saveDefaultTypeStyles", json!({})).unwrap();
    let result = session.execute(PLACE, params).unwrap();
    let doc = &session.active().unwrap().doc;
    let layer = doc.layer(LayerId(result["text"].as_u64().unwrap())).unwrap();
    let LayerContent::Text(text) = &layer.content else { panic!("expected a marker type layer") };
    assert_eq!(text.font_family, DEFAULT_FAMILY);
}
