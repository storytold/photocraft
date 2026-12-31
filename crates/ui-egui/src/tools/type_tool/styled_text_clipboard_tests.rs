//! Styled Copy/Cut while editing type keeps character runs for a later paste (#18251).
use craft::text::ui::editor::{EditKind, TextEditorHost, TextSelection};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::{PhotocraftApp, Services};

use super::super::host::LayerHost;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app
}

fn text_of(app: &PhotocraftApp, id: LayerId) -> &photocraft_doc::TextLayer {
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t,
        _ => panic!("expected a type layer"),
    }
}

fn begin_edit(app: &mut PhotocraftApp, id: LayerId) {
    app.ui.tool = crate::state::Tool::Type;
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret: 0,
        anchor: 0,
        session: "styled-clip-test".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });
}

fn undo_label(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_owned)
}

/// Copy "Hello" (bold, large, red, tracked, underlined) and paste after "World" (blue, smaller).
#[test]
fn paste_keeps_copied_character_runs_when_clipboard_text_matches() {
    let mut app = app();
    let hello = app
        .run(
            "type.create",
            json!({
                "text": "Hello",
                "font": "Inter",
                "fontStyle": "Bold",
                "size": 48,
                "color": "#ff0000",
                "tracking": 200,
                "underline": true,
                "x": 20,
                "y": 80,
            }),
        )
        .unwrap()["layer"]
        .as_u64()
        .unwrap();
    let world = app
        .run(
            "type.create",
            json!({
                "text": "World",
                "font": "Inter",
                "fontStyle": "Regular",
                "size": 24,
                "color": "#0000ff",
                "tracking": 0,
                "x": 20,
                "y": 140,
            }),
        )
        .unwrap()["layer"]
        .as_u64()
        .unwrap();

    begin_edit(&mut app, LayerId(hello));
    super::remember_selection(&mut app, TextSelection::new(0, 5));
    let clip = app.ui.styled_text_clipboard.clone().expect("styled copy stored");
    assert_eq!(clip.text, "Hello");
    assert_eq!(clip.runs.len(), 1);
    assert_eq!(clip.runs[0].0, 5);
    assert_eq!(clip.runs[0].1.size_pt, 48.0);
    assert!(clip.runs[0].1.underline);
    assert!((clip.runs[0].1.tracking - 200.0).abs() < f32::EPSILON);

    begin_edit(&mut app, LayerId(world));
    if let Some(ed) = app.ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (5, 5);
    }
    assert!(LayerHost::new(&mut app, LayerId(world)).replace(5..5, "Hello", EditKind::Pasted).is_some());

    let t = text_of(&app, LayerId(world));
    assert_eq!(t.text, "WorldHello");
    let runs: Vec<_> = t.char_runs().into_iter().map(|r| r.style).collect();
    assert!(runs.len() >= 2, "pasted text keeps its own run: {runs:?}");
    let world_style = &runs[0];
    let hello_style = runs.iter().find(|s| s.size_pt == 48.0).expect("Hello's size");
    assert_eq!(world_style.size_pt, 24.0);
    assert_eq!(world_style.color.to_rgba8()[..3], [0, 0, 255]);
    assert!(!world_style.underline);
    assert_eq!(hello_style.color.to_rgba8()[..3], [255, 0, 0]);
    assert!(hello_style.underline);
    assert!((hello_style.tracking - 200.0).abs() < f32::EPSILON);
    assert_eq!(hello_style.weight, 700);
}

/// Copy changes nothing in the document, so it no longer renames the open type-edit step (it once named it "Copy Text"):
/// the step keeps its own History name.
#[test]
fn copy_renames_the_open_type_edit_history_step() {
    let mut app = app();
    let id = app.run("type.create", json!({"text": "Ab", "font": "Inter", "size": 18, "x": 10, "y": 40})).unwrap()["layer"].as_u64().unwrap();
    begin_edit(&mut app, LayerId(id));
    assert!(LayerHost::new(&mut app, LayerId(id)).replace(2..2, "c", EditKind::Typed).is_some());
    assert_eq!(undo_label(&app).as_deref(), Some("Edit Type Layer"));
    super::remember_selection(&mut app, TextSelection::new(0, 2));
    assert_eq!(undo_label(&app).as_deref(), Some("Edit Type Layer"));
    assert_eq!(app.ui.styled_text_clipboard.clone().expect("stored").text, "Ab");
}

/// Plain text that does not match the stored copy takes the caret's style, not the copy's. The copy (blue, 24 pt) and
/// the layer pasted into (red, 48 pt) differ, and the texts have the same length, so only the mismatch check can tell
/// the two styles apart.
#[test]
fn paste_of_other_text_uses_caret_style() {
    let mut app = app();
    let source =
        app.run("type.create", json!({"text": "World", "font": "Inter", "size": 24, "color": "#0000ff", "x": 20, "y": 80})).unwrap()["layer"].as_u64().unwrap();
    let target =
        app.run("type.create", json!({"text": "Base", "font": "Inter", "size": 48, "color": "#ff0000", "x": 20, "y": 140})).unwrap()["layer"].as_u64().unwrap();
    begin_edit(&mut app, LayerId(source));
    super::remember_selection(&mut app, TextSelection::new(0, 5));
    assert!(app.ui.styled_text_clipboard.is_some(), "the copy is stored");

    begin_edit(&mut app, LayerId(target));
    if let Some(ed) = app.ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (4, 4);
    }
    assert!(LayerHost::new(&mut app, LayerId(target)).replace(4..4, "Other", EditKind::Pasted).is_some());
    let t = text_of(&app, LayerId(target));
    assert_eq!(t.text, "BaseOther");
    let styles: Vec<_> = t.char_runs().into_iter().map(|r| (r.len, r.style.size_pt, r.style.color.to_rgba8())).collect();
    assert!(styles.iter().all(|(_, size, color)| *size == 48.0 && color[..3] == [255, 0, 0]), "one caret style, none of the copy's: {styles:?}");
}

/// Cut goes through the editor's own path (the host's copy, then deleting the selection) and the pasted text still
/// takes the cut text's runs: the deletion must not drop or overwrite what the copy stored.
#[test]
fn cut_removes_the_text_and_keeps_its_character_runs_for_paste() {
    let mut app = app();
    let source = app
        .run("type.create", json!({"text": "Hi there", "font": "Inter", "size": 36, "color": "#00ff00", "underline": true, "x": 20, "y": 80}))
        .unwrap()["layer"]
        .as_u64()
        .unwrap();
    let target =
        app.run("type.create", json!({"text": "Base", "font": "Inter", "size": 24, "color": "#0000ff", "x": 20, "y": 140})).unwrap()["layer"].as_u64().unwrap();

    begin_edit(&mut app, LayerId(source));
    {
        let mut host = LayerHost::new(&mut app, LayerId(source));
        assert!(host.copy_html(TextSelection::new(0, 2)).is_none(), "no HTML flavour, only the side channel");
        assert!(host.replace(0..2, "", EditKind::Deleted).is_some());
    }
    assert_eq!(text_of(&app, LayerId(source)).text, " there", "the cut text is gone from its layer");
    let clip = app.ui.styled_text_clipboard.clone().expect("the cut keeps the styled copy");
    assert_eq!(clip.text, "Hi");

    begin_edit(&mut app, LayerId(target));
    if let Some(ed) = app.ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (4, 4);
    }
    assert!(LayerHost::new(&mut app, LayerId(target)).replace(4..4, "Hi", EditKind::Pasted).is_some());
    let t = text_of(&app, LayerId(target));
    assert_eq!(t.text, "BaseHi");
    let pasted = t.char_runs().into_iter().map(|r| r.style).find(|s| s.size_pt == 36.0).expect("the pasted text keeps the cut text's size");
    assert_eq!(pasted.color.to_rgba8()[..3], [0, 255, 0]);
    assert!(pasted.underline);
}

/// Copy stores the underline, size and colour of a whole-layer selection (what the first cut test checked; the cut
/// itself is in the test above).
#[test]
fn copy_stores_character_runs_of_a_whole_layer() {
    let mut app = app();
    let id = app
        .run(
            "type.create",
            json!({
                "text": "Hi",
                "font": "Inter",
                "size": 36,
                "color": "#00ff00",
                "underline": true,
                "x": 20,
                "y": 80,
            }),
        )
        .unwrap()["layer"]
        .as_u64()
        .unwrap();
    begin_edit(&mut app, LayerId(id));
    super::remember_selection(&mut app, TextSelection::new(0, 2));
    let clip = app.ui.styled_text_clipboard.clone().expect("styled copy stored");
    assert_eq!(clip.text, "Hi");
    assert_eq!(clip.runs[0].1.size_pt, 36.0);
    assert!(clip.runs[0].1.underline);
    assert_eq!(clip.runs[0].1.color.to_rgba8()[..3], [0, 255, 0]);
}

/// A copied run keeps its colour's alpha and has no language unless the source had one, so a paste
/// neither goes opaque nor keeps the caret's language (#18251).
#[test]
fn copied_run_props_keep_alpha_and_clear_the_language() {
    let style = photocraft_doc::text::CharStyle { color: photocraft_color::Color::rgba(1.0, 0.0, 0.0, 0.5), language: None, ..Default::default() };
    let run = super::run_props(0, 1, &style, None);
    let color = run["color"].as_array().expect("colour as float channels");
    assert!((color[3].as_f64().unwrap() - 0.5).abs() < 1e-6, "alpha kept: {color:?}");
    assert!(run["language"].is_null(), "an absent language is sent as null");
}

/// A copied run whose size lies outside `type.edit`'s limits (an imported or resolution-scaled value) still pastes: the
/// out-of-limit metric is left to the caret's style rather than the whole paste being refused.
#[test]
fn paste_of_a_run_with_an_out_of_limit_size_still_inserts() {
    let mut app = app();
    let target =
        app.run("type.create", json!({"text": "Base", "font": "Inter", "size": 24, "color": "#0000ff", "x": 20, "y": 140})).unwrap()["layer"].as_u64().unwrap();
    app.ui.styled_text_clipboard = Some(crate::state::StyledTextClipboard {
        text: "Hello".into(),
        runs: vec![(5, photocraft_doc::text::CharStyle { size_pt: 5000.0, tracking: 20_000.0, underline: true, ..Default::default() })],
        character_styles: Vec::new(),
        paragraph: None,
    });
    begin_edit(&mut app, LayerId(target));
    assert!(LayerHost::new(&mut app, LayerId(target)).replace(4..4, "Hello", EditKind::Pasted).is_some(), "the paste goes through");
    let t = text_of(&app, LayerId(target));
    assert_eq!(t.text, "BaseHello");
    let styles: Vec<_> = t.char_runs().into_iter().map(|r| r.style).collect();
    assert!(styles.iter().all(|s| s.size_pt == 24.0), "the size comes from the caret's style: {styles:?}");
    assert!(styles.iter().any(|s| s.underline), "the in-limit parts of the copied style apply");
}

#[test]
fn styled_paste_replaces_caret_features_and_resolves_the_copied_named_style() {
    use photocraft_doc::text::{FontFeature, FontVariation, TextRun};
    use photocraft_doc::text_styles::CharacterStyleDef;
    use std::sync::Arc;

    let mut app = app();
    let source = LayerId(app.run("type.create", json!({"text": "AB", "x": 20, "y": 80})).unwrap()["layer"].as_u64().unwrap());
    let sheet = CharacterStyleDef { id: 7, name: "Copy style".into(), attrs: json!({"tracking": 55.0}).as_object().unwrap().clone() };
    let plain = {
        let doc = Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
        doc.text_styles.character.push(sheet.clone());
        let LayerContent::Text(source) = &mut doc.layer_mut(source).unwrap().content else { panic!("expected type") };
        let plain = source.runs[0].style.clone();
        let rich = photocraft_doc::text::CharStyle {
            font_style: "Source face".into(),
            postscript_name: Some("SourceFace".into()),
            features: vec![FontFeature { tag: "ss02".into(), value: 1 }],
            variations: vec![FontVariation { axis: "wdth".into(), value: 75.0 }, FontVariation { axis: "wght".into(), value: f32::INFINITY }],
            rotate_roman: true,
            style_sheet: Some(7),
            ..plain.clone()
        };
        source.runs = vec![TextRun { len: 1, style: plain.clone() }, TextRun { len: 1, style: rich }];
        plain
    };
    begin_edit(&mut app, source);
    super::remember_selection(&mut app, TextSelection::new(0, 2));

    for matched in [None, Some(19)] {
        app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
        let target = LayerId(app.run("type.create", json!({"text": "Z", "x": 20, "y": 80})).unwrap()["layer"].as_u64().unwrap());
        {
            let doc = Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
            doc.text_styles.character.push(CharacterStyleDef { id: 7, name: sheet.name.clone(), attrs: Default::default() });
            if let Some(id) = matched {
                doc.text_styles.character.push(CharacterStyleDef { id, ..sheet.clone() });
            }
            let LayerContent::Text(target) = &mut doc.layer_mut(target).unwrap().content else { panic!("expected type") };
            let style = &mut target.runs[0].style;
            style.font_style = "Caret face".into();
            style.features = vec![FontFeature { tag: "ss01".into(), value: 1 }];
            style.variations = vec![FontVariation { axis: "wght".into(), value: 650.0 }];
            style.rotate_roman = true;
            style.style_sheet = Some(7);
        }
        begin_edit(&mut app, target);
        assert!(LayerHost::new(&mut app, target).replace(1..1, "AB", EditKind::Pasted).is_some());
        let text = text_of(&app, target);
        assert_eq!(text.text, "ZAB");
        let [caret, a, b] = text.char_runs().try_into().expect("one run per character");
        assert_eq!(caret.style.features[0].tag, "ss01");
        assert_eq!(a.style.font_style, plain.font_style);
        assert_eq!(a.style.postscript_name, plain.postscript_name);
        assert!(a.style.features.is_empty() && a.style.variations.is_empty());
        assert!(!a.style.rotate_roman);
        assert_eq!(a.style.style_sheet, None);
        assert_eq!(b.style.font_style, "Source face");
        assert_eq!(b.style.postscript_name.as_deref(), Some("SourceFace"));
        assert_eq!(b.style.features.iter().map(|feature| feature.tag.as_str()).collect::<Vec<_>>(), ["ss02"]);
        assert_eq!(b.style.variations, [FontVariation { axis: "wdth".into(), value: 75.0 }]);
        assert!(b.style.rotate_roman);
        assert_eq!(b.style.style_sheet, matched);
    }
}

/// A Paste with parameters (`as`) while editing type reaches the engine, not the editor's plain Paste.
#[test]
fn parameterised_paste_while_editing_type_is_not_swallowed_by_the_editor() {
    let mut app = app();
    let id = LayerId(app.run("type.create", json!({"text": "Hello", "x": 20, "y": 80})).unwrap()["layer"].as_u64().unwrap());
    begin_edit(&mut app, id);
    let ctx = egui::Context::default();
    let result = crate::menus::invoke(&mut app, &ctx, "edit.paste", json!({"as": "shape"}));
    assert_ne!(result, Ok(serde_json::Value::Null), "the editor's Paste returns Null without running the command");
}

/// Another clipboard item has already been pasted. Recopying the original words as plain
/// text must not resurrect the old formatting (#23679).
#[test]
fn plain_paste_does_not_revive_a_previous_styled_copy() {
    use crate::type_tool::commit_tests::{edit_active, frames};

    let mut app = app();
    let source = LayerId(app.run("type.create", json!({"text":"Hi","size":36,"underline":true,"x":20,"y":60})).unwrap()["layer"].as_u64().unwrap());
    begin_edit(&mut app, source);
    super::remember_selection(&mut app, TextSelection::new(0, 2));
    app.ui.text_edit = None;
    let target = LayerId(app.run("type.create", json!({"text":"Base","size":18,"x":20,"y":120})).unwrap()["layer"].as_u64().unwrap());
    app.sync_views();
    edit_active(&mut app);
    let ed = app.ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (4, 4);
    let app = frames(app, vec![egui::Event::Paste(" other ".into()), egui::Event::Paste("Hi".into())]);
    let t = text_of(&app, target);
    assert_eq!(t.text, "Base other Hi");
    assert!(t.char_runs().iter().all(|r| !r.style.underline), "the last paste took formatting from an obsolete copy");
}

/// The host observes a new clipboard item even if its plain text is identical.
#[test]
fn only_the_original_clipboard_item_pastes_with_its_runs() {
    use crate::type_tool::commit_tests::{edit_active, frames};
    use std::{cell::Cell, rc::Rc};

    struct Clipboard {
        owned: Rc<Cell<bool>>,
        writable: bool,
    }
    impl crate::TypeClipboard for Clipboard {
        fn copy(&mut self, text: &str) -> bool {
            assert_eq!(text, "Hi");
            self.owned.set(self.writable);
            self.writable
        }
        fn owns_paste(&mut self) -> bool {
            self.owned.get()
        }
    }

    for (event, writable) in [(egui::Event::Copy, true), (egui::Event::Cut, true), (egui::Event::Copy, false)] {
        let mut app = app();
        let owned = Rc::new(Cell::new(false));
        let has_text = owned.clone();
        app.services.clipboard_has_text = Some(Box::new(move || has_text.get()));
        app.services.type_clipboard = Some(Box::new(Clipboard { owned: owned.clone(), writable }));
        app.run("type.create", json!({"text":"Hi!", "underline":true, "x":20, "y":60})).unwrap();
        app.sync_views();
        app.ui.tool = crate::state::Tool::Type;
        edit_active(&mut app);
        let ed = app.ui.text_edit.as_mut().unwrap();
        (ed.anchor, ed.caret) = (0, 2);
        assert!(!super::plain_paste_enabled(&app));
        let mut app = frames(app, vec![event]);
        assert_eq!(owned.get(), writable);
        if writable {
            assert!(super::plain_paste_enabled(&app), "the Paste menu must see the new text");
        }
        crate::type_tool::commit(&mut app);
        let target = LayerId(app.run("type.create", json!({"text":"Base","underline":false,"x":20,"y":120})).unwrap()["layer"].as_u64().unwrap());
        app.sync_views();
        edit_active(&mut app);
        let ed = app.ui.text_edit.as_mut().unwrap();
        (ed.anchor, ed.caret) = (4, 4);
        let paste = egui::Event::Paste("Hi".into());
        let mut app = frames(app, vec![paste.clone(), paste.clone()]);
        let result = text_of(&app, target);
        assert_eq!(result.text, "BaseHiHi");
        let underlined: usize = result.char_runs().iter().filter(|r| r.style.underline).map(|r| r.len).sum();
        assert_eq!(underlined, if writable { 4 } else { 0 });

        // A plain copy of the same characters replaces the Type copy. Paste at a plain caret.
        owned.set(false);
        let ed = app.ui.text_edit.as_mut().unwrap();
        (ed.anchor, ed.caret) = (1, 1);
        let app = frames(app, vec![paste]);
        let result = text_of(&app, target);
        assert_eq!(result.text, "BHiaseHiHi");
        assert!(!result.char_runs()[0].style.underline && result.char_runs()[0].len >= 3);
    }
}

/// Copy and Cut sent as `ui.key` keep the character styles, as real key presses do, and only while the copy stays on
/// the clipboard; a refused styled write leaves the window's plain copy (#27109).
#[test]
fn copies_made_by_automation_input_keep_their_styles() {
    use crate::canvas_tool_menu::{self, MenuKind, PASTE_TEXT_ATTRIBUTES};
    use crate::state::Tool;
    use std::{cell::RefCell, rc::Rc};

    /// The clipboard's text, and whether the Type editor's own write put it there.
    #[derive(Default)]
    struct Os {
        text: Option<String>,
        owned: bool,
    }
    struct Clipboard {
        os: Rc<RefCell<Os>>,
        writable: bool,
    }
    impl crate::TypeClipboard for Clipboard {
        fn copy(&mut self, text: &str) -> bool {
            if self.writable {
                *self.os.borrow_mut() = Os { text: Some(text.into()), owned: true };
            }
            self.writable
        }
        fn owns_paste(&mut self) -> bool {
            self.os.borrow().owned
        }
    }
    fn edit(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>, params: serde_json::Value, selection: (usize, usize)) -> LayerId {
        let id = h.state_mut().run("type.create", params).unwrap()["layer"].as_u64().unwrap();
        if h.state().session.active().unwrap().doc.layers.len() == 2 {
            h.state_mut().run("type.setStyle", json!({"layer": id, "range": [0, 1], "size": 36, "underline": true})).unwrap();
        }
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "type.editText", json!({})).unwrap();
        h.run_steps(8);
        let ed = h.state_mut().ui.text_edit.as_mut().unwrap();
        (ed.anchor, ed.caret) = selection;
        h.run_steps(2);
        LayerId(id)
    }

    // The styled write is refused, or another program puts the same text on the clipboard before the paste.
    for (key, writable, replaced) in [("C", true, false), ("X", true, false), ("C", false, false), ("C", true, true)] {
        let case = format!("{key}, writable {writable}, replaced {replaced}");
        let os = Rc::new(RefCell::new(Os::default()));
        let read = os.clone();
        let services = Services {
            type_clipboard: Some(Box::new(Clipboard { os: os.clone(), writable })),
            clipboard_get_text: Some(Box::new(move || Ok(read.borrow().text.clone()))),
            ..Services::default()
        };
        let (mut h, transport) = crate::lifecycle_tests::app_harness(services, 1);
        h.state_mut().ui.tool = Tool::Type;
        // The "H" is styled and the "i" is not.
        let source = edit(&mut h, json!({"text": "Hi!", "size": 18, "x": 4, "y": 12}), (0, 2));

        let (request, reply) = crate::ControlRequest::new("ui.key", json!({"key": key, "command": true}));
        transport.send(request).unwrap();
        let mut answer = None;
        for _ in 0..16 {
            h.step();
            answer = answer.or_else(|| reply.try_recv().ok());
            // The window's part: a plain copy left in the output goes to the clipboard.
            for command in &h.output().platform_output.commands {
                if let egui::OutputCommand::CopyText(text) = command {
                    *os.borrow_mut() = Os { text: Some(text.clone()), owned: false };
                }
            }
        }
        assert_eq!(answer.expect("ui.key was answered")["ok"], true, "{case}");
        assert_eq!(os.borrow().text.as_deref(), Some("Hi"), "{case}: the text is on the clipboard");
        assert_eq!(text_of(h.state(), source).text, if key == "X" { "!" } else { "Hi!" }, "{case}");
        if replaced {
            os.borrow_mut().owned = false;
        }

        crate::type_tool::commit(h.state_mut());
        let target = edit(&mut h, json!({"text": "Base", "size": 18, "x": 4, "y": 24}), (4, 4));
        let reply = crate::lifecycle_tests::answered(&mut h, &transport, "ui.key", json!({"key": "V", "command": true}));
        assert_eq!(reply["ok"], true, "{case}: {reply}");
        h.run_steps(2);

        let kept = writable && !replaced;
        let styled = |app: &PhotocraftApp| -> Vec<bool> {
            text_of(app, target).char_runs().iter().flat_map(|r| vec![r.style.underline && r.style.size_pt == 36.0; r.len]).collect()
        };
        assert_eq!(text_of(h.state(), target).text, "BaseHi", "{case}");
        assert_eq!(styled(h.state()), [false, false, false, false, kept, false], "{case}: styled characters");
        if !kept {
            continue;
        }

        // Paste Text Attributes gives the copied style to the selected "Base".
        let ed = h.state_mut().ui.text_edit.as_mut().unwrap();
        (ed.anchor, ed.caret) = (0, 4);
        assert!(canvas_tool_menu::open(h.state_mut(), Tool::Type, MenuKind::TypeEdit { spelling: None }, egui::pos2(300.0, 300.0), [4.0, 24.0], None));
        let ctx = h.ctx.clone();
        canvas_tool_menu::choose(h.state_mut(), &ctx, PASTE_TEXT_ATTRIBUTES);
        assert_eq!(styled(h.state()), [true, true, true, true, true, false], "{case}: Paste Text Attributes");
    }
}

/// A copy from inside a paragraph that holds two paragraph runs (a line break was deleted) remembers the style the
/// paragraph is shown with, the style at its start, not that of the run holding the first copied character (#28246).
#[test]
fn a_styled_copy_inside_a_paragraph_with_two_runs_remembers_the_shown_paragraph_style() {
    use photocraft_doc::text::TextAlign;
    let mut app = app();
    let source = app.run("type.create", json!({"text": "A\nB", "size": 18, "x": 40, "y": 40})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.setStyle", json!({"layer": source, "range": [2, 3], "align": "center"})).unwrap();
    app.run("type.edit", json!({"layer": source, "replace": {"start": 1, "end": 2, "text": ""}})).unwrap();
    assert_eq!(photocraft_engine::type_cmds::paragraph_style_at(text_of(&app, LayerId(source)), 1).align, TextAlign::Center);

    begin_edit(&mut app, LayerId(source));
    super::remember_selection(&mut app, TextSelection::new(1, 2));
    let remembered = app.ui.styled_text_clipboard.as_ref().and_then(|clip| clip.paragraph.clone()).expect("a styled copy");
    assert_eq!(remembered.align, TextAlign::Left);
}

/// Paste Text Attributes at a caret gives its paragraph the attributes of the first copied character's paragraph
/// (#28246), here from a copy that starts inside the first of two paragraphs. A font chosen at the caret stays chosen.
#[test]
fn paste_text_attributes_at_a_caret_styles_its_paragraph() {
    use crate::canvas_tool_menu::{self, MenuKind, PASTE_TEXT_ATTRIBUTES};
    let mut app = app();
    let mut create = |text: &str| app.run("type.create", json!({"text": text, "size": 18, "x": 40, "y": 40})).unwrap()["layer"].as_u64().unwrap();
    let (source, target) = (create("One\nTwo"), create("First\nSecond\nThird"));
    app.run("type.setStyle", json!({"layer": source, "range": [0, 3], "align": "center", "startIndent": 9, "hyphenate": true})).unwrap();
    app.run("type.setStyle", json!({"layer": source, "range": [4, 7], "align": "right"})).unwrap();

    begin_edit(&mut app, LayerId(source));
    super::remember_selection(&mut app, TextSelection::new(1, 6));
    begin_edit(&mut app, LayerId(target));
    let ed = app.ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (8, 8);
    assert!(super::set_font(&mut app, &json!({"font": "Inter", "fontStyle": "Bold"})));
    let before = text_of(&app, LayerId(target)).char_runs();
    assert!(canvas_tool_menu::open(&mut app, crate::state::Tool::Type, MenuKind::TypeEdit { spelling: None }, egui::pos2(10.0, 10.0), [40.0, 60.0], None));
    let ctx = app.ctx().clone();
    canvas_tool_menu::choose(&mut app, &ctx, PASTE_TEXT_ATTRIBUTES);

    let t = text_of(&app, LayerId(target));
    let of = |at: usize| photocraft_engine::type_cmds::paragraph_style_at(t, at);
    use photocraft_doc::text::TextAlign;
    assert_eq!((of(8).align, of(8).start_indent_pt, of(8).hyphenate), (TextAlign::Center, 9.0, true));
    assert_eq!([of(0).align, of(14).align], [TextAlign::Left; 2]);
    assert_eq!(t.char_runs(), before);
    assert!(super::pending(&app).is_some());

    // A selection gives its paragraphs the same.
    let ed = app.ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (1, 3);
    assert!(canvas_tool_menu::open(&mut app, crate::state::Tool::Type, MenuKind::TypeEdit { spelling: None }, egui::pos2(10.0, 10.0), [40.0, 60.0], None));
    canvas_tool_menu::choose(&mut app, &ctx, PASTE_TEXT_ATTRIBUTES);
    assert_eq!(photocraft_engine::type_cmds::paragraph_style_at(text_of(&app, LayerId(target)), 0).align, TextAlign::Center);
}

#[test]
fn copy_paste_and_pending_caret_size_change_preserve_psd_variation_axes() {
    let mut app = app();
    let id = app.run("type.create", json!({"text": "Hello", "font": "Missing Var", "size": 24, "x": 20, "y": 80})).unwrap()["layer"].as_u64().unwrap();
    // Simulate imported missing-font text carrying raw Txt2 `/4` axes.
    app.run("type.setStyle", json!({"layer": id, "postscriptName": "MissingVar-Regular", "psdVariationAxes": [36_044_800, 5_570_560]})).unwrap();
    assert_eq!(text_of(&app, LayerId(id)).char_runs()[0].style.psd_variation_axes, vec![36_044_800, 5_570_560]);

    // 1. Copy & paste within the imported layer preserves `psd_variation_axes`.
    begin_edit(&mut app, LayerId(id));
    super::remember_selection(&mut app, TextSelection::new(0, 2));
    assert!(LayerHost::new(&mut app, LayerId(id)).replace(5..5, "He", EditKind::Pasted).is_some());
    let runs = text_of(&app, LayerId(id)).char_runs();
    assert_eq!(text_of(&app, LayerId(id)).text, "HelloHe");
    assert!(runs.iter().all(|r| r.style.psd_variation_axes == vec![36_044_800, 5_570_560]), "runs: {runs:?}");

    // 2. Size-only pending caret change followed by typing keeps inherited `psd_variation_axes`.
    let ed = app.ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (7, 7);
    assert!(super::set_size(&mut app, &json!({"size": 36})));
    assert!(LayerHost::new(&mut app, LayerId(id)).replace(7..7, "!", EditKind::Typed).is_some());
    let t = text_of(&app, LayerId(id));
    assert_eq!(t.text, "HelloHe!");
    let last = t.char_runs().pop().unwrap();
    assert_eq!(last.style.size_pt, 36.0);
    assert_eq!(last.style.psd_variation_axes, vec![36_044_800, 5_570_560]);
}
