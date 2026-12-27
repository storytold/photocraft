//! Paragraph Style Options' Preview checkbox (#29167): the canvas shows the pending style on every layer that uses it while
//! the checkbox is on and the document while it is off. What both kinds of style share is tested for character styles.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use photocraft_doc::text::TextAlign;
use photocraft_doc::{Document, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::character_style_options_dialog_tests::{SETTLE, Window, click, fields, set, state, window};
use crate::panels::type_panels_ui::color_picker::Kind;
use crate::panels::type_panels_ui::options_dialog;

fn open(h: &mut Window, style: u32) {
    options_dialog::open_kind(h.state_mut(), Kind::Paragraph, style).unwrap();
    h.run_steps(SETTLE);
}

/// The size, the alignment and the left indent of the text of `layers` in `doc`.
fn look(doc: &Document, layers: [u64; 2]) -> [(f32, TextAlign, f32); 2] {
    layers.map(|layer| {
        let LayerContent::Text(text) = &doc.layer(LayerId(layer)).unwrap().content else { panic!("a type layer") };
        let paragraph = text.paragraph_runs().remove(0).style;
        (text.char_runs()[0].style.size_pt, paragraph.align, paragraph.start_indent_pt)
    })
}

/// [`look`] as the canvas shows it.
fn shown(h: &mut Window, layers: [u64; 2]) -> [(f32, TextAlign, f32); 2] {
    look(&crate::canvas::display_doc(h.state_mut(), 0).0, layers)
}

#[test]
fn preview_switches_every_layer_of_the_style_and_ok_applies_without_it() {
    let (mut h, first, strong) = window(true);
    // Both layers use the style, and a pixel layer is the active one. Basic Paragraph (0) previews like a named style.
    let second = h.state_mut().run("type.create", json!({"x": 10, "y": 120, "text": "Two", "size": 30})).unwrap()["layer"].as_u64().unwrap();
    let layers = [first, second];
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    for style in [strong, 0] {
        for layer in layers {
            h.state_mut().run("type.paragraphStyle.apply", json!({"id": style, "layer": layer, "clearOverrides": true})).unwrap();
        }
        let (before, old) = (layers.map(|layer| state(&h, layer)), shown(&mut h, layers));
        let pending = |size: f32| -> Value { json!({"size_pt": size, "align": "Center", "start_indent_pt": 9.0}) };
        let new = |size: f32| [(size, TextAlign::Center, 9.0); 2];

        open(&mut h, style);
        assert_eq!(fields(&h)["preview"], true, "on at every opening, also after an OK with it off");
        set(&mut h, "attrs", pending(44.0)).unwrap();
        assert_eq!(shown(&mut h, layers), new(44.0));
        click(&mut h, "Preview");
        assert_eq!(fields(&h)["preview"], false);
        assert_eq!(shown(&mut h, layers), old, "off: the look from before the dialog");
        set(&mut h, "attrs", pending(50.0)).unwrap();
        assert_eq!(shown(&mut h, layers), old, "an edit with Preview off stays unseen");
        click(&mut h, "Preview");
        assert_eq!(shown(&mut h, layers), new(50.0), "on again: the pending values");
        assert_eq!(layers.map(|layer| state(&h, layer)), before, "no edit and no history state");
        click(&mut h, "Cancel");
        assert_eq!(shown(&mut h, layers), old);

        open(&mut h, style);
        set(&mut h, "attrs", pending(44.0)).unwrap();
        set(&mut h, "preview", json!(false)).unwrap();
        click(&mut h, "OK");
        assert!(options_dialog::current(h.state()).is_none());
        assert_eq!(look(&h.state().session.active().unwrap().doc, layers), new(44.0), "OK applies them with Preview off");
    }
}

#[test]
fn preview_stands_at_the_bottom_left_of_every_page() {
    let (mut h, _, style) = window(true);
    open(&mut h, style);
    for page in ["basic", "advanced", "indents", "hyphenation"] {
        set(&mut h, "page", json!(page)).unwrap();
        let preview = h.get_by_role_and_label(Role::CheckBox, "Preview").rect();
        let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
        assert!(preview.right() < ok.left(), "{page}: left of the buttons: {preview:?} {ok:?}");
        for name in ["Basic Character Formats", "Advanced Character Formats", "Indents and Spacing", "Hyphenation"] {
            for listed in h.query_all_by_label(name) {
                assert!(preview.top() >= listed.rect().bottom(), "{page}: below {name}");
                assert!(preview.left() <= listed.rect().left() + 1.0, "{page}: at the left edge, not under the fields");
            }
        }
        for role in [Role::SpinButton, Role::TextInput, Role::ComboBox] {
            // Properties' own fields are no part of the dialog; the dialog's are right of its page list.
            for field in h.query_all_by_role(role).filter(|n| n.rect().left() > preview.right() && n.rect().right() < ok.left()) {
                assert!(preview.top() >= field.rect().bottom(), "{page}: below the fields");
            }
        }
    }
}
