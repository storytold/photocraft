//! Paste Text Attributes at a caret styles only the characters typed next, as measured in the reference application (#28247).
use craft::text::ui::editor::TextSelection;
use photocraft_doc::text::{Caps, CharStyle, Kerning};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::canvas_tool_menu::{self, MenuKind, PASTE_TEXT_ATTRIBUTES};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

fn runs(app: &PhotocraftApp, id: u64) -> Vec<(String, CharStyle)> {
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content else { panic!("expected a type layer") };
    let mut at = 0;
    t.char_runs()
        .into_iter()
        .map(|r| {
            at += r.len;
            (t.text[at - r.len..at].to_owned(), r.style)
        })
        .collect()
}

fn caret(app: &mut PhotocraftApp, at: usize) {
    let ed = app.ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (at, at);
}

fn pick(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    assert!(canvas_tool_menu::open(app, Tool::Type, MenuKind::TypeEdit { spelling: None }, egui::pos2(300.0, 300.0), [150.0, 100.0], None));
    canvas_tool_menu::choose(app, &ctx, PASTE_TEXT_ATTRIBUTES);
}

#[test]
fn pasted_attributes_at_a_caret_style_only_what_is_typed_next() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 240, "height": 120})).unwrap();
    app.ui.tool = Tool::Type;
    let id = app.run("type.create", json!({"text": "Hi one two", "size": 20, "x": 10, "y": 50})).unwrap()["layer"].as_u64().unwrap();
    app.run(
        "type.setStyle",
        json!({"layer": id, "range": [0, 2], "size": 36, "leading": 50, "color": "#ff0000", "tracking": 200, "kerning": "optical", "caps": "all",
               "horizontalScale": 150, "baselineShift": 5, "underline": true, "ligatures": false, "features": {"onum": 1}, "language": "de"}),
    )
    .unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "type.editText", json!({})).unwrap();
    super::remember_selection(&mut app, TextSelection::new(0, 2));
    let before = runs(&app, id);
    let copied = before[0].1.clone();
    assert!(copied.kerning == Kerning::Optical && copied.caps == Caps::AllCaps && copied != before[1].1, "the copy differs from the target");

    // The style waits at the caret: the bar shows it, no character has it.
    caret(&mut app, 6);
    let bar = crate::panels::region_versions::options_bar(&app);
    pick(&mut app);
    assert_eq!(super::styles_at(&app).unwrap().0, copied, "the options bar's style");
    assert_ne!(crate::panels::region_versions::options_bar(&app), bar, "the options bar is drawn again");
    assert_eq!(runs(&app, id), before, "no character changed");

    // It is for that caret only, as a font chosen there is.
    caret(&mut app, 7);
    assert_eq!(super::styles_at(&app).unwrap().0, before[1].1);

    caret(&mut app, 6);
    pick(&mut app);
    for typed in ["X", "Y"] {
        crate::type_tool::host::type_text(&mut app, typed);
    }
    let plain = &before[1].1;
    let expected = [("Hi", &copied), (" one", plain), ("XY", &copied), (" two", plain)].map(|(text, style)| (text.to_owned(), style.clone()));
    assert_eq!(runs(&app, id), expected);

    // A font chosen after the paste replaces the pasted one and keeps the rest.
    pick(&mut app);
    assert!(super::set_font(&mut app, &json!({"font": photocraft_text::fonts::MONO_FAMILY})));
    crate::type_tool::host::type_text(&mut app, "Z");
    let after = runs(&app, id);
    let z = &after.iter().find(|(text, _)| text == "Z").expect("Z has a run of its own").1;
    assert_eq!(z.font_family, photocraft_text::fonts::MONO_FAMILY);
    assert_ne!(z.postscript_name, copied.postscript_name, "the face of the chosen font");
    assert!(z.underline && z.features == copied.features && z.size_pt == copied.size_pt);

    // With all text deleted, the caret's typing run takes the style.
    app.run("type.edit", json!({"layer": id, "text": ""})).unwrap();
    app.run("type.setStyle", json!({"layer": id, "underline": false, "size": 20})).unwrap();
    caret(&mut app, 0);
    pick(&mut app);
    crate::type_tool::host::type_text(&mut app, "N");
    assert_eq!(runs(&app, id), [("N".to_owned(), copied)]);
}
