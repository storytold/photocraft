//! ⇧⌘Q, ⇧⌘X, ⌥⇧⌘X and ⌥⇧⌘A while text is edited (#28588).

use egui::{Key, Modifiers};
use photocraft_doc::LayerId;
use photocraft_doc::text::CharStyle;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::tools::type_tool::commit_tests::edit_active;

const TEXT: &str = "One Two";

/// Puts one setting of a style back to its default.
type Reset = fn(&mut CharStyle);

/// Each key puts only its own setting back, on the selected characters or, at a bare caret, on the ones typed next.
/// The filters on the same keys (Liquify, Adaptive Wide Angle) stay out.
#[test]
fn reset_keys_change_their_own_setting_only() -> Result<(), String> {
    let _catalog = crate::served_fonts::steady_catalog();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 320, "height": 200}))?;
    app.sync_views();
    let id = app.run("type.create", json!({"text": TEXT, "x": 20, "y": 90, "size": 24}))?["layer"].as_u64().ok_or("a layer")?;
    edit_active(&mut app);
    let styles = |app: &PhotocraftApp| -> Vec<CharStyle> {
        let doc = &app.session.active().expect("a document").doc;
        let text = super::text_layer(doc, LayerId(id)).expect("the type layer stays editable text");
        text.char_runs().into_iter().flat_map(|run| std::iter::repeat_n(run.style, run.len)).collect()
    };
    let shift = Modifiers::COMMAND | Modifiers::SHIFT;
    let tracking = if cfg!(target_os = "macos") { shift | Modifiers::CTRL | Modifiers::MAC_CMD } else { shift };
    let keys: [(Key, Modifiers, Reset); 4] = [
        (Key::Q, tracking, |s| s.tracking = 0.0),
        (Key::X, shift, |s| s.horizontal_scale = 1.0),
        (Key::X, shift | Modifiers::ALT, |s| s.vertical_scale = 1.0),
        (Key::A, shift | Modifiers::ALT, |s| s.leading_pt = None),
    ];
    for (key, modifiers, reset) in keys {
        for (anchor, caret) in [(0, 3), (2, 2)] {
            app.run("type.edit", json!({"layer": id, "text": TEXT}))?;
            app.run(
                "type.setStyle",
                json!({"layer": id, "tracking": 50, "horizontalScale": 150, "verticalScale": 80, "leading": 70, "baselineShift": 5, "kerning": 100}),
            )?;
            let edit = app.ui.text_edit.as_mut().ok_or("the edit is open")?;
            (edit.anchor, edit.caret) = (anchor, caret);
            let mut expected = styles(&app);
            testing::key(&mut app, key, modifiers);
            if anchor == caret {
                assert_eq!(styles(&app), expected, "{key:?} {modifiers:?} at a caret leaves the text there");
                crate::type_tool::host::type_text(&mut app, "x");
                let mut typed = expected[0].clone();
                reset(&mut typed);
                // Typing with a pending style names the installed face of the inherited font, when the style does not name it yet.
                if typed.postscript_name.is_none() {
                    let style = (!typed.font_style.is_empty()).then_some(typed.font_style.as_str());
                    let mut text = photocraft_text::shared().lock().unwrap();
                    typed.postscript_name = text.fonts.postscript_at_weight(&typed.font_family, typed.weight, typed.italic, style);
                }
                expected.insert(caret, typed);
            } else {
                expected[anchor..caret].iter_mut().for_each(reset);
            }
            assert_eq!(styles(&app), expected, "{key:?} {modifiers:?} with the selection {anchor}..{caret}");
            assert!(!app.dialog_open(), "{key:?} {modifiers:?} opens no dialog");
        }
    }
    Ok(())
}
