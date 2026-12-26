//! Paste Text Attributes between documents of different resolutions keeps the lengths' size in pixels (#28248).
use craft::text::ui::editor::TextSelection;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::canvas_tool_menu::{self, MenuKind, PASTE_TEXT_ATTRIBUTES};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// Makes a document at `resolution` with a type layer whose four characters are selected in an open edit.
fn edit_text(app: &mut PhotocraftApp, resolution: u32) -> u64 {
    app.run("file.new", json!({"width": 200, "height": 100, "resolution": resolution})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.resolution_dpi, resolution as f32);
    let layer = app.run("type.create", json!({"text": "Text", "size": 10, "leading": 20, "x": 20, "y": 50})).unwrap()["layer"].as_u64().unwrap();
    app.ui.tool = Tool::Type;
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer,
        document: None,
        caret: 4,
        anchor: 0,
        session: "paste-attributes-resolution-test".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });
    layer
}

/// Copies text at `from` ppi and pastes its attributes at `to` ppi. Returns the pasted leading, the other lengths in
/// points, and the tracking and horizontal scale.
fn pasted(from: u32, to: u32, leading: serde_json::Value) -> (Option<f32>, [f32; 7], [f32; 2]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let source = edit_text(&mut app, from);
    let character = json!({"layer": source, "size": 48, "leading": leading, "baselineShift": 5, "tracking": 200, "horizontalScale": 150});
    app.run("type.setStyle", character).unwrap();
    let paragraph = json!({"layer": source, "firstLineIndent": 7, "startIndent": 9, "endIndent": 15, "spaceBefore": 11, "spaceAfter": 13});
    app.run("type.setStyle", paragraph).unwrap();
    super::remember_selection(&mut app, TextSelection::new(0, 4));

    let target = edit_text(&mut app, to);
    assert!(canvas_tool_menu::open(&mut app, Tool::Type, MenuKind::TypeEdit { spelling: None }, egui::pos2(10.0, 10.0), [40.0, 60.0], None));
    let ctx = app.ctx().clone();
    canvas_tool_menu::choose(&mut app, &ctx, PASTE_TEXT_ATTRIBUTES);

    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(LayerId(target)).unwrap().content else { panic!("expected a type layer") };
    let c = t.char_runs()[0].style.clone();
    let p = photocraft_engine::type_cmds::paragraph_style_at(t, 0);
    let lengths = [c.size_pt, c.baseline_shift_pt, p.first_line_indent_pt, p.start_indent_pt, p.end_indent_pt, p.space_before_pt, p.space_after_pt];
    (c.leading_pt, lengths, [c.tracking, c.horizontal_scale])
}

#[test]
fn pasted_lengths_keep_their_pixel_size_in_another_resolution() {
    let ratios = [200.0, 1.5];
    // 72 to 144 ppi: the values measured in the reference application.
    assert_eq!(pasted(72, 144, json!(70)), (Some(35.0), [24.0, 2.5, 3.5, 4.5, 7.5, 5.5, 6.5], ratios));
    assert_eq!(pasted(144, 72, json!("auto")), (None, [96.0, 10.0, 14.0, 18.0, 30.0, 22.0, 26.0], ratios));
}
