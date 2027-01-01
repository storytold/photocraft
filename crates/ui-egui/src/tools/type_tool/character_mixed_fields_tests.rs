//! #17900: with several type layers selected, the Character panel shows a blank family where their font styles differ
//! (also within one family) and "(Auto)" leading where they all use Auto leading at different sizes, as the reference
//! application does. Style and size stay blank where they differ; one layer keeps its family and its leading number.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    app
}

/// A type layer in Inter `style` at `size` pt with Auto leading.
fn layer(app: &mut PhotocraftApp, text: &str, style: &str, size: f32, y: i32) -> LayerId {
    let made = app.run("type.create", json!({"text": text, "font": "Inter", "fontStyle": style, "size": size, "x": 40, "y": y})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

fn select(app: &mut PhotocraftApp, layers: &[LayerId]) {
    for (index, layer) in layers.iter().enumerate() {
        let mode = if index == 0 { "replace" } else { "add" };
        app.run("layer.select", json!({"layer": layer.0, "mode": mode})).unwrap();
    }
}

/// The measured document: L (Regular 36 pt), C (SemiBold 36 pt) and R (Regular 24 pt), all with Auto leading.
fn three_layers() -> (Box<PhotocraftApp>, [LayerId; 3]) {
    let mut app = new_app();
    let layers = [("L", "Regular", 36.0, 100), ("C", "SemiBold", 36.0, 250), ("R", "Regular", 24.0, 400)]
        .map(|(text, style, size, y)| layer(&mut app, text, style, size, y));
    (app, layers)
}

fn panel(app: Box<PhotocraftApp>) -> H {
    // Wait for the font scan: while it runs the panels repaint every 100 ms and `Harness::run` gives up.
    let _ = photocraft_text::shared();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(760.0, 1200.0)).with_max_steps(16).build_app(
        move |ui, app: &mut PhotocraftApp| {
            ui.set_width(340.0);
            super::super::panel::character_panel(app, ui, false);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn family(h: &H) -> String {
    h.get_by_role_and_label(Role::ComboBox, "Font family").value().unwrap_or_default()
}

fn style(h: &H) -> String {
    h.get_by_role_and_label(Role::ComboBox, "Style").value().unwrap_or_default()
}

fn leading(h: &H) -> String {
    h.get_by_role_and_label(Role::SpinButton, "Leading").value().unwrap_or_default()
}

fn size_number(h: &H) -> Option<f64> {
    h.get_by_role_and_label(Role::SpinButton, "Font size").accesskit_node().numeric_value()
}

#[test]
fn several_layers_with_different_styles_and_sizes_show_a_blank_family_and_auto_leading() {
    let (mut app, layers) = three_layers();
    select(&mut app, &layers);
    let h = panel(app);
    assert_eq!(family(&h), "", "the family is blank over differing styles, though every layer is in Inter");
    assert!(!style(&h).contains("Regular") && !style(&h).contains("SemiBold"), "the style stays blank: {:?}", style(&h));
    assert_eq!(size_number(&h), None, "the size stays mixed");
    assert_eq!(leading(&h), "(Auto)", "Auto leading on every layer reads (Auto), whatever the sizes");
}

#[test]
fn one_selected_layer_keeps_its_family_style_and_leading_number() {
    let (mut app, [_, center, _]) = three_layers();
    select(&mut app, &[center]);
    let h = panel(app);
    assert_eq!(family(&h), "Inter");
    assert!(style(&h).contains("SemiBold"), "{:?}", style(&h));
    assert!(size_number(&h).is_some(), "one layer has one size");
    // Auto leading reads "(Auto)" at rest over one size too (craft-libs, main's #4454, which the pin takes over
    // #17900/#17960); an edit starts from its number.
    assert_eq!(leading(&h), "(Auto)", "Auto at one size reads (Auto) at rest");
}

#[test]
fn neighbours_that_were_not_measured_keep_the_family() {
    // Two layers in one style at different sizes: only the size differs.
    let (mut app, [left, _, right]) = three_layers();
    select(&mut app, &[left, right]);
    let h = panel(app);
    assert_eq!(family(&h), "Inter", "layers that differ only in size");
    assert_eq!(leading(&h), "(Auto)", "the leading is Auto on both");

    // One layer whose runs differ in style, selected as a layer.
    let mut app = new_app();
    let id = layer(&mut app, "Regular SemiBold", "Regular", 36.0, 100);
    app.run("type.setStyle", json!({"layer": id.0, "range": [8, 16], "font": "Inter", "fontStyle": "SemiBold"})).unwrap();
    select(&mut app, &[id]);
    let h = panel(app);
    assert_eq!(family(&h), "Inter", "one layer with several styles");
}

/// The Character controls' values over a preview of Character Style Options' pending style (#28051): what they read from
/// the layers comes from the preview, not from the document.
mod pending_style_preview {
    use craft::text::ui::character::{Caps, Kerning};
    use serde_json::{Value, json};

    use super::super::{character_values, character_values_in, japanese_toggle_in};
    use crate::PhotocraftApp;
    use crate::panels::type_panels_ui::{color_picker, options_dialog};

    /// A document with two type layers in one character style, the second one active: the ids of the layers and the style.
    fn app() -> (Box<PhotocraftApp>, [u64; 2], u32) {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 300, "height": 160, "background": "transparent"})).unwrap();
        let style = app.run("type.characterStyle.new", json!({"fromSelection": false, "attrs": {"size": 20}})).unwrap()["id"].as_u64().unwrap();
        let layers = ["One", "Two"].map(|text| {
            let layer = app.run("type.create", json!({"x": 10, "y": 60, "text": text})).unwrap()["layer"].as_u64().unwrap();
            app.run("type.characterStyle.apply", json!({"id": style, "layer": layer, "clearOverrides": true})).unwrap();
            layer
        });
        (app, layers, u32::try_from(style).unwrap())
    }

    /// Opens the style's options, sets the pending `attrs` and returns the preview the Properties panel reads.
    fn pending(app: &mut PhotocraftApp, style: u32, attrs: Value) -> std::sync::Arc<photocraft_doc::Document> {
        let dialog = options_dialog::open(app, style).unwrap();
        let ctx = app.ctx().clone();
        app.framework.dialogs.set_json_field(&ctx, dialog, "attrs", attrs).unwrap();
        color_picker::pending_doc(app).expect("a preview")
    }

    #[test]
    fn pending_caps_show_over_two_selected_layers() {
        let (mut app, layers, style) = app();
        app.run("type.characterStyle.set", json!({"id": style, "attrs": {"caps": "AllCaps"}})).unwrap();
        app.run("layer.select", json!({"layer": layers[0], "mode": "add"})).unwrap();
        assert_eq!(character_values(&app).caps, Some(Caps::AllCaps));
        let preview = pending(&mut app, style, json!({"caps": "Normal"}));
        assert_eq!(character_values_in(&app, Some(&preview)).caps, Some(Caps::Normal));
    }

    #[test]
    fn pending_values_show_at_a_caret_with_a_pending_typing_style() {
        let (mut app, layers, style) = app();
        app.ui.text_edit = Some(crate::state::TextEdit {
            layer: layers[1],
            document: None,
            caret: 2,
            anchor: 2,
            session: "preview-at-a-caret".into(),
            created: false,
            mask: false,
            mask_start_mode: None,
            vertical_mask: false,
        });
        // A size stepped at the bare caret is pending for the letters typed next.
        assert!(crate::type_tool::step_bare_caret_size(&mut app, "type.increaseSize"));
        let preview = pending(&mut app, style, json!({"kerning": "Optical", "size_pt": 44.0}));
        let values = character_values_in(&app, Some(&preview));
        assert_eq!(values.kerning, Some(Kerning::Optical));
        assert_eq!(values.size, Some(44.0));
    }

    #[test]
    fn a_pending_typing_size_does_not_show_over_a_preview() {
        let (mut app, layers, style) = app();
        app.ui.text_edit = Some(crate::state::TextEdit {
            layer: layers[1],
            document: None,
            caret: 2,
            anchor: 2,
            session: "preview-drops-pending".into(),
            created: false,
            mask: false,
            mask_start_mode: None,
            vertical_mask: false,
        });
        let inherited = character_values(&app).size;
        assert!(crate::type_tool::step_bare_caret_size(&mut app, "type.increaseSize"));
        assert_ne!(character_values(&app).size, inherited, "a size is pending");
        let preview = pending(&mut app, style, json!({"kerning": "Optical", "size_pt": 20.0}));
        let values = character_values_in(&app, Some(&preview));
        assert_eq!(values.kerning, Some(Kerning::Optical), "the previewed value");
        assert_eq!(values.size, inherited, "OK would end the pending typing size, so the preview shows the text's own");
    }

    #[test]
    fn pending_opentype_features_show_over_the_selected_layer() {
        let (mut app, _, style) = app();
        assert!(!character_values(&app).opentype.contains(&"frac"));
        let preview = pending(&mut app, style, json!({"features": [{"tag": "frac", "value": 1}]}));
        assert!(character_values_in(&app, Some(&preview)).opentype.contains(&"frac"), "the button shows the pending style");
        assert!(!character_values(&app).opentype.contains(&"frac"), "the document has not changed");
    }

    #[test]
    fn pending_japanese_toggle_shows_over_the_selected_layers() {
        let (mut app, _, style) = app();
        let preview = pending(&mut app, style, json!({"language": "ja-JP", "features": [{"tag": "hkna", "value": 1}]}));
        assert_eq!(japanese_toggle_in(&app, Some(&preview), "hkna"), Some(true));
        assert_eq!(japanese_toggle_in(&app, Some(&preview), "ital"), Some(false));
        assert_eq!(japanese_toggle_in(&app, None, "hkna"), None, "without a preview the menu's checkmark stands");
    }
}
